use ardia_state::WindowId;

use crate::AppCoordinator;

pub(crate) fn engine_clip_radius(
    _app: &AppCoordinator,
    _window: &WindowId,
    radius: f64,
    _overlaid: bool,
) -> f64 {
    radius
}
