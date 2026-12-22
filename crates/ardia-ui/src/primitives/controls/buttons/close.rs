use super::*;

#[derive(IntoElement)]
pub struct CloseButton {
    pub(super) id: ElementId,
    tip: SharedString,
    p: Palette,
    ink: Option<Hsla>,
    first_focus: Option<FirstFocus>,
    on_click: Option<ClickHandler>,
}

impl CloseButton {
    pub fn new(id: impl Into<ElementId>, p: &Palette) -> Self {
        CloseButton {
            id: id.into(),
            tip: "Dismiss".into(),
            p: *p,
            ink: None,
            first_focus: None,
            on_click: None,
        }
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tip = crate::i18n::shared(text.into());
        self
    }

    pub fn color(mut self, ink: Hsla) -> Self {
        self.ink = Some(ink);
        self
    }

    pub(crate) fn first_focus(mut self, first: Option<FirstFocus>) -> Self {
        self.first_focus = first;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl CloseButton {
    pub(in crate::primitives::controls) fn stock(
        self,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let p = self.p;
        if let Some(first) = &self.first_focus {
            first.is(keyboard_focus(
                &self.id,
                self.on_click.is_some(),
                window,
                cx,
            ));
        }
        let Pressable {
            element,
            shown,
            focused,
        } = interactive(
            self.id,
            Some(ICON_PRESS_SCALE),
            self.on_click.is_some(),
            window,
            cx,
            |hovered, _| hovered,
            false,
        );
        let corner = radius::control().min(capsule(PANEL_CLOSE_BOX));
        clicks(element, self.on_click, Some(self.tip.clone()))
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .tooltip(tooltip(self.tip, &p))
            .size(px(PANEL_CLOSE_BOX))
            .children(hover_fill(shown, p.toolbar_hover, corner))
            .child(div().relative().child(scaled_glyph(
                Icon::XMark,
                PANEL_CLOSE_GLYPH,
                PANEL_CLOSE_GLYPH_BOX,
                self.ink.unwrap_or(p.text_secondary),
                shown.scale,
                SymbolWeight::Semibold,
            )))
            .when(focused, |this| {
                this.child(focus_ring(p.form_accent, corner, false))
            })
    }
}
