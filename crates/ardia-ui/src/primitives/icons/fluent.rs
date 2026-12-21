use std::cell::OnceCell;

use gpui::{App, Bounds, Hsla, Pixels, SharedString, TextAlign, TextRun, Window, point};

use super::Icon;

pub const FAMILIES: [&str; 2] = ["Segoe Fluent Icons", "Segoe MDL2 Assets"];

thread_local! {
    static FAMILY: OnceCell<Option<SharedString>> = const { OnceCell::new() };
}

pub fn glyph(icon: Icon) -> Option<char> {
    Some(match icon {
        Icon::LineThree => '\u{E700}',
        Icon::ChevronDown => '\u{E70D}',
        Icon::ChevronUp => '\u{E70E}',
        Icon::ChevronLeft => '\u{E76B}',
        Icon::ChevronRight => '\u{E76C}',
        Icon::Plus | Icon::PlusApp => '\u{E710}',
        Icon::XMark => '\u{E711}',
        Icon::Ellipsis => '\u{E712}',
        Icon::Gear => '\u{E713}',
        Icon::Link => '\u{E71B}',
        Icon::Mic => '\u{E720}',
        Icon::Search => '\u{E721}',
        Icon::ArrowRight => '\u{E72A}',
        Icon::Reload => '\u{E72C}',
        Icon::Share => '\u{E72D}',
        Icon::Lock => '\u{E72E}',
        Icon::Star => '\u{E734}',
        Icon::StarFill => '\u{E735}',
        Icon::Minus => '\u{E738}',
        Icon::Check => '\u{E73E}',
        Icon::Trash => '\u{E74D}',
        Icon::Save => '\u{E74E}',
        Icon::SpeakerSlash => '\u{E74F}',
        Icon::Speaker => '\u{E767}',
        Icon::Printer => '\u{E749}',
        Icon::Globe => '\u{E774}',
        Icon::Warning => '\u{E7BA}',
        Icon::Power => '\u{E7E8}',
        Icon::History => '\u{E81C}',
        Icon::Download | Icon::ArrowDownCircle => '\u{E896}',
        Icon::QuestionCircle => '\u{E897}',
        Icon::Folder => '\u{E8B7}',
        Icon::Copy | Icon::PlusSquareOnSquare => '\u{E8C8}',
        Icon::SidebarLeft => '\u{E90C}',
        Icon::SidebarRight => '\u{E90D}',
        Icon::Info => '\u{E946}',
        Icon::Pin => '\u{E718}',
        Icon::PinSlash => '\u{E77A}',
        Icon::Puzzle | Icon::PuzzleExtension => '\u{EA86}',
        Icon::Incognito => '\u{E727}',
        Icon::Moon | Icon::MoonZzz => '\u{E708}',
        Icon::Sliders => '\u{E9E9}',
        Icon::Expand => '\u{E740}',
        Icon::Doc => '\u{E7C3}',
        Icon::Person => '\u{E77B}',
        Icon::PersonPair | Icon::PersonTwo => '\u{E716}',
        Icon::Key => '\u{E8D7}',
        Icon::Calendar => '\u{E787}',
        Icon::Envelope => '\u{E715}',
        Icon::Tv | Icon::Display => '\u{E7F4}',
        Icon::Laptop => '\u{E7F8}',
        Icon::Calculator => '\u{E8EF}',
        Icon::Palette => '\u{E790}',
        Icon::Keyboard => '\u{E765}',
        Icon::CreditCard => '\u{E8C7}',
        Icon::House => '\u{E80F}',
        Icon::Sun => '\u{E706}',
        Icon::Eye => '\u{E890}',
        Icon::EyeSlash => '\u{ED1A}',
        Icon::Shield => '\u{EA18}',
        Icon::ListBullet => '\u{E8FD}',
        Icon::Undo => '\u{E7A7}',
        Icon::Window => '\u{E737}',
        Icon::AddWindow => '\u{E8A7}',
        Icon::ArrowUpRight | Icon::ArrowUpForward => '\u{E8AD}',
        Icon::Import => '\u{E8B5}',
        Icon::MoveTo => '\u{E8DE}',
        Icon::Grid => '\u{F0E2}',
        Icon::Tag => '\u{E8EC}',
        Icon::DevTools => '\u{E943}',
        _ => return None,
    })
}

fn family(window: &Window) -> Option<SharedString> {
    FAMILY.with(|family| {
        family
            .get_or_init(|| {
                let installed = window.text_system().all_font_names();
                FAMILIES
                    .into_iter()
                    .find(|wanted| installed.iter().any(|name| name == wanted))
                    .map(SharedString::new_static)
            })
            .clone()
    })
}

pub(super) fn paint(
    icon: Icon,
    side: Pixels,
    color: Hsla,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let Some(glyph) = glyph(icon) else {
        return false;
    };
    let Some(family) = family(window) else {
        return false;
    };
    let text = SharedString::from(glyph.to_string());
    let run = TextRun {
        len: text.len(),
        font: gpui::font(family),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window.text_system().shape_line(text, side, &[run], None);
    let origin = point(
        bounds.center().x - line.width / 2.0,
        bounds.origin.y + (bounds.size.height - side) / 2.0,
    );
    line.paint(origin, side, TextAlign::Left, None, window, cx)
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mapped_icon_is_a_private_use_glyph_of_the_segoe_icon_fonts() {
        for icon in [
            Icon::Ellipsis,
            Icon::SidebarLeft,
            Icon::ChevronLeft,
            Icon::Reload,
            Icon::Gear,
            Icon::Plus,
        ] {
            let glyph = glyph(icon).expect("a chrome icon has a Windows glyph");
            assert!(('\u{E700}'..='\u{F8FF}').contains(&glyph), "{glyph:?}");
        }
        assert_eq!(glyph(Icon::ArdiaMark), None);
    }
}
