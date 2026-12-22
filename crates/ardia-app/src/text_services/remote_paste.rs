use futures::future::BoxFuture;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::NSString;

mod own_board;

use own_board::OwnBoard;

pub const REMOTE_CLIPBOARD: &str = "com.apple.is-remote-clipboard";
const TEXT_TYPES: [&str; 2] = ["public.utf8-plain-text", "public.url"];

pub fn general_pasteboard() -> *mut AnyObject {
    unsafe { msg_send![class!(NSPasteboard), generalPasteboard] }
}

pub fn is_remote(board: *mut AnyObject) -> bool {
    if board.is_null() {
        return false;
    }
    let types: Option<Retained<AnyObject>> = unsafe { msg_send![board, types] };
    types.is_some_and(|types| {
        let marker = NSString::from_str(REMOTE_CLIPBOARD);
        unsafe { msg_send![&*types, containsObject: &*marker] }
    })
}

pub fn board_text(board: *mut AnyObject) -> Option<String> {
    if board.is_null() {
        return None;
    }
    TEXT_TYPES.iter().find_map(|kind| {
        let kind = NSString::from_str(kind);
        let text: Option<Retained<NSString>> = unsafe { msg_send![board, stringForType: &*kind] };
        text.map(|text| text.to_string())
    })
}

fn revision(board: *mut AnyObject) -> Option<isize> {
    (!board.is_null()).then(|| unsafe { msg_send![board, changeCount] })
}

fn read_revision(own: &OwnBoard, expected: isize) -> Option<String> {
    let board = Retained::as_ptr(own.board()).cast_mut();
    if revision(board)? != expected {
        return None;
    }
    let text = board_text(board).or_else(|| {
        gpui_macos::read_pasteboard(own.board().clone())
            .as_ref()
            .and_then(ardia_ui::primitives::text_input::pasteboard_text)
    })?;
    (revision(board)? == expected).then_some(text)
}

pub fn read_later(board: *mut AnyObject) -> Option<BoxFuture<'static, Option<String>>> {
    read_later_through(board, OwnBoard::named)
}

fn read_later_through(
    board: *mut AnyObject,
    own_board: fn(&NSString) -> Option<OwnBoard>,
) -> Option<BoxFuture<'static, Option<String>>> {
    let expected = revision(board)?;
    if !is_remote(board) {
        return None;
    }
    let name: Option<Retained<NSString>> = unsafe { msg_send![board, name] };
    let own = own_board(&*name?)?;
    if revision(Retained::as_ptr(own.board()).cast_mut())? != expected {
        return None;
    }
    let (send, receive) = futures::channel::oneshot::channel();
    let carried = crate::counted::carried();
    std::thread::Builder::new()
        .name("ardia-pasteboard-read".into())
        .spawn(move || {
            let _counting = carried.enter();
            let text = autoreleasepool(|_| read_revision(&own, expected));
            let _ = send.send(text);
        })
        .ok()?;
    Some(Box::pin(async move { receive.await.ok().flatten() }))
}

