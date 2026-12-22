use std::cell::RefCell;
use std::sync::Arc;

use ardia_state::tabs::Tab;
use ardia_theme::IconTheme;
use ardia_theme::icon_theme::{IconPixels, classify_icon};
use gpui::{SharedString, TextSystem, px};

use super::favicon::{BoundedLru, Favicon, favicon_of};

const SIDE: f32 = 16.0;
const SCALE: f32 = 2.0;
const KEPT: usize = 256;

thread_local! {
    static TEXT: RefCell<Option<Arc<TextSystem>>> = const { RefCell::new(None) };
    static THEMES: RefCell<BoundedLru<SharedString, IconTheme>> = RefCell::new(BoundedLru::new(KEPT));
}

pub fn draw_with(text: &Arc<TextSystem>) {
    TEXT.with(|slot| *slot.borrow_mut() = Some(Arc::clone(text)));
}

pub(crate) fn of_tab(tab: &Tab) -> Option<IconTheme> {
    match favicon_of("", None, tab.custom_icon.as_deref(), "") {
        Favicon::Emoji(emoji) => Some(theme_of(&emoji)),
        _ => None,
    }
}

fn theme_of(emoji: &SharedString) -> IconTheme {
    if let Some(theme) = THEMES.with(|themes| themes.borrow_mut().get(emoji).copied()) {
        return theme;
    }
    let Some(text) = TEXT.with(|slot| slot.borrow().clone()) else {
        return IconTheme::Default;
    };
    let theme = text
        .emoji_pixels(emoji, &gpui::font(crate::look::ui_font()), px(SIDE), SCALE)
        .map_or(IconTheme::Default, |(size, mut pixels)| {
            for pixel in pixels.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
            theme_of_drawn(&IconPixels {
                width: usize::try_from(size.width.0).unwrap_or(0),
                height: usize::try_from(size.height.0).unwrap_or(0),
                rgba: &pixels,
            })
        });
    remember(emoji, theme);
    theme
}

fn remember(emoji: &SharedString, theme: IconTheme) {
    THEMES.with(|themes| themes.borrow_mut().insert(emoji.clone(), theme));
}

fn theme_of_drawn(pixels: &IconPixels<'_>) -> IconTheme {
    match classify_icon(*pixels) {
        IconTheme::Template { mean, spread } => IconTheme::Blur { mean, spread },
        theme => theme,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_active_emoji_pin_gets_the_ring_a_site_icon_of_its_colour_gets() {
        let mut tab = Tab::new(
            ardia_state::TabId::new("pin"),
            ardia_state::WindowId::new("w"),
            ardia_state::ProfileId::default_profile(),
            "https://a.test/",
            0,
        );
        assert_eq!(of_tab(&tab), None, "a site icon keeps its own");
        let red = IconTheme::Blur {
            mean: ardia_theme::RgbaColor::hex(0xD93025),
            spread: 0.2,
        };
        remember(&"\u{1F680}".into(), red);
        tab.custom_icon = Some("\u{1F680}".into());
        assert_eq!(of_tab(&tab), Some(red));
    }

    #[test]
    fn an_emoji_is_themed_by_its_colours_and_never_turned_into_a_white_glyph() {
        let theme = |rgba: &[u8]| {
            theme_of_drawn(&IconPixels {
                width: rgba.len() / 4,
                height: 1,
                rgba,
            })
        };
        let red = theme(&[220, 30, 40, 255, 220, 30, 40, 255]);
        assert!(
            matches!(red, IconTheme::Blur { mean, .. } if mean.r > 0.8 && mean.g < 0.2),
            "one flat colour still gives a ring: {red:?}"
        );
        let mixed = theme(&[0, 180, 0, 255, 255, 255, 255, 255]);
        assert!(matches!(mixed, IconTheme::Blur { mean, .. } if mean.g > mean.r));
        assert_eq!(theme(&[0, 0, 0, 0]), IconTheme::Default);
    }
}
