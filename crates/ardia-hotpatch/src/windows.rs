mod ast_guard;
mod cgu_graph;
mod changes;
mod coff;
mod func_graph;
mod literal;
#[cfg(test)]
mod macho_functions;
mod pe;
mod slice;
#[cfg(test)]
mod symbols;
mod windows_watch;
mod wrapper;

use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus, Stdio};

use anyhow::{Context, Result, ensure};
use ardia_hotpatch_runtime::wire;
use coff::functions as object_functions;
use wrapper::CAPTURE_ENV;

fn compile(
    rustc: &OsString,
    args: &mut Vec<OsString>,
    cache: Option<&Path>,
) -> io::Result<ExitStatus> {
    let mut command = Command::new(rustc);
    let Some(cache) = cache else {
        return command.args(args).status();
    };
    let index = args
        .iter()
        .position(|arg| arg == "--out-dir")
        .ok_or_else(|| io::Error::other("missing rustc output directory"))?
        + 1;
    let cargo = PathBuf::from(&args[index]);
    let out = cache.with_extension("out");
    fs::create_dir_all(&out)?;
    args[index] = out.clone().into_os_string();
    for arg in &mut *args {
        if arg.to_string_lossy().starts_with("incremental=") {
            *arg = format!("incremental={}", cache.with_extension("incr").display()).into();
        }
    }
    args.push("-Zpatchable-function-entry=16,8".into());
    args.push("-Zmin-function-alignment=16".into());
    let metadata = slice::metadata_path(cache);
    if metadata.is_file() {
        fs::remove_file(&metadata)?;
    }
    let invocation = wrapper::tracked_invocation(
        rustc,
        args,
        std::env::vars_os(),
        std::env::current_dir().ok(),
    );
    let mut child = command
        .env("RUSTC_BOOTSTRAP", "ardia_ui")
        .args(args)
        .stderr(Stdio::piped())
        .spawn()?;
    let stream = child
        .stderr
        .take()
        .ok_or_else(|| io::Error::other("missing rustc diagnostics"))?;
    let forwarded = std::thread::scope(|scope| {
        if let Some(invocation) = invocation {
            scope.spawn(move || {
                if let Err(error) = slice::prepare(&invocation, cache, &metadata) {
                    eprintln!("ardia-hotpatch: using whole-crate replay: {error:#}");
                }
            });
        }
        forward_artifacts(BufReader::new(stream), &out, &cargo)
    });
    let status = child.wait()?;
    forwarded?;
    Ok(status)
}

fn forward_artifacts(reader: impl BufRead, out: &Path, cargo: &Path) -> io::Result<()> {
    for line in reader.lines() {
        let line = line?;
        if let Ok(mut event) = serde_json::from_str::<serde_json::Value>(&line)
            && let Some(source) = event
                .get("artifact")
                .and_then(|value| value.as_str())
                .map(Path::new)
            && source.parent() == Some(out)
            && let Some(name) = source.file_name()
        {
            let destination = cargo.join(name);
            if source.extension().is_some_and(|ext| ext == "d") {
                let deps = fs::read_to_string(source)?;
                fs::write(
                    source,
                    deps.replace(out.to_string_lossy().as_ref(), &cargo.to_string_lossy()),
                )?;
            }
            if source.extension().is_some_and(|ext| ext == "rmeta") {
                let staged = source.with_extension("cargo-rmeta");
                fs::copy(source, &staged)?;
                fs::rename(staged, &destination)?;
            } else {
                fs::rename(source, &destination)?;
            }
            event["artifact"] = destination.to_string_lossy().into_owned().into();
            eprintln!("{event}");
        } else {
            eprintln!("{line}");
        }
    }
    Ok(())
}

