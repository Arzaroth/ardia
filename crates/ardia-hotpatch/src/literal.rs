use std::fs;
use std::path::Path;

use object::{Object, ObjectSection, ObjectSymbol, RelocationTarget, SectionKind};
use quote::ToTokens;
use syn::visit::{self, Visit};
use syn::{Expr, Lit};

use super::cgu_graph::{Cgu, CguGraph};

#[derive(Default)]
struct Arguments {
    owner: String,
    strings: Vec<(String, String, String)>,
}

impl Arguments {
    fn collect(source: &str) -> Option<Self> {
        let mut visitor = Self::default();
        visitor.visit_file(&syn::parse_file(source).ok()?);
        Some(visitor)
    }

    fn argument(&mut self, arg: &Expr) {
        if let Expr::Lit(lit) = arg
            && lit.attrs.is_empty()
            && let Lit::Str(text) = &lit.lit
            && text.suffix().is_empty()
        {
            self.strings.push((
                self.owner.clone(),
                text.to_token_stream().to_string(),
                text.value(),
            ));
        }
    }
}

impl<'ast> Visit<'ast> for Arguments {
    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        self.owner = item.sig.ident.to_string();
        self.visit_block(&item.block);
        self.owner.clear();
    }
    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        self.owner = item.sig.ident.to_string();
        self.visit_block(&item.block);
        self.owner.clear();
    }
    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        for arg in &call.args {
            self.argument(arg);
        }
        visit::visit_expr_call(self, call);
    }
    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        for arg in &call.args {
            self.argument(arg);
        }
        visit::visit_expr_method_call(self, call);
    }
}

fn replacement(old: &str, new: &str) -> Option<(String, String, String)> {
    let before = Arguments::collect(old)?;
    let after = Arguments::collect(new)?;
    let mut changes = before
        .strings
        .iter()
        .zip(&after.strings)
        .filter(|(a, b)| a != b);
    let ((owner, from, a), (_, to, b)) = changes.next()?;
    if changes.next().is_some()
        || owner.is_empty()
        || a.is_empty()
        || a.len() != b.len()
        || old.matches(from).count() != 1
        || old.replace(from, to) != new
    {
        return None;
    }
    Some((owner.clone(), a.clone(), b.clone()))
}

pub(super) fn relink(old: &str, new: &str, baseline: &CguGraph, output: &Path) -> Option<Cgu> {
    let (owner, from, to) = replacement(old, new)?;
    let suffix = format!("::{owner}");
    let mut matches = baseline.cgus.iter().flat_map(|unit| {
        unit.funcs.iter().filter_map(|func| {
            let name = &func.name;
            (name.contains(&owner)
                && format!("{:#}", rustc_demangle::demangle(name)).ends_with(&suffix))
            .then_some((&unit.path, name))
        })
    });
    let (path, name) = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let mut bytes = fs::read(path).ok()?;
    let file = object::File::parse(&*bytes).ok()?;
    let function = file.symbol_by_name(name)?.section_index()?;
    let mut candidates = file.sections().filter(|section| {
        section.kind() == SectionKind::ReadOnlyData
            && section.data().ok() == Some(from.as_bytes())
            && section.relocations().next().is_none()
    });
    let data = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    let mut references = Vec::new();
    for section in file.sections() {
        for (_, reloc) in section.relocations() {
            if let RelocationTarget::Symbol(symbol) = reloc.target()
                && file.symbol_by_index(symbol).ok()?.section_index() == Some(data.index())
            {
                references.push(section.index());
            }
        }
    }
    if references != [function] {
        return None;
    }
    let offset = data.file_range()?.0 as usize;
    bytes
        .get_mut(offset..offset + to.len())?
        .copy_from_slice(to.as_bytes());
    fs::write(output, &bytes).ok()?;
    Cgu::parse(
        path.file_name()?.to_str()?.to_owned(),
        output.to_owned(),
        &bytes,
    )
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_same_size_string_argument_can_reuse_code() {
        let old = r#"fn row() { label("Alpha"); }"#;
        assert!(replacement(old, &old.replace("Alpha", "Bravo")).is_some());
        for new in [
            r#"fn row() { label("Hi"); }"#,
            r#"fn row() { label("Bravo"invalid); }"#,
            r#"fn row() { other("Bravo"); }"#,
            r#"fn row() { label("Bravo"); broken(); }"#,
        ] {
            assert!(replacement(old, new).is_none());
        }
        let format = r#"fn row() { format!("Alpha"); }"#;
        assert!(replacement(format, &format.replace("Alpha", "Bravo")).is_none());
    }
}
