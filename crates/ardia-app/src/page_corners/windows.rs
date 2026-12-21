use ardia_state::WindowId;
use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUND,
    DWMWCP_ROUNDSMALL, DwmSetWindowAttribute,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetClassNameW, GetWindow,
};

use crate::AppCoordinator;

const NO_BORDER: u32 = 0xFFFF_FFFE;
const PAGE_CLASS: &str = "Chrome_WidgetWin_";
const SYSTEM_ROUND: f64 = 8.0;
const SYSTEM_ROUND_SMALL: f64 = 4.0;
const NEAR: f64 = 0.75;

pub(crate) fn system_corner(radius_points: f64) -> Option<i32> {
    if radius_points <= 0.0 {
        Some(DWMWCP_DONOTROUND)
    } else if (radius_points - SYSTEM_ROUND).abs() <= NEAR {
        Some(DWMWCP_ROUND)
    } else if (radius_points - SYSTEM_ROUND_SMALL).abs() <= NEAR {
        Some(DWMWCP_ROUNDSMALL)
    } else {
        None
    }
}

struct Pages {
    owner: HWND,
    found: Vec<HWND>,
}

unsafe extern "system" fn collect(window: HWND, pages: LPARAM) -> i32 {
    let pages = unsafe { &mut *(pages as *mut Pages) };
    if unsafe { GetWindow(window, GW_OWNER) } != pages.owner {
        return 1;
    }
    let mut class = [0u16; 64];
    let length = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) };
    let name = String::from_utf16_lossy(&class[..length.max(0) as usize]);
    if name.starts_with(PAGE_CLASS) {
        pages.found.push(window);
    }
    1
}

fn page_windows(owner: HWND) -> Vec<HWND> {
    let mut pages = Pages {
        owner,
        found: Vec::new(),
    };
    unsafe { EnumWindows(Some(collect), &mut pages as *mut Pages as LPARAM) };
    pages.found
}

fn round(window: HWND, corner: i32) -> bool {
    let set = |attribute: u32, value: u32| unsafe {
        DwmSetWindowAttribute(
            window,
            attribute,
            (&raw const value).cast(),
            std::mem::size_of::<u32>() as u32,
        ) >= 0
    };
    set(DWMWA_BORDER_COLOR as u32, NO_BORDER);
    set(DWMWA_WINDOW_CORNER_PREFERENCE as u32, corner as u32)
}

pub(crate) fn engine_clip_radius(
    app: &AppCoordinator,
    window: &WindowId,
    radius: f64,
    overlaid: bool,
) -> f64 {
    let Some(owner) = crate::host_window::native_handle(app, window) else {
        return radius;
    };
    let owner: HWND = owner.as_ptr();
    let scale = crate::host_window::backend::window_scale(owner).unwrap_or(1.0);
    let Some(corner) = system_corner(radius / scale.max(0.01)) else {
        return radius;
    };
    let pages = page_windows(owner);
    let rounded = !pages.is_empty() && pages.iter().all(|page| round(*page, corner));
    if rounded && !overlaid { 0.0 } else { radius }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_rounds_the_two_radii_it_draws_and_leaves_the_rest_to_the_engine() {
        assert_eq!(system_corner(0.0), Some(DWMWCP_DONOTROUND));
        assert_eq!(system_corner(8.0), Some(DWMWCP_ROUND));
        assert_eq!(system_corner(7.5), Some(DWMWCP_ROUND));
        assert_eq!(system_corner(4.0), Some(DWMWCP_ROUNDSMALL));
        assert_eq!(system_corner(6.0), None);
        assert_eq!(system_corner(12.0), None);
    }
}
