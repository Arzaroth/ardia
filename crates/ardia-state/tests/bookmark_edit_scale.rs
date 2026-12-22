use ardia_state::actions::Action;
use ardia_state::bookmarks::{BookmarkNode, BookmarkTree};
use ardia_state::ids::{BookmarkId, IdGen, ProfileId};
use ardia_state::model::Millis;
use ardia_state::persistence::session::{LoadOptions, SessionData};
use ardia_state::state::BrowserState;
use ardia_state::store::{BrowserStore, ReplaceBookmarksOutcome};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;

const T0: Millis = 1_795_624_452_665;
const COUNTS: [usize; 3] = [10, 5_000, 50_000];
const EDITED_FOLDER: usize = 5;
const OTHER_FOLDERS: usize = 50;
const EXTRA_BYTES: u64 = 16 * 1024;
const EXTRA_ALLOCATIONS: u64 = 64;

thread_local! {
    static ALLOCATED: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
}

struct CountingAllocator;

fn note(bytes: usize) {
    let _ = ALLOCATED.try_with(|total| {
        let (count, sum) = total.get();
        total.set((count + 1, sum + bytes as u64));
    });
}

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note(layout.size());
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note(new_size);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

#[cfg(feature = "test-hooks")]
fn looking<R>(run: impl FnOnce() -> R) -> (R, Option<u64>) {
    let (out, looked) = ardia_state::work::counted(run);
    (out, Some(looked.bookmarks))
}

#[cfg(not(feature = "test-hooks"))]
fn looking<R>(run: impl FnOnce() -> R) -> (R, Option<u64>) {
    (run(), None)
}

struct Work {
    event: String,
    looked: Option<u64>,
    allocations: u64,
    bytes: u64,
}

fn working<R>(event: String, run: impl FnOnce() -> R) -> (R, Work) {
    let before = ALLOCATED.with(Cell::get);
    let (out, looked) = looking(run);
    let after = ALLOCATED.with(Cell::get);
    let work = Work {
        event,
        looked,
        allocations: after.0 - before.0,
        bytes: after.1 - before.1,
    };
    (out, work)
}

fn address(at: usize) -> String {
    format!("https://site{}.example/{at}", at % 60)
}

struct Library {
    store: BrowserStore,
    profile: ProfileId,
    here: BookmarkId,
    there: BookmarkId,
    kept: Vec<BookmarkId>,
}

impl Library {
    fn with(count: usize) -> Self {
        let store = BrowserStore::in_memory_with_clock(
            BrowserState::from_session(SessionData::fresh(LoadOptions::default()), T0),
            IdGen::with_launch("edits"),
            || T0,
        );
        let state = store.snapshot();
        let profile = ProfileId::new(&state.settings.default_profile_id);
        let engine = state.engine_profile(&profile);
        let ids = IdGen::with_launch("saved");
        let mut tree = BookmarkTree::new(&engine, T0);
        let root = tree.other();
        let folder = |tree: &mut BookmarkTree, title: &str| {
            tree.add_folder(&ids, &root, None, title, T0)
                .expect("a folder")
        };
        let here = folder(&mut tree, "Here");
        let there = folder(&mut tree, "There");
        let mut into = here.clone();
        let mut kept = Vec::new();
        for at in 0..count {
            if at >= EDITED_FOLDER && (at - EDITED_FOLDER).is_multiple_of(OTHER_FOLDERS) {
                into = folder(&mut tree, &format!("Folder {at}"));
            }
            let made = tree
                .add_url(
                    &ids,
                    &into,
                    None,
                    &format!("Page {at} with a readable title"),
                    &address(at),
                    T0,
                )
                .expect("a bookmark");
            if at < EDITED_FOLDER {
                kept.push(made);
            }
        }
        let tree = BookmarkTree::from_nodes(&engine, tree.nodes().cloned().collect(), T0);
        assert_eq!(tree.rows().count(), count);
        assert_eq!(
            store.replace_bookmarks_if_current(
                &engine,
                state.bookmarks.get(&engine),
                Arc::new(tree)
            ),
            ReplaceBookmarksOutcome::Applied
        );
        Library {
            store,
            profile,
            here,
            there,
            kept,
        }
    }

