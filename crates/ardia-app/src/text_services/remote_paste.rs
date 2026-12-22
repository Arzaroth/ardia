use std::sync::Arc;

use ardia_ui::primitives::text_input::{PasteRead, PasteboardLater};
use futures::FutureExt;
use futures::future::BoxFuture;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::NSString;

const TEXT_TYPES: [&str; 2] = ["public.utf8-plain-text", "public.url"];
const MOST_STUCK_READS: usize = 4;

fn general_pasteboard() -> *mut AnyObject {
    unsafe { msg_send![class!(NSPasteboard), generalPasteboard] }
}

fn board_text(board: *mut AnyObject) -> Option<String> {
    TEXT_TYPES.iter().find_map(|kind| {
        let kind = NSString::from_str(kind);
        let text: Option<Retained<NSString>> = unsafe { msg_send![board, stringForType: &*kind] };
        text.map(|text| text.to_string())
    })
}

fn board_named(name: &NSString) -> *mut AnyObject {
    unsafe { msg_send![class!(NSPasteboard), pasteboardWithName: name] }
}

fn revision(board: *mut AnyObject) -> Option<isize> {
    (!board.is_null()).then(|| unsafe { msg_send![board, changeCount] })
}

fn read_revision(name: &str, expected: isize) -> PasteRead {
    let board = board_named(&NSString::from_str(name));
    let changed = || revision(board) != Some(expected);
    if changed() {
        return Err("something else was copied first");
    }
    let text = board_text(board).or_else(|| {
        gpui_macos::read_pasteboard_with_name(name)
            .as_ref()
            .and_then(ardia_ui::primitives::text_input::pasteboard_text)
    });
    if changed() {
        return Err("something else was copied first");
    }
    Ok(text.unwrap_or_default())
}

fn read_later(board: *mut AnyObject, reads: &Arc<()>) -> BoxFuture<'static, PasteRead> {
    let name: Option<Retained<NSString>> = if board.is_null() {
        None
    } else {
        unsafe { msg_send![board, name] }
    };
    let (Some(expected), Some(name)) = (revision(board), name.map(|name| name.to_string())) else {
        return std::future::ready(Ok(String::new())).boxed();
    };
    let reading = Arc::clone(reads);
    if Arc::strong_count(reads) > MOST_STUCK_READS + 1 {
        return std::future::ready(Err("earlier reads are still stuck")).boxed();
    }
    let (send, receive) = futures::channel::oneshot::channel();
    let carried = crate::counted::carried();
    let started = std::thread::Builder::new()
        .name("ardia-pasteboard-read".into())
        .spawn(move || {
            let _counting = carried.enter();
            ardia_platform::scheduling::ThreadRole::Interactive.apply();
            let read = autoreleasepool(|_| read_revision(&name, expected));
            drop(reading);
            let _ = send.send(read);
        });
    if started.is_err() {
        return std::future::ready(Err("no thread could start")).boxed();
    }
    async move { receive.await.unwrap_or(Err("the read ended early")) }.boxed()
}

pub fn install(cx: &mut gpui::App) {
    let reads = Arc::new(());
    cx.set_global(PasteboardLater(Arc::new(move || {
        read_later(general_pasteboard(), &reads)
    })));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board_with(entries: &[(&str, &str)]) -> *mut AnyObject {
        unsafe {
            let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithUniqueName];
            let _: isize = msg_send![board, clearContents];
            for (kind, value) in entries {
                let _: bool = msg_send![
                    board,
                    setString: &*NSString::from_str(value),
                    forType: &*NSString::from_str(kind)
                ];
            }
            board
        }
    }

    fn release(board: *mut AnyObject) {
        let _: () = unsafe { msg_send![board, releaseGlobally] };
    }

    fn read_now(board: *mut AnyObject) -> PasteRead {
        futures::executor::block_on(read_later(board, &Arc::new(())))
    }

    #[test]
    fn every_pasteboard_reads_on_its_own_thread() {
        for (kind, data, plain) in [
            (TEXT_TYPES[0], "typed here", "typed here"),
            (TEXT_TYPES[1], "https://ardia.dev/", "https://ardia.dev/"),
            (
                "public.html",
                "<p>From <b>another</b> device</p>",
                "From another device",
            ),
            (
                "public.rtf",
                r"{\rtf1 From another device}",
                "From another device",
            ),
        ] {
            let board = board_with(&[(kind, data)]);
            assert_eq!(read_now(board).unwrap().trim(), plain);
            release(board);
        }
        let empty = board_with(&[]);
        assert_eq!(read_now(empty), Ok(String::new()));
        release(empty);
        assert_eq!(read_now(std::ptr::null_mut()), Ok(String::new()));
    }

    #[test]
    fn a_read_is_refused_after_a_newer_copy_or_behind_too_many_stuck_ones() {
        let board = board_with(&[(TEXT_TYPES[0], "first")]);
        let name: Retained<NSString> = unsafe { msg_send![board, name] };
        let asked = revision(board).unwrap();
        let _: isize = unsafe { msg_send![board, clearContents] };
        assert!(read_revision(&name.to_string(), asked).is_err());
        let reads = Arc::new(());
        let stuck = vec![Arc::clone(&reads); MOST_STUCK_READS];
        let refused = read_later(board, &reads).now_or_never();
        assert!(matches!(refused, Some(Err(_))));
        drop(stuck);
        assert!(futures::executor::block_on(read_later(board, &reads)).is_ok());
        release(board);
    }
}
