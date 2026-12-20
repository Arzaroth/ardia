use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use notify::{RecursiveMode, Watcher};
use uuid::Uuid;
use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};

use super::ast_guard::{self, Change, FileShape};
use super::cgu_graph::{self, CguGraph};
use super::changes::{DEBOUNCE, is_edit};
use super::func_graph;
use super::pe::Host;
use super::wire::{self, AppMessage, PatchMessage};
use super::wrapper::{self, Invocations};

const REBUILD: u8 = 75;

fn receive(reader: &mut BufReader<TcpStream>) -> Result<AppMessage> {
    let mut line = String::new();
    reader.read_line(&mut line)?;
    wire::parse_line(&line).map_err(anyhow::Error::msg)
}

fn launch(exe: &Path, work: &Path) -> Result<(Child, BufReader<TcpStream>, u64)> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let token = Uuid::new_v4().to_string();
    let client = Uuid::new_v4().to_string();
    for handle in [
        std::io::stdin().as_raw_handle(),
        std::io::stdout().as_raw_handle(),
        std::io::stderr().as_raw_handle(),
    ] {
        unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) };
    }
    let log = work.join("app.log");
    let output = fs::File::create(&log)?;
    eprintln!("[hot] app log: {}", log.display());
    let mut child = Command::new(exe)
        .stdin(Stdio::null())
        .stdout(output.try_clone()?)
        .stderr(output)
        .current_dir(exe.parent().context("no app directory")?)
        .env(
            "ARDIA_PATCH_PORT",
            listener.local_addr()?.port().to_string(),
        )
        .env("ARDIA_PATCH_TOKEN", &token)
        .env("ARDIA_PATCH_CLIENT", &client)
        .env("ARDIA_PATCH_DIR", work)
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(45);
    listener.set_nonblocking(true)?;
    while Instant::now() < deadline {
        ensure!(
            child.try_wait()?.is_none(),
            "Ardia exited before connecting"
        );
        let (mut stream, _) = match listener.accept() {
            Ok(connection) => connection,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(25));
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        stream.write_all(token.as_bytes())?;
        let mut reader = BufReader::new(stream);
        if let Ok(AppMessage::Hello {
            pid,
            anchor_addr,
            image_uuid,
        }) = receive(&mut reader)
            && pid == child.id()
            && image_uuid.as_ref() == Some(&client)
        {
            return Ok((child, reader, anchor_addr));
        }
    }
    bail!("Ardia did not connect to the hotpatch watcher")
}

fn send(reader: &mut BufReader<TcpStream>, patch: &PatchMessage) -> Result<(u64, f64)> {
    reader.get_mut().write_all(patch.to_line().as_bytes())?;
    match receive(reader)? {
        AppMessage::Ack {
            ok: true,
            generation,
            apply_ms,
            ..
        } => Ok((generation, apply_ms)),
        AppMessage::Ack { error, .. } => bail!("{}", error.unwrap_or_default()),
        AppMessage::Hello { .. } => bail!("expected an acknowledgement"),
    }
}

fn validate(
    originals: &HashMap<PathBuf, String>,
    files: &BTreeSet<PathBuf>,
    edited: &mut HashMap<PathBuf, String>,
) -> Result<bool> {
    for path in files {
        let Some(original) = originals.get(path) else {
            bail!("{} is outside the running UI", path.display())
        };
        let source = fs::read_to_string(path)?;
        if &source == original {
            edited.remove(path);
            continue;
        }
        let before = FileShape::checked_body(original).map_err(anyhow::Error::msg)?;
        let after = match FileShape::checked_body(&source) {
            Ok(shape) => shape,
            Err(error) => {
                eprintln!("[hot] {}: {error}, running code unchanged", path.display());
                return Ok(false);
            }
        };
        if let Change::Structural(reason) = before.diff(&after) {
            bail!("{}: {reason}", path.display());
        }
        edited.insert(path.clone(), source);
    }
    Ok(true)
}

