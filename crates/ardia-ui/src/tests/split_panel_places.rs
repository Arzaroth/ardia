use ardia_state::model::Orientation;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::Popover;
use ardia_state::{Action, TabId};
use gpui::{Bounds, Pixels, TestAppContext};

use super::support::{Browser, SteppedClock, apply_settings_and_redraw, send_and_park as send};
use crate::host_data::{CastPanel, ExtensionPopupView};
use crate::mock::HostCall;
use crate::msg::Msg;
use crate::sidebar::motion_clock;
use crate::site::PAGE_MARGIN;
use crate::site::model::{
    BlockedPopupItem, HiddenElement, HiddenList, SitePage, SitePanel, ZOOM_BUBBLE_TIMEOUT_MS,
};
use crate::site::render::HIDDEN_ELEMENTS_POPOVER;
use crate::window::layout::Rect;

const TOOLBAR: &str = "toolbar";
const SIDEBAR: &str = "sidebar";
const BUBBLE: &str = "site-zoom-panel";

fn open(cx: &mut TestAppContext, pages: usize, address: &str) -> (Browser, Vec<TabId>) {
    let browser = Browser::open(cx);
    browser
        .visual(cx)
        .simulate_resize(gpui::size(gpui::px(1700.), gpui::px(1100.)));
    apply_settings_and_redraw(
        &browser,
        cx,
        SettingsPatch::new().set("addressBar", address),
    );
    let tabs = (0..pages)
        .map(|page| browser.new_tab(cx, &format!("https://pane-{page}.example/")))
        .collect();
    (browser, tabs)
}

fn open_split(
    cx: &mut TestAppContext,
    panes: usize,
    orientation: Orientation,
    address: &str,
) -> (Browser, Vec<TabId>) {
    let (browser, tabs) = open(cx, panes, address);
    browser.split_tabs(cx, tabs.clone(), orientation);
    browser.settle_split_motion(cx);
    browser.redraw(cx);
    (browser, tabs)
}

fn focus(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) {
    browser.act(cx, Action::ActivateTab { tab: tab.clone() });
    browser.redraw(cx);
}

fn page_of(browser: &Browser, cx: &mut TestAppContext) -> Rect {
    browser.view(cx, |view| view.layout.expect("laid out").page())
}

fn pane_of(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) -> Rect {
    let page = page_of(browser, cx);
    browser.view(cx, |view| view.active_pane(page, tab))
}

fn settle(browser: &Browser, cx: &mut TestAppContext) {
    motion_clock::advance(crate::primitives::tokens::duration::LONG);
    browser.redraw(cx);
}

fn zoom(browser: &Browser, cx: &mut TestAppContext) -> Bounds<Pixels> {
    browser.keys(cx, "cmd-=");
    settle(browser, cx);
    browser.drawn(cx, BUBBLE)
}

fn wait_for_the_bubble_to_close(browser: &Browser, cx: &mut TestAppContext) {
    let past_close = std::time::Duration::from_millis(ZOOM_BUBBLE_TIMEOUT_MS + 100);
    motion_clock::advance(past_close);
    cx.executor().advance_clock(past_close);
    cx.run_until_parked();
    settle(browser, cx);
    assert!(browser.bounds(cx, BUBBLE).is_none());
}

fn assert_inside(panel: Bounds<Pixels>, pane: Rect, case: &str) {
    let (left, top) = (f32::from(panel.left()), f32::from(panel.top()));
    let (right, bottom) = (f32::from(panel.right()), f32::from(panel.bottom()));
    assert!(
        left >= pane.x - 0.5
            && right <= pane.right() + 0.5
            && top >= pane.y - 0.5
            && bottom <= pane.bottom() + 0.5,
        "{case}: {panel:?} belongs over {pane:?}"
    );
}

#[gpui::test]
fn the_zoom_bubble_opens_over_the_pane_that_zoomed(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for address in [TOOLBAR, SIDEBAR] {
        for orientation in [Orientation::Horizontal, Orientation::Vertical] {
            for panes in [2, 3] {
                let (browser, tabs) = open_split(cx, panes, orientation, address);
                for (at, tab) in tabs.iter().enumerate() {
                    let case = format!("{address}, {orientation:?}, pane {at} of {panes}");
                    focus(&browser, cx, tab);
                    let bubble = zoom(&browser, cx);
                    assert_inside(bubble, pane_of(&browser, cx, tab), &case);
                    assert_eq!(zoom(&browser, cx), bubble, "{case}: zooming again");
                    wait_for_the_bubble_to_close(&browser, cx);
                }
            }
        }
    }
}

