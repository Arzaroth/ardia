use std::cell::Cell;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Looked {
    pub bookmarks: u64,
}

thread_local! {
    static LOOKED: Cell<Looked> = const { Cell::new(Looked { bookmarks: 0 }) };
}

pub(crate) fn bookmark<T>(node: T) -> T {
    let _ = LOOKED.try_with(|looked| {
        let mut now = looked.get();
        now.bookmarks += 1;
        looked.set(now);
    });
    node
}

pub fn counted<R>(run: impl FnOnce() -> R) -> (R, Looked) {
    let before = LOOKED.with(Cell::get);
    let out = run();
    let after = LOOKED.with(Cell::get);
    let looked = Looked {
        bookmarks: after.bookmarks - before.bookmarks,
    };
    (out, looked)
}
