use std::cell::Cell;
use std::sync::{Arc, LazyLock};

use anyhow::{Context as _, Result};
use gpui::{
    DevicePixels, PlatformAtlas, PlatformHeadlessRenderer, PlatformTextSystem, Scene, Size,
    WindowBackgroundAppearance,
};

use crate::{DirectWriteTextSystem, DirectXDevices, DirectXRenderer, FontInfo};

const WINDOWS_DEFAULT_GAMMA: f32 = 1.8;
const WINDOWS_DEFAULT_GRAYSCALE_CONTRAST: f32 = 1.0;
const WINDOWS_DEFAULT_CLEARTYPE_CONTRAST: f32 = 0.5;

thread_local! {
    static PINS_TEXT_SETTINGS: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn pinned_font_info() -> Option<&'static FontInfo> {
    static PINNED: LazyLock<FontInfo> = LazyLock::new(|| FontInfo {
        gamma_ratios: gpui::get_gamma_correction_ratios(WINDOWS_DEFAULT_GAMMA),
        grayscale_enhanced_contrast: WINDOWS_DEFAULT_GRAYSCALE_CONTRAST,
        subpixel_enhanced_contrast: WINDOWS_DEFAULT_CLEARTYPE_CONTRAST,
        is_bgr: false,
    });
    PINS_TEXT_SETTINGS.get().then(|| &*PINNED)
}

fn with_pinned_text_settings<R>(draw: impl FnOnce() -> R) -> R {
    let outer = PINS_TEXT_SETTINGS.replace(true);
    let _restore = gpui_util::defer(move || PINS_TEXT_SETTINGS.set(outer));
    draw()
}

pub fn headless_text_system() -> Result<Arc<dyn PlatformTextSystem>> {
    Ok(Arc::new(DirectWriteTextSystem::new()?))
}

pub struct DirectXHeadlessRenderer(DirectXRenderer);

impl DirectXHeadlessRenderer {
    pub fn new() -> Result<Self> {
        let devices = DirectXDevices::new_warp()?;
        with_pinned_text_settings(|| DirectXRenderer::without_window(&devices)).map(Self)
    }

    fn draw<R>(
        &mut self,
        size: Size<DevicePixels>,
        draw: impl FnOnce(&mut DirectXRenderer) -> Result<R>,
    ) -> Result<R> {
        anyhow::ensure!(
            size.width.0 > 0 && size.height.0 > 0,
            "invalid headless render target size: {size:?}"
        );
        self.0.resize(size)?;
        with_pinned_text_settings(|| draw(&mut self.0))
    }
}

impl PlatformHeadlessRenderer for DirectXHeadlessRenderer {
    fn render_scene_to_image(
        &mut self,
        scene: &Scene,
        size: Size<DevicePixels>,
    ) -> Result<image::RgbaImage> {
        self.draw(size, |renderer| {
            renderer.render_to_image(scene, WindowBackgroundAppearance::Opaque)
        })
    }

    fn render_scene(&mut self, scene: &Scene, size: Size<DevicePixels>) -> Result<()> {
        self.draw(size, |renderer| {
            renderer.render(scene, WindowBackgroundAppearance::Opaque)?;
            let devices = renderer.devices.as_ref().context("devices missing")?;
            unsafe { devices.device_context.Flush() };
            Ok(())
        })
    }

    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.0.sprite_atlas()
    }
}

#[cfg(test)]
mod tests {
    use gpui::{
        AppContext as _, BoxShadow, Context, HeadlessAppContext, IntoElement, ParentElement as _,
        Render, Styled as _, Window, black, div, point, px, rgb, size, white,
    };
    use image::{Rgba, RgbaImage};

    use super::*;

    const SOLID: Rgba<u8> = Rgba([0x20, 0x50, 0xc0, 0xff]);
    const ROUNDED: Rgba<u8> = Rgba([0xc0, 0x20, 0x20, 0xff]);
    const WHITE: Rgba<u8> = Rgba([0xff; 4]);

    struct Picture;

