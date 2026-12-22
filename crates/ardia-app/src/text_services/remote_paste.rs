use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_ui::primitives::text_input::{PasteboardLater, PasteboardRead};
use futures::FutureExt;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::NSString;

const TEXT_TYPES: [&str; 2] = ["public.utf8-plain-text", "public.url"];
const MOST_STUCK_READS: usize = 4;
const BRIEF_WAIT: Duration = Duration::from_millis(50);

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

fn read_revision(name: &str, expected: isize) -> Option<String> {
    let board = board_named(&NSString::from_str(name));
    if revision(board)? != expected {
        return None;
    }
    let text = board_text(board).or_else(|| {
        gpui_macos::read_pasteboard_with_name(name)
            .as_ref()
            .and_then(ardia_ui::primitives::text_input::pasteboard_text)
    })?;
    (revision(board)? == expected).then_some(text)
}

fn read_off_main(
    reads: &Arc<()>,
    wait: Duration,
    read: impl FnOnce() -> Option<String> + Send + 'static,
) -> PasteboardRead {
    if Arc::strong_count(reads) > MOST_STUCK_READS {
        log::warn!("a paste was dropped: earlier clipboard reads are still stuck");
        return std::future::ready(None).boxed();
    }
    let reading = Arc::clone(reads);
    let (send, mut answer) = futures::channel::oneshot::channel();
    let asker = std::thread::current();
    let token = crate::counted::token();
    let started = crate::counted::thread_under("ardia-pasteboard-read", token, move || {
        ardia_platform::scheduling::ThreadRole::Interactive.apply();
        let text = autoreleasepool(|_| read());
        drop(reading);
        let _ = send.send(text);
        asker.unpark();
    });
    if let Err(problem) = started {
        log::warn!("a paste was dropped: no thread could start: {problem}");
        return std::future::ready(None).boxed();
    }
    let until = Instant::now() + wait;
    loop {
        if let Ok(Some(text)) = answer.try_recv() {
            return std::future::ready(text).boxed();
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return async move { answer.await.ok().flatten() }.boxed();
        }
        std::thread::park_timeout(left);
    }
}

fn read_board(board: *mut AnyObject, reads: &Arc<()>, wait: Duration) -> PasteboardRead {
    let asked = revision(board).and_then(|expected| {
        let name: Option<Retained<NSString>> = unsafe { msg_send![board, name] };
        Some((expected, name?.to_string()))
    });
    match asked {
        Some((expected, name)) => {
            read_off_main(reads, wait, move || read_revision(&name, expected))
        }
        None => std::future::ready(None).boxed(),
    }
}

pub fn install(cx: &mut gpui::App) {
    let reads = Arc::new(());
    cx.set_global(PasteboardLater(Arc::new(move || {
        read_board(general_pasteboard(), &reads, BRIEF_WAIT)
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

    const PATIENT: Duration = Duration::from_secs(60);

    fn read_now(board: *mut AnyObject) -> Option<String> {
        read_board(board, &Arc::new(()), PATIENT)
            .now_or_never()
            .expect("a normal pasteboard answers before the paste returns")
    }

    #[test]
    fn every_normal_pasteboard_answers_before_the_paste_returns() {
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
        assert_eq!(read_now(empty), None);
        release(empty);
        assert_eq!(read_now(std::ptr::null_mut()), None);
    }

    #[test]
    fn a_read_is_dropped_when_something_newer_was_copied() {
        let board = board_with(&[(TEXT_TYPES[0], "first")]);
        let name: Retained<NSString> = unsafe { msg_send![board, name] };
        let asked = revision(board).unwrap();
        assert!(read_revision(&name.to_string(), asked).is_some());
        let _: isize = unsafe { msg_send![board, clearContents] };
        assert_eq!(read_revision(&name.to_string(), asked), None);
        release(board);
    }

    #[test]
    fn a_stuck_read_answers_late_and_too_many_of_them_refuse_the_next() {
        let reads = Arc::new(());
        let mut stuck = Vec::new();
        for _ in 0..MOST_STUCK_READS {
            let (let_go, held) = std::sync::mpsc::channel::<()>();
            let mut late = read_off_main(&reads, Duration::ZERO, move || {
                held.recv().ok()?;
                Some("late".to_owned())
            });
            assert!((&mut late).now_or_never().is_none());
            stuck.push((let_go, late));
        }
        let refused = read_off_main(&reads, PATIENT, || Some("fifth".to_owned()));
        assert_eq!(refused.now_or_never(), Some(None));
        for (let_go, late) in stuck {
            let_go.send(()).unwrap();
            assert_eq!(futures::executor::block_on(late).as_deref(), Some("late"));
        }
        let free = read_off_main(&reads, PATIENT, || Some("next".to_owned()));
        assert_eq!(free.now_or_never(), Some(Some("next".to_owned())));
    }
}
