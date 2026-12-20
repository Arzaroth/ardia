use std::collections::HashMap;

use object::{Object, ObjectSection, ObjectSymbol, RelocationTarget, SymbolIndex};

use super::func_graph::Func;

fn data_atoms(file: &object::File<'_>) -> HashMap<SymbolIndex, [u8; 32]> {
    let mut atoms = HashMap::new();
    for section in file.sections() {
        let segment = section.segment_name().ok().flatten();
        if segment == Some("__TEXT") && section.name().ok() == Some("__text") {
            continue;
        }
        let data = section.data().unwrap_or(&[]);
        let start = section.address();
        let index = section.index();
        let mut starts: Vec<(u64, SymbolIndex)> = file
            .symbols()
            .filter(|symbol| !symbol.is_undefined() && symbol.section_index() == Some(index))
            .map(|symbol| (symbol.address().wrapping_sub(start), symbol.index()))
            .collect();
        starts.sort_by_key(|(offset, _)| *offset);
        for (position, (offset, symbol)) in starts.iter().enumerate() {
            let end = starts
                .get(position + 1)
                .map_or(section.size(), |(next, _)| *next);
            let bytes = data.get(*offset as usize..end as usize).unwrap_or(&[]);
            let mut hasher = blake3::Hasher::new();
            hasher.update(&end.wrapping_sub(*offset).to_le_bytes());
            hasher.update(bytes);
            atoms.insert(*symbol, *hasher.finalize().as_bytes());
        }
    }
    atoms
}

struct Reference {
    offset: u64,
    detail: String,
    target: Option<String>,
    data: Option<[u8; 32]>,
}

pub(crate) fn functions(file: &object::File<'_>) -> Vec<Func> {
    let atoms = data_atoms(file);
    let mut funcs = Vec::new();
    for section in file.sections() {
        let segment = section.segment_name().ok().flatten();
        if segment != Some("__TEXT") || section.name().ok() != Some("__text") {
            continue;
        }
        let Ok(data) = section.data() else {
            continue;
        };
        let start = section.address();
        let index = section.index();
        let mut starts: Vec<(u64, String, bool)> = file
            .symbols()
            .filter(|symbol| !symbol.is_undefined() && symbol.section_index() == Some(index))
            .filter_map(|symbol| {
                let name = symbol.name().ok()?;
                name.starts_with('_').then(|| {
                    (
                        symbol.address().wrapping_sub(start),
                        name.to_owned(),
                        symbol.is_global(),
                    )
                })
            })
            .collect();
        starts.sort();
        let mut references: Vec<Reference> = section
            .relocations()
            .map(|(offset, relocation)| {
                let detail = format!(
                    "{:?} {:?} {:?} {} {}",
                    relocation.flags(),
                    relocation.kind(),
                    relocation.encoding(),
                    relocation.size(),
                    relocation.addend()
                );
                let (target, data) = match relocation.target() {
                    RelocationTarget::Symbol(symbol) => (
                        file.symbol_by_index(symbol)
                            .ok()
                            .and_then(|symbol| symbol.name().ok().map(str::to_owned)),
                        atoms.get(&symbol).copied(),
                    ),
                    RelocationTarget::Section(section) => {
                        (Some(format!("section {}", section.0)), None)
                    }
                    _ => (None, None),
                };
                Reference {
                    offset,
                    detail,
                    target,
                    data,
                }
            })
            .collect();
        references.sort_by_key(|reference| reference.offset);
        for (position, (offset, name, global)) in starts.iter().enumerate() {
            let end = starts
                .get(position + 1)
                .map_or(data.len() as u64, |(next, _, _)| *next);
            let bytes = data.get(*offset as usize..end as usize).unwrap_or(&[]);
            let low = references.partition_point(|reference| reference.offset < *offset);
            let high = references.partition_point(|reference| reference.offset < end);
            let mine = &references[low..high];
            let mut calls: Vec<String> = mine
                .iter()
                .filter_map(|reference| reference.target.clone())
                .filter(|target| target != name && !target.starts_with("section "))
                .collect();
            calls.sort();
            calls.dedup();
            funcs.push(Func {
                name: name.clone(),
                hash: content_hash(bytes, *offset, mine),
                calls,
                global: *global,
            });
        }
    }
    funcs
}

fn content_hash(bytes: &[u8], start: u64, references: &[Reference]) -> u64 {
    let mut hasher = blake3::Hasher::new();
    hasher.update(bytes);
    for reference in references {
        hasher.update(&reference.offset.wrapping_sub(start).to_le_bytes());
        hasher.update(reference.detail.as_bytes());
        hasher.update(&[0]);
        hasher.update(reference.target.as_deref().unwrap_or("").as_bytes());
        hasher.update(&[0]);
        if let Some(data) = &reference.data {
            hasher.update(data);
        }
    }
    let digest = hasher.finalize();
    let mut head = [0u8; 8];
    head.copy_from_slice(&digest.as_bytes()[..8]);
    u64::from_le_bytes(head)
}
