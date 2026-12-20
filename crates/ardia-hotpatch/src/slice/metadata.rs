use std::fs;
use std::ops::Range;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use proc_macro2::Span;
use syn::spanned::Spanned;
use syn::{ImplItem, Item, Visibility};

use super::super::wrapper::{self, Invocation};

fn expose(ranges: &mut Vec<Range<usize>>, vis: &Visibility, start: Span) {
    match vis {
        Visibility::Inherited => {
            let pos = start.byte_range().start;
            ranges.push(pos..pos);
        }
        Visibility::Restricted(_) => ranges.push(vis.span().byte_range()),
        Visibility::Public(_) => {}
    }
}

fn collect(items: &[Item], ranges: &mut Vec<Range<usize>>) {
    for item in items {
        match item {
            Item::Mod(m) => {
                expose(ranges, &m.vis, m.mod_token.span);
                if let Some((_, children)) = &m.content {
                    collect(children, ranges);
                }
            }
            Item::Fn(f) => expose(ranges, &f.vis, f.sig.span()),
            Item::Struct(s) => {
                expose(ranges, &s.vis, s.struct_token.span);
                for field in &s.fields {
                    expose(
                        ranges,
                        &field.vis,
                        field
                            .ident
                            .as_ref()
                            .map_or_else(|| field.ty.span(), |name| name.span()),
                    );
                }
            }
            Item::Enum(e) => expose(ranges, &e.vis, e.enum_token.span),
            Item::Type(t) => expose(ranges, &t.vis, t.type_token.span),
            Item::Const(c) => expose(ranges, &c.vis, c.const_token.span),
            Item::Static(s) => expose(ranges, &s.vis, s.static_token.span),
            Item::Trait(t) => expose(
                ranges,
                &t.vis,
                t.unsafety
                    .as_ref()
                    .map_or(t.trait_token.span, |token| token.span),
            ),
            Item::Impl(block) if block.trait_.is_none() => {
                for member in &block.items {
                    match member {
                        ImplItem::Fn(f) => expose(ranges, &f.vis, f.sig.span()),
                        ImplItem::Const(c) => expose(ranges, &c.vis, c.const_token.span),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

fn interface(mut source: String) -> Result<String> {
    let mut ranges = Vec::new();
    collect(&syn::parse_file(&source)?.items, &mut ranges);
    for range in ranges.into_iter().rev() {
        source.replace_range(range, "pub ");
    }
    Ok(source)
}

fn stage(source: &Path, dest: &Path) -> Result<()> {
    fs::create_dir_all(dest)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let path = entry.path();
        let to = dest.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            stage(&path, &to)?;
        } else if path.extension().is_some_and(|e| e == "rs") {
            let text = interface(fs::read_to_string(&path)?)
                .with_context(|| format!("cannot index {}", path.display()))?;
            fs::write(to, text)?;
        } else {
            fs::copy(&path, to)?;
        }
    }
    Ok(())
}

pub(super) fn prepare(invocation: &Invocation, work: &Path, metadata: &Path) -> Result<()> {
    let source = invocation.cwd.join("crates/ardia-ui");
    let dest = work.join("interface");
    stage(&source.join("src"), &dest.join("src"))?;
    stage(&source.join("assets"), &dest.join("assets"))?;
    let staged = work.join("libardia_ui.rmeta");
    let mut command = super::compiler(
        invocation,
        &dest.join("src/lib.rs"),
        &staged,
        "ardia_ui",
        "metadata,link",
    )?;
    command.args.extend([
        "--cap-lints=allow".into(),
        "-Zno-codegen".into(),
        "-Zthreads=4".into(),
        format!(
            "-Cincremental={}",
            metadata.with_file_name("compiler-incr").display()
        ),
    ]);
    let result = wrapper::replay(&command)?;
    ensure!(result.ok, "{}", wrapper::rendered_errors(&result.stderr));
    fs::rename(staged, metadata)?;
    Ok(())
}
