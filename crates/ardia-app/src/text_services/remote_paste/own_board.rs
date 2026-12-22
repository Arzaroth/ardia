use std::ffi::c_void;
use std::ptr::NonNull;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{available, class, msg_send, sel};
use objc2_core_foundation::{CFRetained, CFType};
use objc2_foundation::NSString;

pub(super) struct OwnBoard(Retained<AnyObject>);

unsafe impl Send for OwnBoard {}

impl OwnBoard {
    pub(super) fn named(name: &NSString) -> Option<Self> {
        type Create = unsafe extern "C-unwind" fn(*const c_void, *const NSString) -> *mut AnyObject;
        if !available!(macos = 15.0) {
            return None;
        }
        let wrap = sel!(testingPasteboardWithCFPasteboard:);
        let class = class!(NSPasteboard);
        let create = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"CFPasteboardCreate".as_ptr()) };
        let wraps: bool = unsafe { msg_send![class, respondsToSelector: wrap] };
        if create.is_null() || !wraps {
            return None;
        }
        let create = unsafe { std::mem::transmute::<*mut c_void, Create>(create) };
        let raw = NonNull::new(unsafe { create(std::ptr::null(), name) })?;
        let cf_board = unsafe { CFRetained::from_raw(raw.cast::<CFType>()) };
        let object: *const AnyObject = std::ptr::from_ref::<CFType>(&cf_board).cast();
        let board: Option<Retained<AnyObject>> =
            unsafe { msg_send![class, performSelector: wrap, withObject: object] };
        board.map(Self)
    }

    pub(super) fn board(&self) -> &Retained<AnyObject> {
        &self.0
    }
}
