use ardia_theme::theme_file::{base_theme_here, parse_theme_file};
use ardia_theme::{ProfileColor, RgbaColor};
use gpui::{Context, Hsla, TestAppContext, Window};

use crate::mock::MockUiHost;
use crate::onboarding::OnboardingWindowView;
use crate::onboarding::setup_screen::SetupCode;
use crate::primitives::theme_bridge::hsla;

const INK: &str = "#FF8800";

fn inks(
    view: &mut OnboardingWindowView,
    _: &mut Window,
    cx: &mut Context<OnboardingWindowView>,
) -> (Hsla, Hsla, RgbaColor) {
    let Some(SetupCode::Entering { input, .. }) = &view.setup_code else {
        panic!("the setup code field is open");
    };
    let field = input.read(cx).style().text;
    let accent = ProfileColor::Plum.spec().swatch;
    let preview = view.mock.preset_look(true, accent).t.text_primary;
    (view.look.p.text, field, preview)
}

#[gpui::test]
fn an_open_onboarding_follows_a_theme_file_change(cx: &mut TestAppContext) {
    let themed = RgbaColor::parse(INK).expect("a colour");
    let host = MockUiHost::fresh();
    let opened = host.clone();
    let handle = cx.add_window(|window, cx| OnboardingWindowView::open(opened, true, window, cx));
    handle
        .update(cx, |view, window, cx| view.open_setup_code(window, cx))
        .unwrap();
    cx.run_until_parked();
    let (window, field, preview) = handle.update(cx, inks).unwrap();
    assert_ne!(window, hsla(themed), "the stock ink is not the theme's");
    assert_ne!(field, hsla(themed));
    assert_ne!(preview, themed);

    let text = serde_json::json!({
        "dark": {"textPrimary": INK},
        "light": {"textPrimary": INK},
    })
    .to_string();
    let parsed = parse_theme_file("custom.json", &text);
    assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
    let _theme = base_theme_here(parsed.roles);
    host.set_official_plugins(None, None);
    cx.run_until_parked();

    let (window, field, preview) = handle.update(cx, inks).unwrap();
    assert_eq!(window, hsla(themed), "the window");
    assert_eq!(field, hsla(themed), "the open setup code field");
    assert_eq!(preview, themed, "the preview browser");
}
