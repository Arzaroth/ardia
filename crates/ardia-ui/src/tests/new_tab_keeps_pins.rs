use ardia_state::model::TabPin;
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, PageUpdate, TabId};
use gpui::TestAppContext;

use super::support::{Browser, apply_settings};
use crate::mock::HostCall;

#[derive(Clone, Copy, Debug)]
enum Before {
    Nothing,
    AddressBarOpen,
    AddressBarClosed,
}

fn navigations(browser: &Browser) -> Vec<(TabId, String)> {
    browser
        .host
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            HostCall::Navigate { tab, input, .. } => Some((tab, input)),
            _ => None,
        })
        .collect()
}

fn command_t_from_a_pinned_tab(
    cx: &mut TestAppContext,
    opens: &str,
    pin: TabPin,
    before: Before,
    typed: &str,
) -> Result<(), String> {
    let browser = Browser::open(cx);
    apply_settings(&browser, cx, SettingsPatch::new().set("newTabOpens", opens));
    let pinned = browser.new_tab(cx, "https://pinned.example/");
    browser.set_pin(cx, &pinned, Some(pin.clone()));
    browser.activate_tab(cx, &pinned);
    match before {
        Before::Nothing => {}
        Before::AddressBarOpen => browser.keys(cx, "cmd-l"),
        Before::AddressBarClosed => browser.keys(cx, "cmd-l escape"),
    }
    let label = format!("newTabOpens={opens} pin={pin:?} before={before:?} typed={typed}");
    let already = navigations(&browser).len();
    browser.keys(cx, "cmd-t");
    let opened = browser.active();
    if opened != pinned {
        for loading in [true, false] {
            browser.act(
                cx,
                Action::UpdatePage {
                    tab: opened.clone(),
                    update: PageUpdate {
                        loading: Some(loading),
                        ..PageUpdate::default()
                    },
                },
            );
        }
    }
    browser.typed(cx, typed);
    browser.keys(cx, "enter");
    let went: Vec<_> = navigations(&browser).split_off(already);
    let state = browser.state();
    if went.iter().any(|(tab, _)| tab == &pinned) {
        return Err(format!(
            "{label}: the typed address navigated the pinned tab: {went:?}"
        ));
    }
    let Some(pinned_now) = state.tab(pinned.as_str()) else {
        return Err(format!("{label}: the pinned tab is gone"));
    };
    if pinned_now.url != "https://pinned.example/" {
        return Err(format!(
            "{label}: the pinned tab now shows {}",
            pinned_now.url
        ));
    }
    let landed = state.tabs.values().find(|tab| {
        tab.id != pinned
            && (tab.url.starts_with(typed)
                || went
                    .iter()
                    .any(|(id, input)| id == &tab.id && input.starts_with(typed)))
    });
    match landed {
        Some(tab) if tab.pin.is_none() => Ok(()),
        Some(tab) => Err(format!(
            "{label}: the typed address opened in another pinned tab {:?}",
            tab.id
        )),
        None => Err(format!(
            "{label}: the typed address never reached a new tab: {went:?}"
        )),
    }
}

#[gpui::test]
fn command_t_then_an_address_opens_a_new_tab_and_never_the_pinned_one(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    for opens in ["page", "commandBar"] {
        for pin in [TabPin::Row, TabPin::TILE] {
            for before in [
                Before::Nothing,
                Before::AddressBarOpen,
                Before::AddressBarClosed,
            ] {
                for typed in [
                    "https://typed.example/",
                    "https://pinned.example/",
                    "https://pinned.example/other",
                ] {
                    if let Err(failure) =
                        command_t_from_a_pinned_tab(cx, opens, pin.clone(), before, typed)
                    {
                        failures.push(failure);
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
