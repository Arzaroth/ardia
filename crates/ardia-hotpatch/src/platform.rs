use std::process::ExitCode;

pub(super) fn run() -> ExitCode {
    eprintln!("ardia-hotpatch: hot patching requires Apple Silicon macOS or x64 Windows");
    ExitCode::FAILURE
}
