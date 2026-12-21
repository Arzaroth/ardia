use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use ardia_ui::primitives::text_input::{PasteProblem, PasteRead, PasteboardLater};
use futures::FutureExt;
use futures::future::BoxFuture;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::NSString;

const TEXT_TYPES: [&str; 2] = ["public.utf8-plain-text", "public.url"];
const MOST_READERS: usize = 4;

fn general_pasteboard() -> *mut AnyObject {
    unsafe { msg_send![class!(NSPasteboard), generalPasteboard] }
}

fn offers_text(board: *mut AnyObject) -> bool {
    let types: Option<Retained<AnyObject>> = unsafe { msg_send![board, types] };
    types.is_some_and(|types| {
        TEXT_TYPES.iter().any(|kind| {
            let kind = NSString::from_str(kind);
            unsafe { msg_send![&*types, containsObject: &*kind] }
        })
    })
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
        return PasteRead::Failed(PasteProblem::ClipboardChanged);
    }
    let promised = offers_text(board);
    let text = board_text(board).or_else(|| {
        gpui_macos::read_pasteboard_with_name(name)
            .as_ref()
            .and_then(ardia_ui::primitives::text_input::pasteboard_text)
    });
    match text {
        _ if changed() => PasteRead::Failed(PasteProblem::ClipboardChanged),
        Some(text) if !text.is_empty() => PasteRead::Text(text),
        None if promised => PasteRead::Failed(PasteProblem::NoAnswer),
        _ => PasteRead::Nothing,
    }
}

struct Readers {
    busy: Arc<AtomicUsize>,
    most: usize,
}

struct Reader(Arc<AtomicUsize>);

impl Drop for Reader {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

impl Readers {
    fn new(most: usize) -> Self {
        Self {
            busy: Arc::default(),
            most,
        }
    }

    fn enter(&self) -> Option<Reader> {
        self.busy
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |busy| {
                (busy < self.most).then_some(busy + 1)
            })
            .ok()
            .map(|_| Reader(Arc::clone(&self.busy)))
    }

    fn read(
        self: Arc<Self>,
        start: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<()> + Send + 'static,
        read: impl FnOnce() -> PasteRead + Send + 'static,
    ) -> BoxFuture<'static, PasteRead> {
        async move {
            let Some(reader) = self.enter() else {
                return PasteRead::Failed(PasteProblem::TooManyWaiting);
            };
            let (send, receive) = futures::channel::oneshot::channel();
            let started = start(Box::new(move || {
                let read = autoreleasepool(|_| read());
                drop(reader);
                let _ = send.send(read);
            }));
            if started.is_err() {
                return PasteRead::Failed(PasteProblem::NoReader);
            }
            receive
                .await
                .unwrap_or(PasteRead::Failed(PasteProblem::NoAnswer))
        }
        .boxed()
    }
}

fn on_its_own_thread(read: Box<dyn FnOnce() + Send>) -> std::io::Result<()> {
    let carried = crate::counted::carried();
    std::thread::Builder::new()
        .name("ardia-pasteboard-read".into())
        .spawn(move || {
            let _counting = carried.enter();
            ardia_platform::scheduling::ThreadRole::Interactive.apply();
            read();
        })
        .map(drop)
}

fn read_later(readers: &Arc<Readers>, board: *mut AnyObject) -> BoxFuture<'static, PasteRead> {
    let name: Option<Retained<NSString>> = if board.is_null() {
        None
    } else {
        unsafe { msg_send![board, name] }
    };
    let (Some(expected), Some(name)) = (revision(board), name.map(|name| name.to_string())) else {
        return std::future::ready(PasteRead::Nothing).boxed();
    };
    Arc::clone(readers).read(on_its_own_thread, move || read_revision(&name, expected))
}

pub fn install(cx: &mut gpui::App) {
    let readers = Arc::new(Readers::new(MOST_READERS));
    cx.set_global(PasteboardLater(Arc::new(move || {
        read_later(&readers, general_pasteboard())
    })));
}

