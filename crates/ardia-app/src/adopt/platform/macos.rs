use crate::adopt::{Choice, Dialog};
use std::path::PathBuf;

pub(crate) fn cache_root(named: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    Some(
        named("HOME")?
            .join("Library/Caches")
            .join(crate::cli::mac_data_folder(
                crate::cli::main_bundle_id().as_deref(),
            )),
    )
}

pub(crate) fn executable_of(pid: u32) -> Option<PathBuf> {
    let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let written = unsafe {
        libc::proc_pidpath(
            pid as libc::c_int,
            buffer.as_mut_ptr().cast(),
            buffer.len() as u32,
        )
    };
    if written <= 0 {
        return None;
    }
    buffer.truncate(written as usize);
    String::from_utf8(buffer).ok().map(PathBuf::from)
}

pub(crate) fn ask(dialog: &Dialog) -> Choice {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;
    unsafe {
        let _: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
        let alert: Option<Retained<AnyObject>> = msg_send![class!(NSAlert), new];
        let Some(alert) = alert else {
            return Choice::Quit;
        };
        let title = NSString::from_str(&dialog.title);
        let detail = NSString::from_str(&dialog.detail);
        let _: () = msg_send![&*alert, setMessageText: &*title];
        let _: () = msg_send![&*alert, setInformativeText: &*detail];
        for (label, choice) in &dialog.buttons {
            let label = NSString::from_str(label);
            let button: Option<Retained<AnyObject>> =
                msg_send![&*alert, addButtonWithTitle: &*label];
            if *choice == Choice::ContinueWithoutBackup
                && let Some(button) = button
            {
                let _: () = msg_send![&*button, setHasDestructiveAction: true];
            }
        }
        let response: isize = msg_send![&*alert, runModal];
        choice_for(response, dialog)
    }
}

fn choice_for(response: isize, dialog: &Dialog) -> Choice {
    usize::try_from(response - 1000)
        .ok()
        .and_then(|index| dialog.buttons.get(index))
        .map_or(Choice::Quit, |(_, choice)| *choice)
}

pub(crate) fn copy_text(text: &str) {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;
    unsafe {
        let board: Option<Retained<AnyObject>> = msg_send![class!(NSPasteboard), generalPasteboard];
        let Some(board) = board else { return };
        let text = NSString::from_str(text);
        let kind = NSString::from_str("public.utf8-plain-text");
        let _: isize = msg_send![&*board, clearContents];
        let _: bool = msg_send![&*board, setString: &*text, forType: &*kind];
    }
}

pub(crate) fn alert(title: &str, detail: &str) {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;
    unsafe {
        let _: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
        let alert: Option<Retained<AnyObject>> = msg_send![class!(NSAlert), new];
        let Some(alert) = alert else { return };
        let title = NSString::from_str(title);
        let detail = NSString::from_str(detail);
        let ok = NSString::from_str("OK");
        let _: () = msg_send![&*alert, setMessageText: &*title];
        let _: () = msg_send![&*alert, setInformativeText: &*detail];
        let _: Option<Retained<AnyObject>> = msg_send![&*alert, addButtonWithTitle: &*ok];
        let _: isize = msg_send![&*alert, runModal];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_closed_without_a_button_means_quit() {
        const CLOSED_BY_STOP_MODAL: isize = -1000;
        const CLOSED_BY_ABORT_MODAL: isize = -1001;
        const FIRST_BUTTON: isize = 1000;
        let dialog = Dialog {
            title: String::new(),
            detail: String::new(),
            buttons: vec![
                ("Continue", Choice::ContinueWithoutBackup),
                ("Copy", Choice::CopyDetails),
                ("Quit", Choice::Quit),
            ],
        };
        for closed in [
            CLOSED_BY_STOP_MODAL,
            CLOSED_BY_ABORT_MODAL,
            0,
            FIRST_BUTTON + 3,
        ] {
            assert_eq!(choice_for(closed, &dialog), Choice::Quit);
        }
        assert_eq!(
            choice_for(FIRST_BUTTON, &dialog),
            Choice::ContinueWithoutBackup
        );
        assert_eq!(choice_for(FIRST_BUTTON + 1, &dialog), Choice::CopyDetails);
    }
}