#[gpui::test]
fn the_zoom_bubble_stays_on_its_pane_until_another_pane_zooms(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for address in [TOOLBAR, SIDEBAR] {
        let (browser, tabs) = open_split(cx, 3, Orientation::Horizontal, address);
        focus(&browser, cx, &tabs[1]);
        let bubble = zoom(&browser, cx);
        focus(&browser, cx, &tabs[0]);
        settle(&browser, cx);
        assert_eq!(browser.drawn(cx, BUBBLE), bubble, "{address}");
        if address == TOOLBAR {
            let badge = f32::from(browser.drawn(cx, "url-zoom").center().x);
            let pane = pane_of(&browser, cx, &tabs[1]);
            assert!(
                pane.x < badge && badge < pane.right(),
                "the pressed Zoom button stays in the pane that zoomed: {badge} in {pane:?}"
            );
        }
        let moved = zoom(&browser, cx);
        assert_inside(moved, pane_of(&browser, cx, &tabs[0]), address);
        wait_for_the_bubble_to_close(&browser, cx);
    }
}

#[gpui::test]
fn one_page_keeps_the_zoom_bubble_in_its_corner(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for address in [TOOLBAR, SIDEBAR] {
        let (browser, _) = open(cx, 1, address);
        let bubble = zoom(&browser, cx);
        let page = page_of(&browser, cx);
        let margin = if address == TOOLBAR {
            page.right() - f32::from(bubble.right())
        } else {
            f32::from(bubble.left()) - page.x
        };
        assert!((margin - PAGE_MARGIN).abs() < 0.5, "{address}: {margin}");
        let top = f32::from(bubble.top()) - page.y;
        let gap = ardia_theme::layout::panel::POPOVER_MARGIN;
        assert!((top - gap).abs() < 0.5, "{address}: {top}");
    }
}

fn offer_every_panel(browser: &Browser, tab: &TabId) {
    let popups = vec![BlockedPopupItem {
        id: "pop-1".into(),
        url: "https://ads.example/x".into(),
        origin: "https://pane-0.example".into(),
    }];
    let page = SitePage {
        popups,
        ..SitePage::default()
    };
    browser.host.set_site_page(tab.clone(), Some(page));
    let elements = vec![HiddenElement {
        filter: "pane-0.example##.ad".into(),
        host: "pane-0.example".into(),
        selector: ".ad".into(),
        session: false,
    }];
    let panel = SitePanel {
        hidden: Some(HiddenList {
            host: "pane-0.example".into(),
            elements,
        }),
        ..SitePanel::default()
    };
    browser.host.set_site_panel(tab.clone(), panel);
    let cast = CastPanel {
        tab: Some(tab.clone()),
        dialog_id: 1,
        header: String::new(),
        devices: Vec::new(),
        permission_rejected: false,
        screen: false,
    };
    browser.host.set_cast_panel(tab.clone(), Some(cast));
}

fn show(browser: &Browser, cx: &mut TestAppContext, popover: Option<Popover>) {
    let window = browser.window.clone();
    browser.act(cx, Action::SetPopover { window, popover });
    settle(browser, cx);
}

#[gpui::test]
fn panels_opened_without_a_button_open_over_the_focused_pane(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for address in [TOOLBAR, SIDEBAR] {
        for orientation in [Orientation::Horizontal, Orientation::Vertical] {
            let (browser, tabs) = open_split(cx, 2, orientation, address);
            for tab in &tabs {
                focus(&browser, cx, tab);
                offer_every_panel(&browser, tab);
                let pane = pane_of(&browser, cx, tab);
                let hidden = Popover::Custom(HIDDEN_ELEMENTS_POPOVER.to_owned());
                for (popover, panel) in [
                    (Popover::SiteControls, "site-controls"),
                    (Popover::BlockedPopups, "site-blocked-popups"),
                    (hidden, "site-hidden-elements"),
                    (Popover::Cast(tab.clone(), 1), "cast-popover"),
                ] {
                    if popover == Popover::SiteControls && address == SIDEBAR {
                        continue;
                    }
                    show(&browser, cx, Some(popover));
                    let drawn = browser.drawn(cx, panel);
                    let case = format!("{address}, {orientation:?}, {panel}");
                    assert!(
                        f32::from(drawn.left()) >= pane.x - 0.5
                            && f32::from(drawn.right()) <= pane.right() + 0.5
                            && f32::from(drawn.top()) >= pane.y - 0.5
                            && f32::from(drawn.top()) < pane.bottom(),
                        "{case}: {drawn:?} belongs over {pane:?}"
                    );
                    show(&browser, cx, None);
                }
            }
        }
    }
}

fn popup_without_an_anchor(height: f32) -> ExtensionPopupView {
    ExtensionPopupView {
        extension_id: "ext-a".into(),
        anchor: None,
        name: "Alpha".into(),
        view: None,
        size: (280.0, height),
        content_scale: None,
        sized: true,
    }
}