#[cfg(test)]
mod tests {
    use super::*;

    const REMOTE_CLIPBOARD: &str = "com.apple.is-remote-clipboard";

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
        let readers = Arc::new(Readers::new(MOST_READERS));
        futures::executor::block_on(read_later(&readers, board))
    }

    fn text(text: &str) -> PasteRead {
        PasteRead::Text(text.to_owned())
    }

    #[test]
    fn a_source_app_that_never_answers_holds_a_reader_and_not_the_caller() {
        let readers = Arc::new(Readers::new(1));
        let (answer, asked) = std::sync::mpsc::channel::<PasteRead>();
        let mut slow = Arc::clone(&readers).read(on_its_own_thread, move || asked.recv().unwrap());
        assert!((&mut slow).now_or_never().is_none());
        let refused = Arc::clone(&readers).read(on_its_own_thread, || PasteRead::Nothing);
        assert_eq!(
            refused.now_or_never(),
            Some(PasteRead::Failed(PasteProblem::TooManyWaiting))
        );
        answer.send(text("at last")).unwrap();
        assert_eq!(futures::executor::block_on(slow), text("at last"));
        let next = Arc::clone(&readers).read(on_its_own_thread, || text("next"));
        assert_eq!(futures::executor::block_on(next), text("next"));
    }

    #[test]
    fn a_paste_nobody_waits_for_keeps_its_reader_until_it_ends() {
        let readers = Arc::new(Readers::new(1));
        let (answer, asked) = std::sync::mpsc::channel::<PasteRead>();
        let mut slow = Arc::clone(&readers).read(on_its_own_thread, move || asked.recv().unwrap());
        assert!((&mut slow).now_or_never().is_none());
        drop(slow);
        assert!(readers.enter().is_none(), "the thread is still reading");
        drop(answer);
    }

    #[test]
    fn a_reader_that_cannot_start_is_a_failure_and_frees_its_place() {
        let readers = Arc::new(Readers::new(1));
        let reading = Arc::clone(&readers).read(
            |_| Err(std::io::Error::other("no threads left")),
            || panic!("it never started"),
        );
        assert_eq!(
            reading.now_or_never(),
            Some(PasteRead::Failed(PasteProblem::NoReader))
        );
        assert!(readers.enter().is_some());
    }

    #[test]
    fn a_board_without_text_pastes_nothing_and_says_nothing() {
        let empty = board_with(&[]);
        assert_eq!(read_now(empty), PasteRead::Nothing);
        release(empty);
        assert_eq!(read_now(std::ptr::null_mut()), PasteRead::Nothing);
        let local = board_with(&[(TEXT_TYPES[0], "typed here")]);
        assert_eq!(read_now(local), text("typed here"));
        release(local);
    }

    #[test]
    fn a_continuity_pasteboard_reads_off_the_main_thread() {
        let remote = board_with(&[
            ("public.utf8-plain-text", "from the phone"),
            (REMOTE_CLIPBOARD, ""),
        ]);
        assert_eq!(read_now(remote), text("from the phone"));
        let name: Retained<NSString> = unsafe { msg_send![remote, name] };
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
        assert_eq!(
            read_revision(&name.to_string(), requested),
            PasteRead::Failed(PasteProblem::ClipboardChanged)
        );
        release(remote);

        let url_only = board_with(&[("public.url", "https://ardia.dev/"), (REMOTE_CLIPBOARD, "")]);
        assert_eq!(read_now(url_only), text("https://ardia.dev/"));
        release(url_only);

        for (kind, data) in [
            ("public.html", "<p>From <b>another</b> device</p>"),
            ("public.rtf", r"{\rtf1 From another device}"),
        ] {
            let board = board_with(&[(kind, data), (REMOTE_CLIPBOARD, "")]);
            let PasteRead::Text(plain) = read_now(board) else {
                panic!("rich text pastes as plain text");
            };
            assert_eq!(plain.trim(), "From another device");
            release(board);
        }
    }
}
