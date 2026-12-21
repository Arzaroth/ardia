use ardia_state::Action;
use ardia_state::settings::SettingsPatch;
use ardia_theme::FieldSurface;
use ardia_theme::theme_file::{base_theme_here, parse_theme_file};
use gpui::{Hsla, TestAppContext, VisualTestContext, WindowAppearance, WindowHandle};

use super::little_ardia_counts::little_ardia;
use super::support::{OpenWindow, chord};
use crate::UiHost as _;
use crate::content::find_bar::find_font;
use crate::host_data::HostTopics;
use crate::little_ardia::LittleArdiaWindowView;
use crate::mock::MockUiHost;
use crate::primitives::text_input::InputStyle;
use crate::primitives::theme_bridge::hsla;

const THEME_TEXT: &str = "#FF8800";
const THEME_PLACEHOLDER: &str = "#00AAFF";

fn same(a: Hsla, b: Hsla) -> bool {
    let a = gpui::Rgba::from(a);
    let b = gpui::Rgba::from(b);
    [a.r - b.r, a.g - b.g, a.b - b.b, a.a - b.a]
        .iter()
        .all(|d| d.abs() < 0.01)
}

fn hex(text: &str) -> Hsla {
    hsla(ardia_theme::RgbaColor::hex(
        u32::from_str_radix(text.trim_start_matches('#'), 16).expect("hex"),
    ))
}

fn dark_little_ardia_with_find_open(
    cx: &mut TestAppContext,
) -> (
    std::sync::Arc<MockUiHost>,
    WindowHandle<LittleArdiaWindowView>,
) {
    let host = MockUiHost::fresh();
    host.dispatch(Action::UpdateSettings {
        patch: SettingsPatch::new().set("appearance", "auto"),
        from_sync: false,
    });
    let (handle, _) = little_ardia(cx, &host, false);
    let visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_appearance_change(WindowAppearance::Dark);
    visual.run_until_parked();
    cx.simulate_keystrokes(handle.into(), &chord("cmd-f"));
    cx.run_until_parked();
    (host, handle)
}

fn find_inks(
    handle: &WindowHandle<LittleArdiaWindowView>,
    cx: &TestAppContext,
) -> (bool, [InputStyle; 2], InputStyle) {
    handle.read_view(cx, |view, app| {
        assert!(
            view.state
                .active_tab(view.window_id().as_str())
                .is_some_and(|tab| tab.live.find.open),
            "the find bar is open"
        );
        (
            view.look.dark,
            [
                *view.find.input.read(app).style(),
                *view.find.replace.read(app).style(),
            ],
            InputStyle::command(&view.look, FieldSurface::PopoverField, find_font()),
        )
    })
}

#[gpui::test]
fn an_open_little_ardia_find_field_follows_an_appearance_change(cx: &mut TestAppContext) {
    let (_host, handle) = dark_little_ardia_with_find_open(cx);
    let (dark, shown, wanted) = find_inks(&handle, cx);
    assert!(dark, "the window looks dark");
    assert_eq!(
        shown,
        [wanted, wanted],
        "find opened with the dark look's ink"
    );
    let dark_ink = wanted;

    let visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_appearance_change(WindowAppearance::Light);
    visual.run_until_parked();

    let (dark, shown, wanted) = find_inks(&handle, cx);
    assert!(!dark, "the look follows the light appearance");
    assert_ne!(
        [wanted.text, wanted.placeholder],
        [dark_ink.text, dark_ink.placeholder],
        "light and dark ink differ"
    );
    for (name, style) in ["find", "replace"].into_iter().zip(shown) {
        assert_eq!(
            [style.text, style.placeholder],
            [wanted.text, wanted.placeholder],
            "the {name} field takes the light look's text and placeholder ink"
        );
    }
}

#[gpui::test]
fn an_open_little_ardia_find_field_follows_a_theme_file_change(cx: &mut TestAppContext) {
    let (host, handle) = dark_little_ardia_with_find_open(cx);
    let (_, shown, before) = find_inks(&handle, cx);
    assert_eq!(shown, [before, before]);
    assert!(
        !same(before.text, hex(THEME_TEXT)) && !same(before.placeholder, hex(THEME_PLACEHOLDER)),
        "the stock ink is not the theme's"
    );

    let text = serde_json::json!({
        "dark": {"textPrimary": THEME_TEXT, "placeholder": THEME_PLACEHOLDER}
    })
    .to_string();
    let parsed = parse_theme_file("find.json", &text);
    assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
    let _theme = base_theme_here(parsed.roles);
    host.signal().emit(HostTopics::PLUGINS);
    cx.run_until_parked();

    let (_, shown, _) = find_inks(&handle, cx);
    for (name, style) in ["find", "replace"].into_iter().zip(shown) {
        assert!(
            same(style.text, hex(THEME_TEXT)),
            "the {name} field types in the theme's textPrimary: {:?}",
            style.text
        );
        assert!(
            same(style.placeholder, hex(THEME_PLACEHOLDER)),
            "the {name} field shows the theme's placeholder: {:?}",
            style.placeholder
        );
    }
}
