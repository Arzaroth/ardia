mod ast_guard;
mod cgu_graph;
mod changes;
mod cli;
mod freshness;
mod func_graph;
mod macho;
mod macho_functions;
mod patcher;
mod socket;
mod stubs;
mod symbols;
mod tty;
mod watch;
mod wrapper;

use ardia_hotpatch_runtime::wire;
use macho_functions::functions as object_functions;

use std::process::ExitCode;

pub(super) fn run() -> ExitCode {
    cli::run(std::env::args_os().skip(1).collect())
}
