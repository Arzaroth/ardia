use gpui::TestAppContext;

use super::a11y_scenes_onboarding::{onboarding_window, spoken_on};
use super::support::OpenWindow;
use crate::onboarding::flow::QuestionId;
use crate::primitives::theme_bridge::hsla;

#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn onboarding_names_desktop_keys_off_the_mac(cx: &mut TestAppContext) {
    let (_, handle) = onboarding_window(cx);
    let labels: Vec<String> = spoken_on(cx, handle, QuestionId::TabsMore)
        .into_iter()
        .map(|node| node.label)
        .collect();
    for expected in [
        "Ctrl+Z reopens closed tabs",
        "Ctrl-click on a link makes a tab group",
        "Shift-click",
        "Alt-click",
    ] {
        assert!(
            labels.iter().any(|label| label == expected),
            "{expected} in {labels:?}"
        );
    }
    for label in &labels {
        assert!(!label.contains(['⌘', '⌃', '⌥', '⇧']), "{label}");
    }
    for (mac, desktop) in [
        ("Where does ⌘L open?", "Where does Ctrl+L open?"),
        ("What does ⌘T open?", "What does Ctrl+T open?"),
        ("What ⌘T and ⌘L open", "What Ctrl+T and Ctrl+L open"),
        ("⌘L opens in the center", "Ctrl+L opens in the center"),
        ("⌘T opens the New Tab page", "Ctrl+T opens the New Tab page"),
        ("⌘Q", "Ctrl+Shift+Q"),
        ("⌃Tab", "Ctrl+Tab"),
    ] {
        assert_eq!(crate::settings::rows::shown_keys(mac).as_ref(), desktop);
    }
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn onboarding_keeps_mac_glyphs_on_the_mac(cx: &mut TestAppContext) {
    let (_, handle) = onboarding_window(cx);
    let labels: Vec<String> = spoken_on(cx, handle, QuestionId::TabsMore)
        .into_iter()
        .map(|node| node.label)
        .collect();
    assert!(
        labels.iter().any(|label| label == "⌘Z reopens closed tabs"),
        "{labels:?}"
    );
}

#[gpui::test]
fn an_open_onboarding_follows_a_theme_file_change(cx: &mut TestAppContext) {
    const INK: &str = "#FF8800";
    let themed = hsla(ardia_theme::RgbaColor::parse(INK).expect("a colour"));
    let (host, handle) = onboarding_window(cx);
    let before = handle.read_view(cx, |view, _| view.look.p.command_text);
    assert_ne!(before, themed, "the stock ink is not the theme's");

    let text = serde_json::json!({
        "dark": {"textPrimary": INK},
        "light": {"textPrimary": INK},
    })
    .to_string();
    let parsed = ardia_theme::theme_file::parse_theme_file("custom.json", &text);
    assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
    let _theme = ardia_theme::theme_file::base_theme_here(parsed.roles);
    host.set_official_plugins(None, None);
    cx.run_until_parked();

    let after = handle.read_view(cx, |view, _| view.look.p.command_text);
    assert_eq!(after, themed, "the open window shows the theme's ink");
}
