mod metadata;
mod source;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};

use super::cgu_graph::{Cgu, CguGraph};
use super::wrapper::{self, Invocation};

fn compiler(
    invocation: &Invocation,
    source: &Path,
    output: &Path,
    name: &str,
    emit: &str,
) -> Result<Invocation> {
    let mut command = invocation.clone();
    let mut args = Vec::new();
    let mut input = invocation.args.iter();
    while let Some(arg) = input.next() {
        match arg.as_str() {
            "--crate-name" | "--out-dir" => {
                input.next().context("missing argument")?;
            }
            "-C" => {
                let option = input.next().context("missing codegen option")?;
                if !option.starts_with("incremental=") && !option.starts_with("extra-filename=") {
                    args.extend([arg.clone(), option.clone()]);
                }
            }
            _ if arg.starts_with("--emit=") || arg.ends_with(".rs") => {}
            _ => args.push(arg.clone()),
        }
    }
    args.extend([
        "--crate-name".into(),
        name.into(),
        format!("--emit={emit}"),
        source.to_string_lossy().into_owned(),
        "-o".into(),
        output.to_string_lossy().into_owned(),
    ]);
    if emit == "obj" {
        for pair in invocation.args.windows(2) {
            if pair[0] == "--extern"
                && let Some((_, file)) = pair[1].split_once('=')
                && let Some(dir) = Path::new(file).parent()
            {
                args.extend(["-L".into(), format!("dependency={}", dir.display())]);
            }
        }
        args.retain(|s| !s.starts_with("-Z"));
    }
    command.args = args;
    Ok(command)
}

pub(super) fn metadata_path(cache: &Path) -> PathBuf {
    cache.with_extension("base").join("libardia_ui.rmeta")
}

pub(super) fn prepare(invocation: &Invocation, cache: &Path, output: &Path) -> Result<()> {
    let mut work = cache.with_extension("interface");
    fs::create_dir_all(cache.with_extension("base"))?;
    if work.exists() {
        work = cache.with_extension(format!("interface-{}", uuid::Uuid::new_v4()));
    }
    fs::create_dir(&work)?;
    let result = metadata::prepare(invocation, &work, output);
    fs::remove_dir_all(&work)?;
    result
}

pub(super) fn build<'a>(
    invocation: &Invocation,
    work: &Path,
    metadata: &Path,
    edited: &HashMap<PathBuf, String>,
    originals: &HashMap<PathBuf, String>,
    baseline: &'a CguGraph,
) -> Result<(CguGraph, Vec<&'a str>, f64)> {
    let (code, names) = source::generate(
        &invocation.cwd.join("crates/ardia-ui/src"),
        edited,
        originals,
        baseline,
    )?;
    let src = work.join("body.rs");
    let object = work.join("body.o");
    fs::write(&src, code)?;
    let mut command = compiler(invocation, &src, &object, "ardia_patch", "obj")?;
    command.args.extend([
        "--extern".into(),
        format!("ardia_ui={}", metadata.display()),
        "-Ccodegen-units=1".into(),
    ]);
    let result = wrapper::replay(&command)?;
    ensure!(result.ok, "{}", wrapper::rendered_errors(&result.stderr));
    let cgu = Cgu::read_changed(&object, &HashMap::new())?.context("no object")?;
    ensure!(
        names
            .iter()
            .all(|name| cgu.funcs.iter().any(|f| f.name == *name)),
        "missing patch function"
    );
    Ok((CguGraph::build(vec![cgu]), names, result.ms))
}
