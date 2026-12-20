use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use proc_macro2::TokenStream;
use quote::{ToTokens, format_ident, quote};
use syn::{ImplItem, Item, Signature, Type};

use super::CguGraph;

fn module(root: &Path, path: &Path) -> Result<Vec<syn::Ident>> {
    let path = path.strip_prefix(root)?.with_extension("");
    path.iter()
        .filter(|part| *part != "mod" && *part != "lib")
        .map(|part| {
            Ok(syn::parse_str::<syn::Ident>(
                part.to_str().context("invalid module")?,
            )?)
        })
        .collect()
}

fn same(a: &impl ToTokens, b: &impl ToTokens) -> bool {
    a.to_token_stream().to_string() == b.to_token_stream().to_string()
}

fn check(before: &Signature, after: &Signature) -> Result<()> {
    ensure!(
        same(before, after)
            && after.generics.params.is_empty()
            && after.constness.is_none()
            && after.asyncness.is_none()
            && after.variadic.is_none()
            && !after
                .to_token_stream()
                .to_string()
                .split_whitespace()
                .any(|s| s == "impl"),
        "unsupported function signature"
    );
    Ok(())
}

fn symbol<'a>(baseline: &'a CguGraph, path: &str, ident: &syn::Ident) -> Result<&'a str> {
    let name = ident.to_string();
    let mut matches = baseline.cgus.iter().flat_map(|cgu| &cgu.funcs).filter(|f| {
        f.name.ends_with(&name) && format!("{:#}", rustc_demangle::demangle(&f.name)) == path
    });
    let symbol = matches
        .next()
        .with_context(|| format!("no baseline function for {path}"))?;
    ensure!(matches.next().is_none(), "ambiguous function");
    Ok(&symbol.name)
}

fn imports(file: &syn::File) -> TokenStream {
    file.items
        .iter()
        .filter_map(|item| match item {
            Item::Use(item) => Some(item.to_token_stream()),
            _ => None,
        })
        .collect()
}

struct Source<'s, 'a> {
    root: &'s Path,
    originals: &'s HashMap<PathBuf, String>,
    baseline: &'a CguGraph,
    names: Vec<&'a str>,
}

impl<'a> Source<'_, 'a> {
    fn parent_imports(&self, prefix: &[syn::Ident]) -> Result<TokenStream> {
        let dir = prefix
            .iter()
            .fold(self.root.to_owned(), |dir, part| dir.join(part.to_string()));
        let path = dir.with_extension("rs");
        let module = dir.join(if prefix.is_empty() {
            "lib.rs"
        } else {
            "mod.rs"
        });
        let file = self
            .originals
            .get(&path)
            .or_else(|| self.originals.get(&module))
            .context("missing parent module")?;
        Ok(imports(&syn::parse_file(file)?))
    }

    fn file(&mut self, path: &Path, new: &str) -> Result<TokenStream> {
        let modules = module(self.root, path)?;
        let target = quote!(::ardia_ui #(::#modules)*);
        let scope = target.to_string().replace(' ', "");
        let scope = scope.trim_start_matches("::");
        let before = syn::parse_file(&self.originals[path])?;
        let after = syn::parse_file(new)?;
        let mut uses = imports(&after);
        let mut code = quote! { pub use #target ::*; #uses };
        ensure!(
            before.items.len() == after.items.len(),
            "item count changed"
        );
        for (a, b) in before.items.iter().zip(&after.items) {
            if same(a, b) {
                continue;
            }
            match (a, b) {
                (Item::Fn(first), Item::Fn(last)) => {
                    check(&first.sig, &last.sig)?;
                    let name = &last.sig.ident;
                    let host = symbol(self.baseline, &format!("{scope}::{name}"), name)?;
                    self.names.push(host);
                    code.extend(quote! {
                        #[unsafe(export_name=#host)]
                        #last
                        const _: () = {let _ = [#name, #target ::#name];};
                    });
                }
                (Item::Impl(old), Item::Impl(new))
                    if new.trait_.is_none()
                        && new.generics.params.is_empty()
                        && old.items.len() == new.items.len() =>
                {
                    let Type::Path(ty) = &*new.self_ty else {
                        bail!("unsupported receiver")
                    };
                    let ty = ty.path.get_ident().context("expected a local type")?;
                    for (a, b) in old.items.iter().zip(&new.items) {
                        if same(a, b) {
                            continue;
                        }
                        let (ImplItem::Fn(first), ImplItem::Fn(last)) = (a, b) else {
                            bail!("unsupported associated item")
                        };
                        check(&first.sig, &last.sig)?;
                        let name = &last.sig.ident;
                        let host =
                            symbol(self.baseline, &format!("<{scope}::{ty}>::{name}"), name)?;
                        self.names.push(host);
                        let (sig, body, attrs) = (&last.sig, &last.block, &last.attrs);
                        code.extend(quote! {
                            const _: () = {
                                trait Patch: Sized { #sig; }
                                impl Patch for #ty {
                                    #[unsafe(export_name=#host)]
                                    #(#attrs)* #sig #body
                                }
                                let _ = [<#ty as Patch>::#name, #target ::#ty ::#name];
                            };
                        });
                    }
                }
                _ => bail!("unsupported edited item"),
            }
        }
        for (i, ident) in modules.iter().enumerate().rev() {
            let prefix = &modules[..i];
            uses = if uses.to_string().contains("super ::") {
                self.parent_imports(prefix)?
            } else {
                TokenStream::new()
            };
            code = quote! { pub use ::ardia_ui #(::#prefix)* ::*; #uses mod #ident { #code } };
        }
        Ok(code)
    }
}

pub(super) fn generate<'a>(
    root: &Path,
    edited: &HashMap<PathBuf, String>,
    originals: &HashMap<PathBuf, String>,
    baseline: &'a CguGraph,
) -> Result<(String, Vec<&'a str>)> {
    let mut source = Source {
        root,
        originals,
        baseline,
        names: Vec::new(),
    };
    let mut code = quote!(
        use ::ardia_ui::*;
    );
    for (index, (path, new)) in edited.iter().enumerate() {
        let ident = format_ident!("edit{index}");
        let tokens = source.file(path, new)?;
        code.extend(quote!(mod #ident { #tokens }));
    }
    ensure!(!source.names.is_empty(), "no function body changed");
    Ok((code.to_string(), source.names))
}