#[gpui::test]
fn a_tall_extension_popup_keeps_its_height_over_a_short_pane(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for address in [TOOLBAR, SIDEBAR] {
        let (browser, tabs) = open_split(cx, 2, Orientation::Vertical, address);
        let split = browser
            .state()
            .split_of(tabs[1].as_str())
            .expect("a split")
            .id
            .clone();
        let sizes = vec![0.8, 0.2];
        browser.act(cx, Action::ResizeSplit { split, sizes });
        browser.settle_split_motion(cx);
        focus(&browser, cx, &tabs[1]);
        let pane = pane_of(&browser, cx, &tabs[1]);
        assert!(pane.h < 400.0, "{address}: a short bottom pane, {pane:?}");
        let show = |cx: &mut TestAppContext, height: f32| {
            let popup = Some(popup_without_an_anchor(height));
            browser
                .host
                .set_extension_popup(browser.window.clone(), popup);
            settle(&browser, cx);
            browser.drawn(cx, "extension-popup")
        };
        let edge = crate::popovers::extensions::POPUP_EDGE;
        let drawn = show(cx, 400.0);
        assert_eq!(f32::from(drawn.size.height), 401.0, "{address}: {drawn:?}");
        assert!(
            f32::from(drawn.bottom()) <= 1100.0 - edge,
            "{address}: {drawn:?}"
        );
        let (left, right) = (f32::from(drawn.left()), f32::from(drawn.right()));
        assert!(
            pane.x <= left && right <= pane.right(),
            "{address}: {drawn:?}"
        );

        let short = gpui::size(gpui::px(1700.), gpui::px(500.));
        browser.visual(cx).simulate_resize(short);
        browser.settle_split_motion(cx);
        let drawn = show(cx, 600.0);
        assert!(f32::from(drawn.top()) >= edge, "{address}: {drawn:?}");
        assert!(
            f32::from(drawn.bottom()) <= 500.0 - edge + 0.5,
            "{address}: {drawn:?}"
        );
        let page = page_of(&browser, cx);
        assert!(
            f32::from(drawn.size.height) > page.h / 2.0,
            "{address}: {drawn:?}"
        );
    }
}

#[gpui::test]
fn an_extension_popup_opened_by_a_shortcut_opens_over_the_focused_pane(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for orientation in [Orientation::Horizontal, Orientation::Vertical] {
        let (browser, tabs) = open_split(cx, 2, orientation, TOOLBAR);
        for tab in &tabs {
            focus(&browser, cx, tab);
            let popup = popup_without_an_anchor(220.0);
            let window = browser.window.clone();
            browser
                .host
                .set_extension_popup(window.clone(), Some(popup));
            settle(&browser, cx);
            let drawn = browser.drawn(cx, "extension-popup");
            assert_inside(
                drawn,
                pane_of(&browser, cx, tab),
                &format!("{orientation:?}"),
            );
            browser.host.set_extension_popup(window, None);
            settle(&browser, cx);
        }
    }
}

#[gpui::test]
fn site_controls_stay_beside_the_sidebar_that_holds_their_button(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, tabs) = open_split(cx, 2, Orientation::Horizontal, SIDEBAR);
    let left = page_of(&browser, cx).x + PAGE_MARGIN;
    for tab in &tabs {
        focus(&browser, cx, tab);
        show(&browser, cx, Some(Popover::SiteControls));
        let drawn = browser.drawn(cx, "site-controls");
        assert!((f32::from(drawn.left()) - left).abs() < 0.5, "{drawn:?}");
        show(&browser, cx, None);
    }
}

#[gpui::test]
fn native_site_controls_point_at_the_focused_pane(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, tabs) = open_split(cx, 3, Orientation::Horizontal, TOOLBAR);
    browser.host.set_native_popovers(true);
    for tab in &tabs {
        focus(&browser, cx, tab);
        browser.host.take_calls();
        send(&browser, cx, Msg::TogglePopover(Popover::SiteControls));
        browser.redraw(cx);
        let shown = browser
            .host
            .take_calls()
            .into_iter()
            .find_map(|call| match call {
                HostCall::ShowPopover(json) => {
                    serde_json::from_str::<serde_json::Value>(&json).ok()
                }
                _ => None,
            });
        let shown = shown.expect("a native popover");
        let x = shown["anchor"][0].as_f64().expect("an anchor") as f32;
        let pane = pane_of(&browser, cx, tab);
        assert!(pane.x <= x && x <= pane.right(), "{x} in {pane:?}");
        send(&browser, cx, Msg::TogglePopover(Popover::SiteControls));
        browser.redraw(cx);
    }
}
