use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{GA_ROOT, GW_OWNER, GetAncestor, GetForegroundWindow, GetWindow},
};

pub(crate) fn owns_active_window(owner: HWND) -> bool {
    owns(owner, unsafe { GetForegroundWindow() })
}

fn owns(owner: HWND, window: HWND) -> bool {
    let mut root = unsafe { GetAncestor(window, GA_ROOT) };
    while !root.is_invalid() && root != owner {
        root = unsafe { GetWindow(root, GW_OWNER) }.unwrap_or_default();
    }
    root == owner && !owner.is_invalid() && window != owner
}

#[cfg(test)]
mod tests {
    use super::owns;
    use windows::{
        Win32::{
            Foundation::HWND,
            UI::WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WINDOW_STYLE, WS_CHILD, WS_POPUP,
            },
        },
        core::w,
    };

    fn window(style: WINDOW_STYLE, above: Option<HWND>) -> HWND {
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                None,
                style,
                0,
                0,
                10,
                10,
                above,
                None,
                None,
                None,
            )
        }
        .expect("a hidden test window")
    }

    #[test]
    fn a_window_is_in_use_through_the_windows_it_owns_and_no_others() {
        let owner = window(WS_POPUP, None);
        let page = window(WS_POPUP, Some(owner));
        let inside_page = window(WS_CHILD, Some(page));
        let menu = window(WS_POPUP, Some(page));
        let stranger = window(WS_POPUP, None);
        for (name, active, expected) in [
            ("its page", page, true),
            ("a control in its page", inside_page, true),
            ("a menu of its page", menu, true),
            ("itself", owner, false),
            ("another window", stranger, false),
            ("nothing", HWND::default(), false),
        ] {
            assert_eq!(owns(owner, active), expected, "{name}");
        }
        assert!(!owns(page, owner), "a page is not in use through its owner");
        for made in [owner, stranger] {
            unsafe { DestroyWindow(made) }.expect("the test window closes");
        }
    }
}
