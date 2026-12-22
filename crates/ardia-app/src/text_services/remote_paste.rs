use futures::channel::oneshot;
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

fn text_as(board: *mut AnyObject, kind: &str) -> Option<String> {
    let kind = NSString::from_str(kind);
    let text: Option<Retained<NSString>> = unsafe { msg_send![board, stringForType: &*kind] };
    text.map(|text| text.to_string())
}

pub fn board_text(board: *mut AnyObject) -> Option<String> {
    if board.is_null() {
        return None;
    }
    TEXT_TYPES.iter().find_map(|kind| text_as(board, kind))
}

fn rich_text(board: *mut AnyObject) -> Option<String> {
    gpui_macos::read_pasteboard(unsafe { Retained::retain(board) }?)
        .as_ref()
        .and_then(ardia_ui::primitives::text_input::pasteboard_text)
}

fn revision(board: *mut AnyObject) -> Option<isize> {
    (!board.is_null()).then(|| unsafe { msg_send![board, changeCount] })
}

#[derive(Debug, PartialEq)]
enum Answer {
    Text(Option<String>),
    CopiedSince,
}

fn read_remote_copy(own: &OwnBoard, expected: isize) -> Answer {
    let board = Retained::as_ptr(own.board()).cast_mut();
    let same_copy = || revision(board) == Some(expected);
    let reads = TEXT_TYPES.map(Some).into_iter().chain([None]);
    for kind in reads {
        if !same_copy() {
            return Answer::CopiedSince;
        }
        let text = match kind {
            Some(kind) => text_as(board, kind),
            None => rich_text(board),
        };
        if text.is_some() && same_copy() {
            return Answer::Text(text);
        }
    }
    if same_copy() {
        Answer::Text(None)
    } else {
        Answer::CopiedSince
    }
}

type MakeOwnBoard = fn(&NSString) -> Option<OwnBoard>;

fn read_on_a_worker(
    board: *mut AnyObject,
    own_board: MakeOwnBoard,
) -> Option<oneshot::Receiver<Answer>> {
    let expected = revision(board)?;
    if !is_remote(board) {
        return None;
    }
    let name: Option<Retained<NSString>> = unsafe { msg_send![board, name] };
    let own = own_board(&*name?)?;
    if revision(Retained::as_ptr(own.board()).cast_mut())? != expected {
        return None;
    }
    let (send, receive) = oneshot::channel();
    let carried = crate::counted::carried();
    std::thread::Builder::new()
        .name("ardia-pasteboard-read".into())
        .spawn(move || {
            let _counting = carried.enter();
            let answer = autoreleasepool(|_| read_remote_copy(&own, expected));
            drop(own);
            let _ = send.send(answer);
        })
        .ok()?;
    Some(receive)
}

pub fn read_later(
    board: impl Fn() -> *mut AnyObject + Send + 'static,
    own_board: MakeOwnBoard,
) -> Option<BoxFuture<'static, Option<String>>> {
    let reading = read_on_a_worker(board(), own_board)?;
    Some(Box::pin(newest_answer(reading, board, own_board)))
}

async fn newest_answer(
    mut reading: oneshot::Receiver<Answer>,
    board: impl Fn() -> *mut AnyObject,
    own_board: MakeOwnBoard,
) -> Option<String> {
    loop {
        if let Answer::Text(text) = reading.await.ok()? {
            return text;
        }
        match read_on_a_worker(board(), own_board) {
            Some(next) => reading = next,
            None => return board_text(board()).or_else(|| rich_text(board())),
        }
    }
}

pub fn install(cx: &mut gpui::App) {
    cx.set_global(ardia_ui::primitives::text_input::PasteboardLater(
        std::sync::Arc::new(|| read_later(general_pasteboard, OwnBoard::named)),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board_with(entries: &[(&str, &str)]) -> *mut AnyObject {
        unsafe {
            let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithUniqueName];
            copy(board, entries);
            board
        }
    }

    fn release(board: *mut AnyObject) {
        let _: () = unsafe { msg_send![board, releaseGlobally] };
    }

    fn read_later(board: *mut AnyObject) -> Option<BoxFuture<'static, Option<String>>> {
        read_later_with(board, OwnBoard::named)
    }

    fn read_later_with(
        board: *mut AnyObject,
        own_board: MakeOwnBoard,
    ) -> Option<BoxFuture<'static, Option<String>>> {
        let at = board.expose_provenance();
        super::read_later(move || std::ptr::with_exposed_provenance_mut(at), own_board)
    }

    fn copy(board: *mut AnyObject, entries: &[(&str, &str)]) {
        unsafe {
            let _: isize = msg_send![board, clearContents];
            for (kind, value) in entries {
                let _: bool = msg_send![
                    board,
                    setString: &*NSString::from_str(value),
                    forType: &*NSString::from_str(kind)
                ];
            }
        }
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
        copy(remote, &[(TEXT_TYPES[0], "replacement")]);
        assert_eq!(board_text(remote).as_deref(), Some("replacement"));
        assert_eq!(read_remote_copy(&own, requested), Answer::CopiedSince);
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
        assert!(read_later_with(remote, |_| None).is_none());
        let behind = |_: &NSString| OwnBoard::named(&NSString::from_str("dev.ardia.test.behind"));
        assert!(read_later_with(remote, behind).is_none());
        assert_eq!(board_text(remote).as_deref(), Some("from the phone"));
        let reading = read_later(remote).expect("with an object of its own it reads later");
        assert!(futures::executor::block_on(reading).is_some());
        release(remote);
    }

    #[test]
    fn a_paste_answers_from_the_newest_copy_when_something_was_copied_during_the_read() {
        let board = board_with(&[]);
        for (newer, on_a_worker) in [
            (&[("public.utf8-plain-text", "newer")][..], false),
            (&[("public.html", "<p>newer</p>")], false),
            (
                &[("public.utf8-plain-text", "newer"), (REMOTE_CLIPBOARD, "")],
                true,
            ),
        ] {
            let phone = [("public.utf8-plain-text", "asked"), (REMOTE_CLIPBOARD, "")];
            copy(board, &phone);
            let (own, asked) = (own_board_of(board), revision(board).unwrap());
            copy(board, newer);
            assert_eq!(read_remote_copy(&own, asked), Answer::CopiedSince);
            let reading = read_later(board).map(futures::executor::block_on);
            assert_eq!(reading.is_some(), on_a_worker);

            let (send, reading) = oneshot::channel();
            send.send(Answer::CopiedSince).unwrap();
            let text =
                futures::executor::block_on(newest_answer(reading, || board, OwnBoard::named));
            assert_eq!(text.as_deref().map(str::trim), Some("newer"));
        }
        release(board);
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
                    let read = || {
                        autoreleasepool(|_| {
                            let at = revision(Retained::as_ptr(own.board()).cast_mut()).unwrap();
                            let Answer::Text(Some(text)) = read_remote_copy(&own, at) else {
                                return false;
                            };
                            assert!(text.trim().starts_with("copy "), "{text}");
                            true
                        })
                    };
                    while !done.load(std::sync::atomic::Ordering::Acquire) {
                        read();
                    }
                    assert!(read(), "the last copy is read");
                });
            }
            for number in 0..2_000 {
                let (kind, text) = if number % 2 == 0 {
                    ("public.utf8-plain-text", format!("copy {number}"))
                } else {
                    ("public.html", format!("<p>copy <b>{number}</b></p>"))
                };
                autoreleasepool(|_| {
                    copy(board, &[(kind, &text)]);
                    board_text(board);
                });
            }
            done.store(true, std::sync::atomic::Ordering::Release);
        });
        release(board);
    }
}