    fn find(&self, url: &str) -> Option<BookmarkId> {
        let state = self.store.snapshot();
        let tree = state.bookmarks_of(&self.profile).expect("the bookmarks");
        tree.find_url(url).map(|node| node.id().clone())
    }

    fn edit_then_find(
        &self,
        event: &str,
        action: Action,
        url: &str,
        work: &mut Vec<Work>,
    ) -> Option<BookmarkId> {
        let (done, edit) = working(event.to_owned(), || self.store.dispatch(action));
        done.expect("the edit applies");
        let (found, lookup) = working(format!("find after {event}"), || self.find(url));
        work.extend([edit, lookup]);
        found
    }

    fn work(&self) -> Vec<Work> {
        let profile = || self.profile.clone();
        let kept = |at: usize| self.kept[at].clone();
        self.store
            .dispatch(Action::RenameBookmark {
                profile: profile(),
                id: kept(0),
                title: "Warmed up".into(),
            })
            .expect("the first edit applies");
        let mut work = Vec::new();

        let added = "https://added.example/";
        let add = Action::AddBookmarkAt {
            profile: profile(),
            parent: Some(self.here.clone()),
            index: Some(1),
            title: "Added".into(),
            url: added.into(),
        };
        let found = self.edit_then_find("add", add, added, &mut work);
        assert!(found.is_some_and(|id| !self.kept.contains(&id)));

        let rename = Action::RenameBookmark {
            profile: profile(),
            id: kept(1),
            title: "Renamed".into(),
        };
        let found = self.edit_then_find("rename", rename, &address(1), &mut work);
        assert_eq!(found, Some(kept(1)));

        let moved = "https://moved.example/";
        let readdress = Action::UpdateBookmark {
            profile: profile(),
            id: kept(2),
            title: None,
            url: Some(moved.into()),
        };
        let found = self.edit_then_find("address change", readdress, moved, &mut work);
        assert_eq!(found, Some(kept(2)));
        assert_eq!(self.find(&address(2)), None);

        let refile = Action::MoveBookmark {
            profile: profile(),
            id: kept(3),
            parent: self.there.clone(),
            index: None,
        };
        let found = self.edit_then_find("move", refile, &address(3), &mut work);
        assert_eq!(found, Some(kept(3)));

        let remove = Action::RemoveBookmark {
            profile: profile(),
            id: kept(4),
        };
        let found = self.edit_then_find("remove", remove, &address(4), &mut work);
        assert_eq!(found, None);

        let state = self.store.snapshot();
        let tree = state.bookmarks_of(&self.profile).expect("the bookmarks");
        assert_eq!(
            tree.get(kept(1).as_str()).map(BookmarkNode::title),
            Some("Renamed")
        );
        assert_eq!(tree.children(self.there.as_str()), &[kept(3)]);
        assert_eq!(tree.children(self.here.as_str()).len(), EDITED_FOLDER - 1);
        work
    }
}

#[test]
fn a_bookmark_edit_copies_and_visits_the_same_at_10_5000_and_50000_bookmarks() {
    let measured = COUNTS.map(|count| (count, Library::with(count).work()));
    for (count, work) in &measured {
        for Work {
            event,
            looked,
            allocations,
            bytes,
        } in work
        {
            let looked = looked.map_or("uncounted".to_owned(), |looked| looked.to_string());
            println!(
                "WORK\t{event}\tbookmarks={count}\tlooked={looked}\tallocations={allocations}\tbytes={bytes}"
            );
        }
    }
    let [(_, few), more @ ..] = &measured;
    let mut grown = Vec::new();
    for (count, work) in more {
        for (few, many) in few.iter().zip(work) {
            if many.looked > few.looked
                || many.allocations > few.allocations + EXTRA_ALLOCATIONS
                || many.bytes > few.bytes + EXTRA_BYTES
            {
                grown.push(format!(
                    "{} at {count} bookmarks looks at {:?} and copies {} bytes in {} allocations, against {:?}, {} and {} at 10",
                    many.event, many.looked, many.bytes, many.allocations, few.looked, few.bytes, few.allocations
                ));
            }
        }
    }
    assert!(
        grown.is_empty(),
        "the work of one bookmark edit grows with the bookmarks saved:\n{}",
        grown.join("\n")
    );
}
