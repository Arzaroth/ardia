#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, ensure};
use object::{Architecture, BinaryFormat, Object, ObjectSection};

use super::cgu_graph::CguGraph;
use super::coff;
use super::wire::PatchMessage;

pub(super) struct Host {
    base: u64,
    functions: HashMap<String, u64>,
    linker: PathBuf,
}

fn image(data: &[u8]) -> Result<object::File<'_>> {
    let file = object::File::parse(data)?;
    ensure!(
        file.format() == BinaryFormat::Pe && file.architecture() == Architecture::X86_64,
        "expected an x64 PE image"
    );
    Ok(file)
}

fn exports(file: &object::File<'_>) -> Result<HashMap<String, u64>> {
    let mut symbols = HashMap::new();
    for export in file.exports()? {
        let export = export?;
        if let (object::NameOrOrdinal::Name(name), object::ExportTarget::Address { address }) =
            (export.name(), export.target())
        {
            symbols.insert(
                std::str::from_utf8(name)?.to_owned(),
                address - file.relative_address_base(),
            );
        }
    }
    Ok(symbols)
}

impl Host {
    pub(super) fn load(dll: &Path, map: &Path, base: u64, rustc: &Path) -> Result<Self> {
        let data = fs::read(dll)?;
        let file = image(&data)?;
        let text = file
            .section_by_name(".text")
            .context("no .text in ArdiaApp.dll")?;
        let mut functions = HashMap::new();
        let map = fs::read(map).context("missing ArdiaApp linker map")?;
        for line in map.split(|&byte| byte == b'\n') {
            let Ok(line) = std::str::from_utf8(line) else {
                continue;
            };
            let mut columns = line.split_ascii_whitespace();
            let (Some(section), Some(name), Some(address)) =
                (columns.next(), columns.next(), columns.next())
            else {
                continue;
            };
            if !section.contains(':') {
                continue;
            }
            let Ok(address) = u64::from_str_radix(address, 16) else {
                continue;
            };
            if address >= text.address() && address < text.address() + text.size() {
                functions.insert(
                    name.to_owned(),
                    base + (address - file.relative_address_base()),
                );
            }
        }
        let start = *exports(&file)?
            .get("ArdiaAppStart")
            .context("missing ArdiaAppStart")?;
        ensure!(
            functions.get("ArdiaAppStart") == Some(&(base + start)),
            "link map does not match ArdiaApp.dll"
        );
        let sysroot = Command::new(rustc).args(["--print", "sysroot"]).output()?;
        let linker = Path::new(std::str::from_utf8(&sysroot.stdout)?.trim())
            .join("lib/rustlib/x86_64-pc-windows-msvc/bin/rust-lld.exe");
        ensure!(
            linker.is_file(),
            "rust-lld is missing from the x64 MSVC toolchain"
        );
        Ok(Self {
            base,
            functions,
            linker,
        })
    }

    pub(super) fn link(
        &self,
        graph: &CguGraph,
        dirty: &[usize],
        changed: &[&str],
        stem: &Path,
    ) -> Result<PatchMessage> {
        let mut message = PatchMessage {
            aslr_reference: self.base,
            ..Default::default()
        };
        if changed.is_empty() {
            return Ok(message);
        }
        let roots: Vec<_> = changed
            .iter()
            .copied()
            .filter(|name| self.functions.contains_key(*name))
            .collect();
        ensure!(!roots.is_empty(), "no live UI function for this edit");
        ensure!(
            roots.len() <= 256 && dirty.len() <= 48,
            "too many functions or objects changed"
        );
        let (_, undefined) = graph.symbols(dirty);
        let stubs = stem.with_extension("obj");
        fs::write(&stubs, coff::stubs(undefined.into_iter(), &self.functions)?)?;
        let patch = stem.with_extension("dll");
        let mut response = String::new();
        for (index, name) in roots.iter().enumerate() {
            response.push_str(&format!("/export:patch{index}={name}\n"));
        }
        for &index in dirty {
            response.push_str(&format!("\"{}\"\n", graph.cgus[index].path.display()));
        }
        let rsp = stem.with_extension("rsp");
        fs::write(&rsp, response)?;
        let output = Command::new(&self.linker)
            .args([
                "-flavor",
                "link",
                "/dll",
                "/noentry",
                "/nodefaultlib",
                "/machine:x64",
                "/noimplib",
                "/opt:ref,noicf",
            ])
            .arg(format!("/out:{}", patch.display()))
            .arg(&stubs)
            .arg(format!("@{}", rsp.display()))
            .output()?;
        ensure!(
            output.status.success(),
            "patch link failed: {}",
            String::from_utf8_lossy(&output.stderr)
                .lines()
                .take(8)
                .collect::<Vec<_>>()
                .join("\n")
        );
        let data = fs::read(&patch)?;
        let file = image(&data)?;
        if let Some(missing) = file.section_by_name(".missing") {
            let names = std::str::from_utf8(missing.data()?)?
                .split('\0')
                .filter(|s| !s.is_empty())
                .take(4)
                .collect::<Vec<_>>();
            anyhow::bail!("missing host symbols: {}", names.join(", "));
        }
        ensure!(
            file.section_by_name(".tls").is_none()
                && !file.sections().any(|section| {
                    section.size() != 0
                        && matches!(
                            section.kind(),
                            object::SectionKind::Data | object::SectionKind::UninitializedData
                        )
                }),
            "patch needs private writable or thread-local state"
        );
        let exports = exports(&file)?;
        for (index, name) in roots.iter().enumerate() {
            let address = exports
                .get(&format!("patch{index}"))
                .context("missing patch export")?;
            message.map.push((self.functions[*name], *address));
        }
        message.lib = patch.to_string_lossy().into_owned();
        Ok(message)
    }
}
