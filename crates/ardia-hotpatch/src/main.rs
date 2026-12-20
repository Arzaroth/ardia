#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(all(windows, target_arch = "x86_64"), path = "windows.rs")]
mod platform;

fn main() -> std::process::ExitCode {
    platform::run()
}