pub fn install(cx: &mut gpui::App) {
    cx.set_global(ardia_ui::primitives::text_input::PasteboardLater(
        std::sync::Arc::new(|| read_later(general_pasteboard())),
    ));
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

    fn own_board_of(board: *mut AnyObject) -> OwnBoard {
        let name: Retained<NSString> = unsafe { msg_send![board, name] };
        let own = OwnBoard::named(&name).expect("this macOS gives a reader an object of its own");
        let own_name: Retained<NSString> = unsafe { msg_send![&**own.board(), name] };
        assert_eq!(own_name, name);
        own
    }

    #[test]
    fn a_local_pasteboard_pastes_at_once_and_a_continuity_one_reads_off_the_main_thread() {
        let local = board_with(&[("public.utf8-plain-text", "typed here")]);
        assert!(!is_remote(local));
        assert!(read_later(local).is_none());
        assert_eq!(board_text(local).as_deref(), Some("typed here"));
        release(local);

        let remote = board_with(&[
            ("public.utf8-plain-text", "from the phone"),
            (REMOTE_CLIPBOARD, ""),
        ]);
        assert!(is_remote(remote));
        let reading = read_later(remote).expect("a remote pasteboard reads later");
        assert_eq!(
            futures::executor::block_on(reading).as_deref(),
            Some("from the phone")
        );
        let own = own_board_of(remote);
        let requested = revision(remote).unwrap();
        unsafe {
            let _: isize = msg_send![remote, clearContents];
            let _: bool = msg_send![
                remote,
                setString: &*NSString::from_str("replacement"),
                forType: &*NSString::from_str(TEXT_TYPES[0])
            ];
        }
        assert_eq!(board_text(remote).as_deref(), Some("replacement"));
        assert_eq!(read_revision(&own, requested), None);
        release(remote);

        let url_only = board_with(&[("public.url", "https://ardia.dev/"), (REMOTE_CLIPBOARD, "")]);
        let reading = read_later(url_only).expect("a remote URL reads later");
        assert_eq!(
            futures::executor::block_on(reading).as_deref(),
            Some("https://ardia.dev/")
        );
        release(url_only);

        for (kind, data) in [
            ("public.html", "<p>From <b>another</b> device</p>"),
            ("public.rtf", r"{\rtf1 From another device}"),
        ] {
            let board = board_with(&[(kind, data), (REMOTE_CLIPBOARD, "")]);
            let reading = read_later(board).expect("remote rich text reads later");
            let text = futures::executor::block_on(reading).expect("plain text");
            assert_eq!(text.trim(), "From another device");
            release(board);
        }

        assert!(!is_remote(std::ptr::null_mut()));
        assert!(read_later(std::ptr::null_mut()).is_none());
    }

    #[test]
    fn without_an_up_to_date_object_a_remote_paste_is_read_on_the_main_thread() {
        let remote = board_with(&[
            ("public.utf8-plain-text", "from the phone"),
            (REMOTE_CLIPBOARD, ""),
        ]);
        assert!(read_later_through(remote, |_| None).is_none());
        let behind = |_: &NSString| OwnBoard::named(&NSString::from_str("dev.ardia.test.behind"));
        assert!(read_later_through(remote, behind).is_none());
        assert_eq!(board_text(remote).as_deref(), Some("from the phone"));
        let reading = read_later(remote).expect("with an object of its own it reads later");
        assert!(futures::executor::block_on(reading).is_some());
        release(remote);
    }

    #[test]
    fn a_reader_never_shares_an_object_with_the_main_thread_or_another_reader() {
        let shared = board_with(&[("public.utf8-plain-text", "copied")]);
        let (first, second) = (own_board_of(shared), own_board_of(shared));
        let address = |own: &OwnBoard| Retained::as_ptr(own.board());
        assert_ne!(address(&first), shared.cast_const());
        assert_ne!(address(&second), shared.cast_const());
        assert_ne!(address(&first), address(&second));
        release(shared);
    }

    #[test]
    fn four_readers_survive_the_main_threads_copies() {
        let board = board_with(&[]);
        let owned: Vec<_> = (0..4).map(|_| own_board_of(board)).collect();
        let done = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            let done = &done;
            for own in owned {
                scope.spawn(move || {
                    let own = own;
                    while !done.load(std::sync::atomic::Ordering::Acquire) {
                        autoreleasepool(|_| {
                            let at = revision(Retained::as_ptr(own.board()).cast_mut()).unwrap();
                            if let Some(text) = read_revision(&own, at) {
                                assert!(text.trim().starts_with("copy "), "{text}");
                            }
                        });
                    }
                });
            }
            for copy in 0..2_000 {
                let (kind, text) = if copy % 2 == 0 {
                    ("public.utf8-plain-text", format!("copy {copy}"))
                } else {
                    ("public.html", format!("<p>copy <b>{copy}</b></p>"))
                };
                autoreleasepool(|_| unsafe {
                    let _: isize = msg_send![board, clearContents];
                    let _: bool = msg_send![
                        board,
                        setString: &*NSString::from_str(&text),
                        forType: &*NSString::from_str(kind)
                    ];
                    let _ = (is_remote(board), board_text(board));
                });
            }
            done.store(true, std::sync::atomic::Ordering::Release);
        });
        release(board);
    }
}
