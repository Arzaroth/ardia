use super::{Platform, Shortcut};
use crate::commands::DESKTOP_KEYS;

fn parsed(keys: &[&str]) -> Vec<Shortcut> {
    keys.iter()
        .filter_map(|k| Shortcut::parse_glyphs(k))
        .collect()
}

pub(super) fn platform_keys(
    id: &str,
    mac: &'static [&'static str],
    platform: Platform,
) -> Vec<Shortcut> {
    if platform == Platform::Windows {
        match id {
            "closeTab" => return parsed(&["⌘W", "⌘F4"]),
            "toggleMinimalism" => return parsed(&["⌥⌘M"]),
            "newGroupWithTabs" => return parsed(&["⌥⌘G"]),
            "newTabInGroup" => return parsed(&["⌥⌘T"]),
            _ => {}
        }
    }
    match DESKTOP_KEYS.iter().find(|(desktop, _)| *desktop == id) {
        Some((_, keys)) if !platform.is_mac() => parsed(keys),
        _ => parsed(mac),
    }
}
