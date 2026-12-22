use gpui::{InteractiveElement, IntoElement, ParentElement, Styled, div};

use super::ImportWindowView;
use crate::host_data::UnreadReason;
use crate::platform_copy::{PLATFORM, Platform, browsers_not_answered};
use crate::primitives::controls::{Notice, NoticeTone, spinner};
use crate::scale::px;
use ardia_theme::tokens::space;

const MOST_NAMED: usize = 3;

pub fn missing_note(name: &str) -> String {
    crate::i18n::tf(
        "{name} has no data to import yet: open it once, or pick another browser.",
        &[("name", name)],
    )
}

fn named(names: &[&str]) -> String {
    match names {
        [first, second] => crate::i18n::tf("{a} and {b}", &[("a", first), ("b", second)]),
        [first, second, third] => crate::i18n::tf(
            "{a}, {b} and {c}",
            &[("a", first), ("b", second), ("c", third)],
        ),
        _ => names.concat(),
    }
}

pub fn no_answer_note(names: &[&str], platform: Platform) -> String {
    crate::i18n::tf(
        browsers_not_answered(platform, names.len(), MOST_NAMED),
        &[("name", &named(names))],
    )
}

pub fn failed_note(names: &[&str]) -> String {
    if names.len() > MOST_NAMED {
        return crate::i18n::t(
            "Ardia couldn't read data from several browsers. Close this window and open Import again to retry.",
        )
        .to_owned();
    }
    crate::i18n::tf(
        "Ardia couldn't read data from {name}. Close this window and open Import again to retry.",
        &[("name", &named(names))],
    )
}

pub(super) fn missing_notice(name: &str, p: &crate::look::Palette) -> gpui::AnyElement {
    notice("import-missing-source", missing_note(name), p)
}

fn notice(id: &'static str, text: String, p: &crate::look::Palette) -> gpui::AnyElement {
    div()
        .mb(px(space::L))
        .child(Notice::new(id, NoticeTone::Info, text, p))
        .into_any_element()
}

pub(super) fn unread_rows(view: &ImportWindowView) -> Option<gpui::AnyElement> {
    let p = view.look.p;
    let names = |reason: UnreadReason| -> Vec<&str> {
        view.unread
            .iter()
            .filter(|browser| browser.reason == reason)
            .map(|browser| browser.name.as_str())
            .collect()
    };
    if view.unread.is_empty() {
        return None;
    }
    let mut rows = div()
        .debug_selector(|| "import-unread".into())
        .mt(px(space::L));
    if !names(UnreadReason::Looking).is_empty() {
        rows = rows.child(
            div()
                .debug_selector(|| "import-still-looking".into())
                .mb(px(space::L))
                .flex()
                .justify_center()
                .child(spinner(16., p.text_secondary)),
        );
    }
    let quiet = names(UnreadReason::NoAnswer);
    if !quiet.is_empty() {
        rows = rows.child(notice(
            "import-no-answer",
            no_answer_note(&quiet, PLATFORM),
            &p,
        ));
    }
    let failed = names(UnreadReason::Failed);
    if !failed.is_empty() {
        rows = rows.child(notice("import-failed-lookup", failed_note(&failed), &p));
    }
    Some(rows.into_any_element())
}
