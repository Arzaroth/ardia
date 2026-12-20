use super::*;

#[test]
fn compiles_private_functions_and_methods_together_against_the_host() -> Result<()> {
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let src = root.join("crates/ardia-ui/src");
    fs::create_dir_all(src.join("toolbar"))?;
    fs::create_dir(root.join("crates/ardia-ui/assets"))?;
    let panel = src.join("toolbar.rs");
    let layout = src.join("toolbar/layout.rs");
    let originals = HashMap::from([
        (src.join("lib.rs"), "pub mod toolbar;".to_owned()),
        (
            panel.clone(),
            r#"
use std::num::NonZeroU32;
pub mod layout;
pub struct Width(NonZeroU32);
impl Width {
    pub fn pixels(&self) -> u32 { self.0.get() }
}
fn inset() -> u32 { 1 }
pub fn width(w: &Width) -> u32 { w.pixels() + inset() }
"#
            .to_owned(),
        ),
        (
            layout.clone(),
            "use super::*;\npub fn extra(w: NonZeroU32) -> u32 { w.get() }".into(),
        ),
    ]);
    for (path, source) in &originals {
        fs::write(path, source)?;
    }
    let invocation = Invocation {
        crate_name: "ardia_ui".into(),
        cwd: root.clone(),
        rustc: "rustc".into(),
        env: std::env::vars().collect(),
        args: [
            "--crate-name",
            "ardia_ui",
            "--crate-type=lib",
            "--edition=2024",
            "--emit=metadata,link",
            "-C",
            "metadata=probe",
            "-C",
            "extra-filename=-probe",
            "-C",
            "incremental=incr",
            "--out-dir",
            "out",
            "crates/ardia-ui/src/lib.rs",
        ]
        .map(String::from)
        .to_vec(),
    };
    let host = root.join("host.o");
    let mut original = compiler(&invocation, &src.join("lib.rs"), &host, "ardia_ui", "obj")?;
    original.args.push("-Clink-dead-code".into());
    let result = wrapper::replay(&original)?;
    ensure!(result.ok, "{}", result.stderr);
    let baseline = CguGraph::build(vec![
        Cgu::read_changed(&host, &HashMap::new())?.context("missing baseline")?,
    ]);
    let cache = root.join("ui.json");
    let metadata = metadata_path(&cache);
    prepare(&invocation, &cache, &metadata)?;
    let mut edits = HashMap::from([
        (
            panel.clone(),
            originals[&panel]
                .replace("self.0.get()", "self.0.get() + 4")
                .replace("{ 1 }", "{ 2 }"),
        ),
        (
            layout.clone(),
            originals[&layout].replace("w.get()", "w.get() / 2"),
        ),
    ]);
    let (graph, names, _) = build(&invocation, &root, &metadata, &edits, &originals, &baseline)?;
    assert_eq!(names.len(), 3);
    assert!(
        names
            .iter()
            .all(|name| graph.cgus[0].defined.iter().any(|symbol| symbol == name))
    );
    for replacement in ["unknown()", "false"] {
        edits.insert(
            layout.clone(),
            originals[&layout].replace("w.get()", replacement),
        );
        assert!(build(&invocation, &root, &metadata, &edits, &originals, &baseline).is_err());
    }
    for change in [
        "pub fn width(w: &Width) -> i32",
        "pub async fn width(w: &Width) -> u32",
        "pub fn width<T>(w: &Width) -> u32",
        "pub fn width(w: &Width) -> impl Copy",
    ] {
        let changed = originals[&panel].replace("pub fn width(w: &Width) -> u32", change);
        assert!(
            source::generate(
                &src,
                &HashMap::from([(panel.clone(), changed)]),
                &originals,
                &baseline
            )
            .is_err()
        );
    }
    assert_eq!(fs::read_to_string(&panel)?, originals[&panel]);
    fs::remove_dir_all(root)?;
    Ok(())
}