    impl Render for Picture {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let at = |left, top, width, height| {
                let item = div().absolute().left(px(left)).top(px(top));
                item.w(px(width)).h(px(height))
            };
            let shadow = BoxShadow {
                blur_radius: px(8.),
                ..BoxShadow::new(px(0.), px(0.), black())
            };
            div()
                .size_full()
                .relative()
                .bg(white())
                .child(at(0., 0., 40., 40.).bg(rgb(0x2050c0)))
                .child(at(20., 20., 20., 20.).opacity(0.5).bg(white()))
                .child(at(50., 5., 30., 30.).rounded(px(10.)).bg(rgb(0xc02020)))
                .child(at(95., 10., 20., 20.).bg(white()).shadow(vec![shadow]))
                .child(
                    at(5., 50., 110., 25.)
                        .font_family("IBM Plex Sans")
                        .text_size(px(16.))
                        .text_color(black())
                        .child("Ardia draws"),
                )
        }
    }

    fn picture() -> Result<RgbaImage> {
        let mut cx =
            HeadlessAppContext::with_platform(headless_text_system()?, Arc::new(()), || {
                Ok(Some(Box::new(DirectXHeadlessRenderer::new()?)))
            });
        cx.text_system().add_fonts(vec![
            include_bytes!("../../../gpui/resources/fonts/ibm-plex-sans/IBMPlexSans-Regular.ttf")
                .as_slice()
                .into(),
        ])?;
        let families = cx.text_system().all_font_names();
        assert!(families.iter().any(|family| family == "IBM Plex Sans"));
        let window = cx.open_window(size(px(120.), px(80.)), |_, cx| cx.new(|_| Picture))?;
        cx.run_until_parked();
        cx.capture_screenshot(window.into())
    }

    fn device_size(width: i32, height: i32) -> Size<DevicePixels> {
        size(DevicePixels(width), DevicePixels(height))
    }

    #[test]
    fn a_view_is_drawn_without_a_window_and_the_same_every_time() -> Result<()> {
        let image = picture()?;
        assert_eq!(image.dimensions(), (240, 160));
        assert_eq!(*image.get_pixel(20, 20), SOLID);
        assert_eq!(*image.get_pixel(130, 40), ROUNDED);
        assert_eq!(*image.get_pixel(101, 11), WHITE, "the corner is cut off");
        let Rgba([shade, _, _, _]) = *image.get_pixel(210, 64);
        assert!((20..235).contains(&shade), "no soft shadow: {shade}");
        let Rgba([red, green, blue, alpha]) = *image.get_pixel(60, 60);
        for (channel, blended) in [(red, 0x90), (green, 0xa8), (blue, 0xe0), (alpha, 0xff)] {
            assert!(
                channel.abs_diff(blended) <= 1,
                "{:?}",
                image.get_pixel(60, 60)
            );
        }
        let text = (100..150).flat_map(|y| (0..240).map(move |x| (x, y)));
        let text = text.map(|(x, y)| image.get_pixel(x, y).0);
        let (mut inked, mut colored) = (0, 0);
        for [red, green, blue, _] in text {
            inked += usize::from(red < 128);
            colored += usize::from(red != green || green != blue);
        }
        assert!((300..3000).contains(&inked), "{inked} dark text pixels");
        assert_eq!(colored, 0, "ClearType would color the text's edges");
        assert!(picture()? == image, "a second renderer drew other bytes");
        Ok(())
    }

    #[test]
    fn a_renderer_follows_each_requested_size() -> Result<()> {
        let mut scene = Scene::default();
        let bounds = gpui::Bounds {
            origin: point(gpui::ScaledPixels(2.), gpui::ScaledPixels(2.)),
            size: size(gpui::ScaledPixels(4.), gpui::ScaledPixels(3.)),
        };
        scene.insert_primitive(gpui::Quad {
            bounds,
            content_mask: gpui::ContentMask { bounds },
            background: rgb(0xc02020).into(),
            ..Default::default()
        });
        scene.finish();
        let mut renderer = DirectXHeadlessRenderer::new()?;
        let small = renderer.render_scene_to_image(&scene, device_size(13, 7))?;
        let large = renderer.render_scene_to_image(&scene, device_size(300, 200))?;
        for (image, dimensions) in [(&small, (13, 7)), (&large, (300, 200))] {
            assert_eq!(image.dimensions(), dimensions);
            assert_eq!(*image.get_pixel(3, 3), ROUNDED);
            let inked = image.pixels().filter(|pixel| **pixel != WHITE).count();
            assert_eq!(inked, 12);
        }
        renderer.render_scene(&Scene::default(), device_size(13, 7))?;
        assert!(renderer.render_scene_to_image(&scene, device_size(13, 7))? == small);
        assert!(renderer.render_scene(&scene, device_size(0, 7)).is_err());
        Ok(())
    }

    #[test]
    fn an_empty_scene_is_an_empty_window() -> Result<()> {
        let mut renderer = DirectXHeadlessRenderer::new()?;
        let image = renderer.render_scene_to_image(&Scene::default(), device_size(9, 5))?;
        assert_eq!(image.dimensions(), (9, 5));
        assert!(image.pixels().all(|pixel| *pixel == WHITE));
        Ok(())
    }

    #[test]
    fn text_settings_are_pinned_only_while_a_headless_renderer_draws() {
        let system: *const FontInfo = DirectXRenderer::get_font_info();
        let pinned = with_pinned_text_settings(DirectXRenderer::get_font_info);
        assert!(!std::ptr::eq(system, pinned));
        assert_eq!(pinned.gamma_ratios, gpui::get_gamma_correction_ratios(1.8));
        assert!(std::ptr::eq(system, DirectXRenderer::get_font_info()));
    }
}
