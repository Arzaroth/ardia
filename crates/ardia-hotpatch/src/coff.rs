use std::collections::HashMap;

use anyhow::Result;
use object::write::{Object as Writer, StandardSection, Symbol, SymbolSection};
use object::{
    Architecture, BinaryFormat, Endianness, Object, ObjectSection, ObjectSymbol, RelocationTarget,
    SectionKind, SymbolFlags, SymbolKind, SymbolScope,
};

use super::func_graph::Func;

pub(super) fn functions(file: &object::File<'_>) -> Vec<Func> {
    let mut functions = Vec::new();
    for symbol in file.symbols() {
        if symbol.kind() != SymbolKind::Text || !symbol.is_global() || symbol.is_undefined() {
            continue;
        }
        let (Ok(name), Some(index)) = (symbol.name(), symbol.section_index()) else {
            continue;
        };
        let Ok(section) = file.section_by_index(index) else {
            continue;
        };
        if section.kind() != SectionKind::Text {
            continue;
        }
        let mut hash = blake3::Hasher::new();
        hash_section(file, &section, &mut hash, 0);
        let digest = hash.finalize();
        let mut short = [0; 8];
        short.copy_from_slice(&digest.as_bytes()[..8]);
        functions.push(Func {
            name: name.to_owned(),
            hash: u64::from_le_bytes(short),
            calls: Vec::new(),
            global: true,
        });
    }
    functions
}

fn hash_section<'a>(
    file: &object::File<'a>,
    section: &object::Section<'a, '_>,
    hash: &mut blake3::Hasher,
    depth: u8,
) {
    hash.update(section.data().unwrap_or_default());
    for (offset, reloc) in section.relocations() {
        hash.update(&offset.to_le_bytes());
        if let object::RelocationFlags::Coff { typ } = reloc.flags() {
            hash.update(&typ.0.to_le_bytes());
        }
        let RelocationTarget::Symbol(index) = reloc.target() else {
            continue;
        };
        let Ok(target) = file.symbol_by_index(index) else {
            continue;
        };
        let name = target.name().unwrap_or_default();
        if !name.starts_with("anon.") {
            hash.update(name.as_bytes());
        }
        if depth < 4
            && let Some(index) = target.section_index()
            && let Ok(data) = file.section_by_index(index)
            && data.kind() == SectionKind::ReadOnlyData
        {
            hash_section(file, &data, hash, depth + 1);
        }
    }
}

pub(super) fn stubs<'a>(
    needed: impl Iterator<Item = &'a str>,
    host: &HashMap<String, u64>,
) -> Result<Vec<u8>> {
    let mut out = Writer::new(BinaryFormat::Coff, Architecture::X86_64, Endianness::Little);
    let text = out.section_id(StandardSection::Text);
    for name in needed {
        let import = name.strip_prefix("__imp_");
        let Some(address) = host.get(import.unwrap_or(name)) else {
            let section =
                out.add_section(Vec::new(), b".missing".to_vec(), SectionKind::ReadOnlyData);
            out.section_symbol(section);
            out.append_section_data(section, name.as_bytes(), 1);
            out.append_section_data(section, &[0], 1);
            let symbol = out.add_symbol(Symbol {
                name: name.as_bytes().to_vec(),
                value: 0,
                size: 0,
                kind: SymbolKind::Data,
                scope: SymbolScope::Linkage,
                weak: false,
                section: SymbolSection::Section(section),
                flags: SymbolFlags::None,
            });
            out.add_comdat(object::write::Comdat {
                kind: object::ComdatKind::NoDuplicates,
                symbol,
                sections: vec![section],
            });
            continue;
        };
        let mut body = Vec::new();
        if import.is_none() {
            body.extend([0xff, 0x25, 0, 0, 0, 0]);
        }
        body.extend(address.to_le_bytes());
        let value = out.append_section_data(text, &body, 8);
        out.add_symbol(Symbol {
            name: name.as_bytes().to_vec(),
            value,
            size: body.len() as u64,
            kind: if import.is_some() {
                SymbolKind::Data
            } else {
                SymbolKind::Text
            },
            scope: SymbolScope::Linkage,
            weak: false,
            section: SymbolSection::Section(text),
            flags: SymbolFlags::None,
        });
    }
    Ok(out.write()?)
}
