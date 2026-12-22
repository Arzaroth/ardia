use ardia_state::shortcuts::{Platform, ShiftLayer, ShortcutMap, ShortcutSource};

use super::{bound_in_window, keystrokes_on};

pub(super) fn without_owned_latin_fallback<'a>(
    platform: Platform,
    sources: &[ShortcutSource],
    map: &ShortcutMap,
    keys: &'a [String],
    little_ardia: bool,
) -> &'a [String] {
    let Some((latin, typed)) = keys.split_last() else {
        return keys;
    };
    if !latin.is_ascii() || typed.iter().all(|keys| keys.is_ascii()) {
        return keys;
    }
    let pressed = with_shifted_symbols(typed, map.layer());
    let owned = sources
        .iter()
        .filter(|source| bound_in_window(platform, &source.id, little_ardia))
        .flat_map(|source| map.bindings(&source.id))
        .any(|shortcut| {
            keystrokes_on(platform, shortcut, map.layer())
                .iter()
                .any(|keys| pressed.contains(keys))
        });
    if owned { typed } else { keys }
}

pub(super) fn with_shifted_symbols(keys: &[String], layer: &ShiftLayer) -> Vec<String> {
    let mut out = keys.to_vec();
    for pressed in keys {
        let mut rest = pressed.as_str();
        let mut modifiers = String::new();
        let mut shift = false;
        while let Some(name) = ["ctrl-", "alt-", "shift-", "super-", "fn-"]
            .into_iter()
            .find(|name| rest.len() > name.len() && rest.starts_with(name))
        {
            if name == "shift-" {
                shift = true;
            } else {
                modifiers.push_str(name);
            }
            rest = &rest[name.len()..];
        }
        let mut chars = rest.chars();
        let (Some(base), None) = (chars.next(), chars.next()) else {
            continue;
        };
        if let Some(typed) = layer.typed_with_shift(base).filter(|_| shift) {
            let keys = format!("{modifiers}{typed}");
            if !out.contains(&keys) {
                out.push(keys);
            }
        }
    }
    out
}
