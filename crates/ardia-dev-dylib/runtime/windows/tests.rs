use super::*;
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree,
};

#[test]
fn a_bad_second_slot_leaves_the_first_untouched_and_reverts_keep_original_code_callable() {
    let memory = unsafe {
        VirtualAlloc(
            std::ptr::null(),
            4096,
            MEM_RESERVE | MEM_COMMIT,
            PAGE_READWRITE,
        )
    };
    assert!(!memory.is_null());
    let base = memory as u64;
    let entry = base + 8;
    let original = entry + 8;
    let replacement = base + 64;
    unsafe {
        (base as *mut u64).write(PREFIX);
        (entry as *mut u64).write(ENTRY);
        for (addr, result) in [(original, 1), (replacement, 2)] {
            let bytes = [0xb8, result, 0, 0, 0, 0xc3];
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), addr as *mut u8, bytes.len());
        }
        assert_ne!(VirtualProtect(memory, 4096, PAGE_EXECUTE_READ, &mut 0), 0);
        FlushInstructionCache(GetCurrentProcess(), memory, 4096);
    }
    let call: extern "C" fn() -> u32 = unsafe { std::mem::transmute(entry as usize) };
    let mut active = BTreeMap::new();
    assert_eq!(call(), 1);
    for mask in 0..16 {
        for bit in 0..4 {
            let patched = mask & (1 << bit) != 0;
            let mut next = BTreeMap::new();
            if patched {
                next.insert(entry, replacement);
            }
            let prior = call();
            let mut bad = next.clone();
            bad.insert(entry + 32, replacement);
            assert!(install(base, &mut active, bad).is_err());
            assert_eq!(call(), prior);
            install(base, &mut active, next).expect("valid slot");
            assert_eq!(call(), if patched { 2 } else { 1 });
            executable(base, entry, 8).expect("protection restored");
        }
    }
    unsafe {
        VirtualFree(memory, 0, MEM_RELEASE);
    }
}
