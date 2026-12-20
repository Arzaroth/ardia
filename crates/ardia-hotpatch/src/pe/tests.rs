use std::process::Command;

use super::*;
use crate::platform::cgu_graph::Cgu;

fn compile(dir: &Path, label: &str) -> Cgu {
    let path = dir.join("probe.rs");
    let object = dir.join("probe.o");
    fs::write(
        &path,
        format!(
            r#"
unsafe extern "C" {{ fn host(p: *const u8); fn missing(); }}
#[unsafe(no_mangle)]
pub extern "C" fn row() {{ display("{label}") }}
fn display(value: &str) {{ unsafe {{ host(value.as_ptr()) }} }}
pub fn label() {{ display("Test1") }}
#[unsafe(no_mangle)]
pub extern "C" fn unused() {{ unsafe {{ missing() }} }}
"#
        ),
    )
    .expect("source");
    assert!(
        Command::new("rustc")
            .env("RUSTC_BOOTSTRAP", "probe")
            .args([
                "--crate-name",
                "probe",
                "--crate-type=lib",
                "--emit=obj",
                "-Cpanic=abort",
                "-Zpatchable-function-entry=16,8",
                "-Zmin-function-alignment=16"
            ])
            .arg(path)
            .arg("-o")
            .arg(&object)
            .status()
            .expect("rustc")
            .success()
    );
    Cgu::read_changed(&object, &HashMap::new())
        .expect("read")
        .expect("new object")
}

#[test]
fn equal_length_string_edits_link_only_live_code_and_refuse_missing_imports() {
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&root).expect("private fixture");
    let old = compile(&root, "Ardia");
    let original = CguGraph::build(vec![old]);
    let before = super::super::func_graph::hashes(&original.cgus);
    let source = fs::read_to_string(root.join("probe.rs")).expect("read probe");
    let edited = source.replace("Test1", "Test2");
    let object = super::super::literal::relink(&source, &edited, &original, &root.join("reused.o"))
        .expect("reused object");
    let changes = super::super::func_graph::changed(&before, std::slice::from_ref(&object), &[0]);
    assert_eq!(changes.len(), 1);
    assert!(changes[0].contains("label"));
    let graph = CguGraph::build(vec![compile(&root, "Other")]);
    assert_eq!(
        super::super::func_graph::changed(&before, &graph.cgus, &[0]),
        ["row"]
    );
    let sysroot = Command::new("rustc")
        .args(["--print", "sysroot"])
        .output()
        .expect("rustc");
    let host = Host {
        base: 0x1000,
        functions: HashMap::from([
            ("row".to_owned(), 0x1018),
            ("host".to_owned(), 0x1038),
            ("unused".to_owned(), 0x1058),
        ]),
        linker: Path::new(std::str::from_utf8(&sysroot.stdout).expect("path").trim())
            .join("lib/rustlib/x86_64-pc-windows-msvc/bin/rust-lld.exe"),
    };
    let good = host
        .link(&graph, &[0], &["row"], &root.join("good"))
        .expect("live patch");
    assert_eq!(good.map.len(), 1);
    assert_eq!(good.map[0].0, 0x1018);
    let bad = host
        .link(&graph, &[0], &["unused"], &root.join("bad"))
        .expect_err("missing target");
    assert!(
        bad.to_string().contains("missing host symbols: missing"),
        "{bad}"
    );
    fs::remove_dir_all(root).expect("cleaned");
}
