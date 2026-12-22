use std::rc::Rc;

use ardia_state::tabs::Tab;
use ardia_state::{Action, TabId};
use gpui::{
    AnyElement, FontWeight, Hsla, IntoElement, ParentElement, SharedString, Styled, div, prelude::*,
};

use crate::look::Palette;
use crate::msg::Msg;
use crate::primitives::fade_label::fade_label;
use crate::primitives::favicon::{Favicon, render_favicon};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::tokens::icon_size;
use crate::scale::px;
use crate::sidebar::drag;
use crate::sidebar::tab_row::{
    PANE_CLOSE_INSET, PANE_GAP, PANE_ICON, PANE_INSET, PANE_LABEL_GAP, PANE_LEADING,
    PANE_SPEAKER_PAD, pane_leads, pane_title_size, split_pane_shape, split_pane_width,
};
use crate::window::chrome::{Chrome, tab_title};

pub fn pane_close_msg(tab: &TabId, pull_out: bool, empty: bool) -> Msg {
    if pull_out {
        return Msg::Store(Action::RemoveFromSplit { tab: tab.clone() });
    }
    if empty {
        ardia_telemetry::counts::count("split_empty_pane_close_clicks");
        return Msg::Store(Action::RemoveEmptySplitPane { tab: tab.clone() });
    }
    Msg::PressTabClose(tab.clone())
}

#[derive(Clone)]
pub struct GhostPane {
    pub title: SharedString,
    pub favicon: Favicon,
    pub fill: Hsla,
    pub speaker: Option<GhostSpeaker>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GhostSpeaker {
    pub muted: bool,
    pub glyph: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GhostLead {
    pub speaker: Option<GhostSpeaker>,
    pub icon: f32,
}

pub fn ghost_speaker(c: &Chrome, tab: &Tab) -> Option<GhostSpeaker> {
    let mute = ardia_state::mute::mute_state(c.state, tab);
    (tab.live.audible || mute.is_some()).then(|| GhostSpeaker {
        muted: mute.is_some(),
        glyph: c.points(icon_size::M),
    })
}

pub fn ghost_pane_lead(c: &Chrome, tab: &Tab) -> drag::GhostArt {
    drag::GhostArt::Lead(GhostLead {
        speaker: ghost_speaker(c, tab),
        icon: c.look.icon_points(PANE_ICON),
    })
}

pub fn ghost_speaker_glyph(speaker: GhostSpeaker, icon_side: f32, ink: Hsla) -> gpui::Div {
    div()
        .flex_none()
        .w(px(icon_side + PANE_SPEAKER_PAD))
        .h(px(icon_side))
        .flex()
        .items_center()
        .justify_center()
        .child(icon(
            if speaker.muted {
                Icon::SpeakerSlash
            } else {
                Icon::Speaker
            },
            speaker.glyph,
            ink,
        ))
}

pub fn ghost_leading(favicon: Option<gpui::Div>, speaker: Option<gpui::Div>) -> Option<gpui::Div> {
    (favicon.is_some() || speaker.is_some()).then(|| {
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(PANE_LABEL_GAP))
            .children(favicon)
            .children(speaker)
    })
}

#[derive(Clone)]
pub struct GhostPanes {
    pub panes: Rc<Vec<GhostPane>>,
    pub icon: f32,
    pub title_size: f32,
}

pub fn ghost_panes(c: &Chrome, ids: &[TabId]) -> drag::GhostArt {
    let tones = drag::split_pane_tones(c, true);
    let panes = ids
        .iter()
        .filter_map(|id| c.state.tab(id.as_str()))
        .map(|tab| GhostPane {
            title: tab_title(tab),
            favicon: c.favicon(tab),
            speaker: ghost_speaker(c, tab),
            fill: if c.is_active(&tab.id) {
                tones.selected
            } else {
                tones.rest
            },
        })
        .collect();
    drag::GhostArt::Panes(GhostPanes {
        panes: Rc::new(panes),
        icon: c.look.icon_points(PANE_ICON),
        title_size: c.points(pane_title_size()),
    })
}

pub fn ghost_pane_chips(panes: &GhostPanes, width: f32, ink: Hsla, p: &Palette) -> AnyElement {
    let shape = split_pane_shape();
    let pane_width = split_pane_width(width, panes.panes.len());
    div()
        .debug_selector(|| "drag-ghost-panes".into())
        .size_full()
        .px(px(PANE_INSET))
        .flex()
        .items_center()
        .gap(px(PANE_GAP))
        .children(panes.panes.iter().enumerate().map(|(index, pane)| {
            let leads = pane_leads(pane_width, panes.icon, pane.speaker.is_some(), shape);
            let favicon = leads.favicon.then(|| {
                div()
                    .flex_none()
                    .debug_selector(move || format!("drag-ghost-favicon:{index}"))
                    .child(render_favicon(&pane.favicon, panes.icon, p))
            });
            let speaker = pane.speaker.filter(|_| leads.speaker).map(|speaker| {
                ghost_speaker_glyph(speaker, panes.icon, ink)
                    .debug_selector(move || format!("drag-ghost-speaker:{index}"))
            });
            div()
                .flex_1()
                .min_w_0()
                .h(px(shape.height))
                .rounded(px(shape.corner))
                .bg(pane.fill)
                .pl(px(PANE_LEADING))
                .pr(px(PANE_CLOSE_INSET))
                .flex()
                .items_center()
                .children(ghost_leading(favicon, speaker).map(|lead| lead.mr(px(PANE_LABEL_GAP))))
                .child(
                    div().flex_1().min_w_0().flex().items_center().child(
                        fade_label(pane.title.clone(), ink, panes.title_size)
                            .weight(FontWeight::NORMAL),
                    ),
                )
        }))
        .into_any_element()
}