pub(super) fn watch(repo: &Path, cache: &Path, exe: &Path) -> Result<ExitCode> {
    let invocation = Invocations::load(cache)?
        .crates
        .remove("ardia_ui")
        .context("no captured ardia_ui invocation")?;
    let work = cache.with_extension(format!("patches-{}", Uuid::new_v4()));
    fs::create_dir(&work)?;
    let output = invocation
        .args
        .iter()
        .position(|arg| arg == "--out-dir")
        .context("missing rustc output directory")?;
    let out = cache.with_extension("out");
    ensure!(
        invocation
            .args
            .get(output + 1)
            .is_some_and(|arg| Path::new(arg) == out),
        "stale UI compiler capture, rebuild ardia-ui with -HotPatch"
    );
    let (sender, receiver) = mpsc::channel();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let _ = sender.send(event);
    })?;
    for root in ["crates", "third_party", "Cargo.toml", "Cargo.lock"] {
        watcher.watch(&repo.join(root), RecursiveMode::Recursive)?;
    }
    let mut files = Vec::new();
    ast_guard::rust_files(&repo.join("crates/ardia-ui/src"), &mut files);
    let originals = files
        .into_iter()
        .map(|path| Ok((path.clone(), fs::read_to_string(path)?)))
        .collect::<Result<HashMap<_, _>>>()?;
    let (mut child, mut reader, base) = launch(exe, &work)?;
    let host = Host::load(
        &exe.with_file_name("ArdiaApp.dll"),
        &cache.with_extension("map"),
        base,
        &invocation.rustc,
    )?;
    let baseline = CguGraph::build(cgu_graph::scan(&cache.with_extension("base"))?);
    ensure!(!baseline.cgus.is_empty(), "no hotpatch baseline");
    let metadata = super::slice::metadata_path(cache);
    let metadata = if !metadata.is_file()
        && let Err(error) = super::slice::prepare(&invocation, cache, &metadata)
    {
        eprintln!("[hot] using whole-crate replay: {error:#}");
        None
    } else {
        Some(metadata)
    };
    let units = cgu_graph::hashes(&baseline.cgus);
    let funcs = func_graph::hashes(&baseline.cgus);
    let mib = baseline.cgus.iter().map(|cgu| cgu.size).sum::<u64>() >> 20;
    eprintln!(
        "[hot] pid {} ready, {} UI objects ({mib} MiB), {} render boundaries, {} functions",
        child.id(),
        units.len(),
        baseline.boundary_count(),
        funcs.len()
    );
    let mut edited = HashMap::new();
    let mut pending = BTreeSet::new();
    let mut sequence = 0;
    loop {
        let first = match receiver.recv_timeout(Duration::from_secs(1)) {
            Ok(event) => event?,
            Err(mpsc::RecvTimeoutError::Timeout) if child.try_wait()?.is_none() => continue,
            Err(_) => return Ok(ExitCode::SUCCESS),
        };
        let started = Instant::now();
        let mut changed = false;
        let mut next = Some(first);
        while let Some(event) = next {
            if is_edit(event.kind) {
                for path in event.paths {
                    if matches!(
                        path.extension().and_then(|s| s.to_str()),
                        Some(
                            "rs" | "toml"
                                | "lock"
                                | "json"
                                | "svg"
                                | "png"
                                | "wgsl"
                                | "hlsl"
                                | "ttf"
                                | "otf"
                                | "webp"
                        )
                    ) {
                        pending.insert(path);
                        changed = true;
                    }
                }
            }
            next = receiver.recv_timeout(DEBOUNCE).ok().transpose()?;
        }
        if !changed {
            continue;
        }
        match validate(&originals, &pending, &mut edited) {
            Ok(true) => {}
            Ok(false) => continue,
            Err(error) => {
                eprintln!("[hot] full rebuild: {error:#}");
                return Ok(ExitCode::from(REBUILD));
            }
        }
        let literal = if edited.len() == 1 {
            let (path, source) = edited.iter().next().context("missing edit")?;
            super::literal::relink(&originals[path], source, &baseline, &work.join("literal.o"))
        } else {
            None
        };
        sequence += 1;
        let stem = work.join(format!("patch{sequence}"));
        let fast = metadata
            .as_deref()
            .filter(|_| literal.is_none() && !edited.is_empty())
            .and_then(|metadata| {
                super::slice::build(&invocation, &work, metadata, &edited, &originals, &baseline)
                    .and_then(|(graph, names, ms)| {
                        let link = Instant::now();
                        let patch = host.link(&graph, &[0], &names, &stem)?;
                        ensure!(patch.map.len() == names.len(), "missing live function");
                        Ok((patch, ms, link.elapsed().as_millis()))
                    })
                    .inspect_err(|error| {
                        eprintln!(
                            "[hot] whole-crate replay: {}",
                            error.to_string().lines().next().unwrap_or_default()
                        )
                    })
                    .ok()
            });
        let (patch, build, link_ms) = if let Some((patch, ms, link)) = fast {
            (Ok(patch), format!("function rustc {ms:.0} ms"), link)
        } else {
            let (graph, build) = if edited.is_empty() {
                (CguGraph::build(Vec::new()), "revert".to_owned())
            } else if let Some(object) = literal {
                (CguGraph::build(vec![object]), "COFF literal".to_owned())
            } else {
                let replay = wrapper::replay(&invocation)?;
                for file in fs::read_dir(&out)? {
                    let path = file?.path();
                    if matches!(
                        path.extension().and_then(|e| e.to_str()),
                        Some("rlib" | "rmeta" | "d")
                    ) {
                        fs::remove_file(path)?;
                    }
                }
                if !replay.ok {
                    eprintln!(
                        "[hot] compile failed, running code unchanged\n{}",
                        wrapper::rendered_errors(&replay.stderr)
                    );
                    continue;
                }
                let session = cgu_graph::session_dir(&cache.with_extension("incr"), "ardia_ui")
                    .context("no UI objects from rustc")?;
                (
                    CguGraph::build(cgu_graph::scan_changed(&session, &units)?),
                    format!("rustc {:.0} ms", replay.ms),
                )
            };
            let dirty = cgu_graph::dirty(&units, &graph.cgus);
            let changes = func_graph::changed(&funcs, &graph.cgus, &dirty);
            let link = Instant::now();
            let patch = host.link(&graph, &dirty, &changes, &stem);
            (patch, build, link.elapsed().as_millis())
        };
        match patch.and_then(|message| Ok((send(&mut reader, &message)?, message.map.len()))) {
            Ok(((generation, apply), count)) => {
                eprintln!(
                    "[hot] pid {} generation {generation}, {count} functions, {build}, link {link_ms} ms, apply {apply:.1} ms, save to ack {} ms",
                    child.id(),
                    started.elapsed().as_millis()
                );
                pending.clear();
            }
            Err(error) => {
                eprintln!("[hot] full rebuild: {error:#}");
                return Ok(ExitCode::from(REBUILD));
            }
        }
    }
}
