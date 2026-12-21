use super::{FrameSource, MacWindowState, present_mode::Presentation};
use gpui::RendererHealth;

pub(super) fn presentation_name(presentation: Presentation) -> &'static str {
    match presentation {
        Presentation::IdleDetached => "idle_detached",
        Presentation::AnimatedDisplayLink => "animated_display_link",
    }
}

fn saturated(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

pub(super) fn of(state: &MacWindowState) -> RendererHealth {
    RendererHealth {
        presentation: presentation_name(state.present_mode.presentation()),
        gesture_mode: matches!(&state.frame_source, FrameSource::Metal(frames) if frames.is_in_gesture_mode()),
        pending_material_motion: state.pending_material_motion,
        presents_with_transaction: state.renderer.presents_with_transaction(),
        uses_chrome_surfaces: state.renderer.uses_chrome_surfaces(),
        chrome_surfaces_bound: state.renderer.chrome_surfaces_bound(),
        observing_commit: state
            .deferred_present_delivery
            .as_ref()
            .is_some_and(|delivery| delivery.is_observing_commit()),
        unpresented_frames: state.unpresented_frames,
        unavailable_drawables: state.unavailable_drawables,
        deferred_presents_pending: saturated(state.deferred_presents.len()),
        deferred_presents_presented: state.deferred_presents.presented(),
        deferred_presents_superseded: state.deferred_presents.superseded(),
        link_frames_deferred: state.link_frames_deferred_for_groups,
        composited_frames: state.renderer.composited_frames(),
        composited_live: saturated(state.composited_groups.keys().len()),
        composited_placed: saturated(state.composited_groups.placed_keys().len()),
    }
}

pub(super) fn json(health: &RendererHealth) -> serde_json::Value {
    serde_json::json!({
        "presentation": health.presentation,
        "gesture_mode": health.gesture_mode,
        "pending_material_motion": health.pending_material_motion,
        "presents_with_transaction": health.presents_with_transaction,
        "uses_chrome_surfaces": health.uses_chrome_surfaces,
        "chrome_surfaces_bound": health.chrome_surfaces_bound,
        "observing_commit": health.observing_commit,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_presentation_has_a_stable_name() {
        assert_eq!(
            presentation_name(Presentation::IdleDetached),
            "idle_detached"
        );
        assert_eq!(
            presentation_name(Presentation::AnimatedDisplayLink),
            "animated_display_link"
        );
    }

    #[test]
    fn counts_past_u32_saturate() {
        assert_eq!(saturated(7), 7);
        assert_eq!(saturated(usize::MAX), u32::MAX);
    }
}
