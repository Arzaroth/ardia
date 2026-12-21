#[cfg_attr(
    not(any(target_os = "macos", target_os = "linux")),
    path = "../common/unsupported_harness.rs"
)]
mod cases;

fn main() {
    cases::run();
}
