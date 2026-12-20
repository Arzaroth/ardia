#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::net::Ipv4Addr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use async_net::TcpStream;
use futures::StreamExt;
use futures::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use windows_sys::Win32::System::{
    Diagnostics::Debug::FlushInstructionCache,
    LibraryLoader::{GetModuleHandleW, LoadLibraryW},
    Memory::{
        MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, VirtualProtect,
        VirtualQuery,
    },
    Threading::GetCurrentProcess,
};

use crate::wire::{AppMessage, PatchMessage};

const PREFIX: u64 = u64::from_le_bytes([0x90; 8]);
const ENTRY: u64 = u64::from_le_bytes([0x0f, 0x1f, 0x84, 0, 0, 2, 0, 0]);
const INDIRECT: u64 = u64::from_le_bytes([0xff, 0x25, 0xf2, 0xff, 0xff, 0xff, 0x90, 0x90]);

pub async fn connect(mut redraw: impl FnMut() -> u64) -> Result<()> {
    let Ok(port) = std::env::var("ARDIA_PATCH_PORT") else {
        return Ok(());
    };
    let token = std::env::var("ARDIA_PATCH_TOKEN")?;
    ensure!(token.len() == 36, "invalid patch session");
    let root = std::env::var_os("ARDIA_PATCH_DIR").context("missing patch directory")?;
    let base = unsafe { GetModuleHandleW(windows_sys::w!("ArdiaApp.dll")) } as u64;
    ensure!(base != 0, "ArdiaApp.dll is not loaded");
    let mut socket = TcpStream::connect((Ipv4Addr::LOCALHOST, port.parse()?)).await?;
    let mut challenge = [0; 36];
    socket.read_exact(&mut challenge).await?;
    ensure!(challenge == token.as_bytes(), "wrong patch session");
    let hello = AppMessage::Hello {
        pid: std::process::id(),
        anchor_addr: base,
        image_uuid: Some(std::env::var("ARDIA_PATCH_CLIENT")?),
    };
    socket.write_all(&serde_json::to_vec(&hello)?).await?;
    socket.write_all(b"\n").await?;
    let mut lines = BufReader::new(socket.clone()).lines();
    let mut active = BTreeMap::new();
    let mut generation = 0;
    while let Some(line) = lines.next().await {
        let message: PatchMessage = serde_json::from_str(&line?)?;
        let started = Instant::now();
        let result = apply(base, &mut active, &message, Path::new(&root));
        if result.is_ok() {
            generation = redraw();
        }
        let ack = AppMessage::Ack {
            ok: result.is_ok(),
            error: result.err().map(|error| format!("{error:#}")),
            generation,
            apply_ms: started.elapsed().as_secs_f64() * 1000.0,
        };
        socket.write_all(&serde_json::to_vec(&ack)?).await?;
        socket.write_all(b"\n").await?;
    }
    Ok(())
}

fn executable(module: u64, address: u64, length: u64) -> Result<()> {
    let mut info = MEMORY_BASIC_INFORMATION::default();
    ensure!(
        unsafe { VirtualQuery(address as _, &mut info, size_of_val(&info)) } != 0
            && info.AllocationBase as u64 == module
            && info.Protect == PAGE_EXECUTE_READ
            && address
                .checked_add(length)
                .is_some_and(|end| end <= info.BaseAddress as u64 + info.RegionSize as u64),
        "invalid code address {address:#x}"
    );
    Ok(())
}

struct Writable {
    start: *const c_void,
    old: u32,
}

impl Writable {
    fn open(start: *const c_void) -> Result<Self> {
        let mut old = 0;
        ensure!(
            unsafe { VirtualProtect(start, 16, PAGE_EXECUTE_READWRITE, &mut old) } != 0,
            "can't open patch slot: {}",
            std::io::Error::last_os_error()
        );
        Ok(Self { start, old })
    }
}

impl Drop for Writable {
    fn drop(&mut self) {
        unsafe {
            VirtualProtect(self.start, 16, self.old, &mut 0);
            FlushInstructionCache(
                GetCurrentProcess(),
                (self.start as usize & !4095) as _,
                4096,
            );
        }
    }
}

fn apply(
    base: u64,
    active: &mut BTreeMap<u64, u64>,
    patch: &PatchMessage,
    root: &Path,
) -> Result<()> {
    ensure!(base == patch.aslr_reference, "stale base address");
    let mut next = BTreeMap::new();
    if !patch.map.is_empty() {
        let path = Path::new(&patch.lib);
        ensure!(
            path.is_absolute()
                && path.parent() == Some(root)
                && path.extension().is_some_and(|ext| ext == "dll"),
            "patch outside this session"
        );
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let library = unsafe { LoadLibraryW(wide.as_ptr()) } as u64;
        ensure!(
            library != 0,
            "could not load patch: {}",
            std::io::Error::last_os_error()
        );
        for &(address, rva) in &patch.map {
            let target = library.checked_add(rva).context("invalid patch offset")?;
            executable(library, target, 1)?;
            ensure!(
                next.insert(address, target).is_none(),
                "duplicate patch slot"
            );
        }
    }
    install(base, active, next)
}

fn install(base: u64, active: &mut BTreeMap<u64, u64>, mut next: BTreeMap<u64, u64>) -> Result<()> {
    for &address in active.keys() {
        next.entry(address).or_insert(address + 8);
    }
    for &address in next.keys() {
        ensure!(address > base && address % 16 == 8, "unaligned patch slot");
        executable(base, address - 8, 16)?;
        let pair = unsafe { &*((address - 8) as *const [AtomicU64; 2]) };
        let expected = active
            .get(&address)
            .map_or((PREFIX, ENTRY), |&old| (old, INDIRECT));
        ensure!(
            (
                pair[0].load(Ordering::Acquire),
                pair[1].load(Ordering::Acquire)
            ) == expected,
            "unexpected patch padding at {address:#x}"
        );
    }
    let mut pages = Vec::new();
    let mut previous = None;
    for &address in next.keys() {
        let page = address >> 12;
        if previous != Some(page) {
            pages.push(Writable::open((address - 8) as _)?);
            previous = Some(page);
        }
    }
    for (&address, &target) in &next {
        let pair = unsafe { &*((address - 8) as *const [AtomicU64; 2]) };
        pair[0].store(target, Ordering::SeqCst);
        pair[1].store(INDIRECT, Ordering::SeqCst);
    }
    drop(pages);
    *active = next;
    Ok(())
}