fn snapshot(cache: &Path) -> Result<()> {
    let current = cgu_graph::session_dir(&cache.with_extension("incr"), "ardia_ui")
        .context("no incremental ardia_ui session")?;
    let baseline = cache.with_extension("base");
    fs::create_dir_all(&baseline)?;
    for entry in fs::read_dir(&baseline)? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "o") {
            fs::remove_file(path)?;
        }
    }
    for entry in fs::read_dir(current)? {
        let entry = entry?;
        if entry.path().extension().is_some_and(|ext| ext == "o") {
            fs::hard_link(entry.path(), baseline.join(entry.file_name()))?;
        }
    }
    Ok(())
}

pub(super) fn run() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let Some(command) = args.next() else {
        eprintln!("Run scripts/windows/dev-run.ps1 -HotPatch");
        return ExitCode::FAILURE;
    };
    if wrapper::looks_like_rustc(&command) {
        let cache = std::env::var_os(CAPTURE_ENV).map(PathBuf::from);
        let args: Vec<_> = args.collect();
        let ui = args
            .windows(2)
            .any(|pair| pair[0] == "--crate-name" && pair[1] == "ardia_ui")
            && args.iter().any(|arg| arg == "feature=\"windows-hotpatch\"");
        let code = wrapper::run(if ui { cache.clone() } else { None }, command, args);
        if ui
            && code == ExitCode::SUCCESS
            && let Some(cache) = cache
            && let Err(error) = snapshot(&cache)
        {
            eprintln!("ardia-hotpatch: cannot snapshot UI objects: {error:#}");
            return ExitCode::FAILURE;
        }
        return code;
    }
    let paths: Vec<_> = args.map(PathBuf::from).collect();
    let result = (|| {
        ensure!(
            command == "watch" && paths.len() == 3,
            "run scripts/windows/dev-run.ps1 -HotPatch"
        );
        windows_watch::watch(&paths[0], &paths[1], &paths[2])
    })();
    match result {
        Ok(code) => code,
        Err(error) => {
            eprintln!("ardia-hotpatch: {error:#}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod compiler_tests {
    use super::*;

    #[test]
    fn cargo_and_replay_share_the_compiler_cache_but_never_the_published_library() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let cargo = root.join("cargo out");
        fs::create_dir_all(&cargo).expect("cargo");
        let source = root.join("lib.rs");
        fs::write(&source, "pub fn first() -> u32 { 1 }").expect("source");
        let cache = root.join("ui.json");
        let mut args: Vec<OsString> = [
            "--crate-name",
            "ardia_ui",
            "--crate-type",
            "lib",
            "--error-format=json",
            "--json=artifacts",
            "--emit=dep-info,metadata,link",
            "-C",
            "incremental=unused",
            "--out-dir",
        ]
        .into_iter()
        .map(OsString::from)
        .collect();
        args.push(cargo.clone().into_os_string());
        args.push(source.clone().into_os_string());
        let rustc = OsString::from("rustc");
        assert!(
            compile(&rustc, &mut args, Some(&cache))
                .expect("build")
                .success()
        );
        let deps = fs::read_to_string(cargo.join("ardia_ui.d")).expect("dep-info");
        assert!(!deps.contains("ui.out"));
        let published = cargo.join("libardia_ui.rlib");
        let before = fs::read(&published).expect("cargo library");
        assert_eq!(
            fs::read(cargo.join("libardia_ui.rmeta")).expect("cargo metadata"),
            fs::read(cache.with_extension("out").join("libardia_ui.rmeta"))
                .expect("compiler metadata")
        );
        fs::write(&source, "pub fn first() -> u32 { 2 }").expect("source");
        assert!(
            Command::new(rustc)
                .env("RUSTC_BOOTSTRAP", "ardia_ui")
                .args(&args)
                .output()
                .expect("replay")
                .status
                .success()
        );
        assert_ne!(
            fs::read(cache.with_extension("out").join("libardia_ui.rlib"))
                .expect("private library"),
            before
        );
        assert_eq!(fs::read(published).expect("untouched"), before);
        fs::remove_dir_all(root).expect("clean");
    }
}
