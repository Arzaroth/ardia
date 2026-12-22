use super::super::BookmarkTree;
use super::*;
use crate::ids::IdGen;
use indexmap::IndexMap;
use proptest::prelude::*;
use std::hash::{BuildHasherDefault, DefaultHasher, Hasher};

type Reference = IndexMap<BookmarkId, BookmarkNode>;
type Even = BuildHasherDefault<DefaultHasher>;

const KEYS: usize = 40;
const URLS: usize = 12;
const CROWDED: [u64; 7] = [0, 1, 0x10, 0x11, 1 << 60, (1 << 60) | 1, u64::MAX];

#[derive(Clone, Default)]
struct Crowded;

struct CrowdedHasher(u64);

impl BuildHasher for Crowded {
    type Hasher = CrowdedHasher;

    fn build_hasher(&self) -> CrowdedHasher {
        CrowdedHasher(0)
    }
}

impl Hasher for CrowdedHasher {
    fn finish(&self) -> u64 {
        CROWDED[(self.0 % CROWDED.len() as u64) as usize]
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = self.0.wrapping_mul(31).wrapping_add(u64::from(*byte));
        }
    }
}

fn id(key: usize) -> BookmarkId {
    BookmarkId::new(format!("b{key}"))
}

fn address(url: usize) -> String {
    format!("https://example.com/{url}")
}

fn link(key: usize, url: usize) -> BookmarkNode {
    BookmarkNode::Url {
        id: id(key),
        parent_id: id(0),
        title: format!("Page {key}"),
        url: address(url),
        favicon: None,
        added_at: 0,
        sync_key: None,
    }
}

fn folder(key: usize) -> BookmarkNode {
    BookmarkNode::Folder {
        id: id(key),
        parent_id: None,
        title: format!("Folder {key}"),
        children: Vec::new(),
        added_at: 0,
        sync_key: None,
    }
}

#[derive(Clone, Debug)]
enum Op {
    Link(usize, usize),
    Folder(usize),
    Remove(usize),
    Title(usize),
    Url(usize, usize),
    Parent(usize, Option<usize>),
    Child(usize, usize),
    Snapshot,
    Reload,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        8 => (0..KEYS, 0..URLS).prop_map(|(key, url)| Op::Link(key, url)),
        2 => (0..KEYS).prop_map(Op::Folder),
        6 => (0..KEYS).prop_map(Op::Remove),
        2 => (0..KEYS).prop_map(Op::Title),
        5 => (0..KEYS, 0..URLS).prop_map(|(key, url)| Op::Url(key, url)),
        2 => (0..KEYS, prop::option::of(0..KEYS)).prop_map(|(key, parent)| Op::Parent(key, parent)),
        2 => (0..KEYS, 0..KEYS).prop_map(|(key, child)| Op::Child(key, child)),
        2 => Just(Op::Snapshot),
        1 => Just(Op::Reload),
    ]
}

fn apply<S: BuildHasher + Default>(
    op: &Op,
    version: usize,
    map: &mut NodeMap<S>,
    reference: &mut Reference,
) {
    match *op {
        Op::Link(key, url) => {
            map.insert(link(key, url));
            reference.insert(id(key), link(key, url));
        }
        Op::Folder(key) => {
            map.insert(folder(key));
            reference.insert(id(key), folder(key));
        }
        Op::Remove(key) => {
            let removed = reference.shift_remove(&id(key)).is_some();
            assert_eq!(map.remove(id(key).as_str()), removed);
        }
        Op::Title(key) => {
            let renamed = format!("Title {version}");
            map.set_title(id(key).as_str(), &renamed);
            if let Some(BookmarkNode::Url { title, .. } | BookmarkNode::Folder { title, .. }) =
                reference.get_mut(&id(key))
            {
                *title = renamed;
            }
        }
        Op::Url(key, to) => {
            map.set_url(id(key).as_str(), &address(to));
            if let Some(BookmarkNode::Url { url, .. }) = reference.get_mut(&id(key)) {
                *url = address(to);
            }
        }
        Op::Parent(key, parent) => {
            map.set_parent(id(key).as_str(), parent.map(id));
            match reference.get_mut(&id(key)) {
                Some(BookmarkNode::Folder { parent_id, .. }) => *parent_id = parent.map(id),
                Some(BookmarkNode::Url { parent_id, .. }) => {
                    if let Some(parent) = parent {
                        *parent_id = id(parent);
                    }
                }
                None => {}
            }
        }
        Op::Child(key, child) => {
            let listed = map.children_mut(&id(key)).map(|children| {
                children.push(id(child));
                children.len()
            });
            let expected = match reference.get_mut(&id(key)) {
                Some(BookmarkNode::Folder { children, .. }) => {
                    children.push(id(child));
                    Some(children.len())
                }
                _ => None,
            };
            assert_eq!(listed, expected);
        }
        Op::Snapshot => {}
        Op::Reload => *map = reference.values().cloned().collect(),
    }
}

#[test]
fn loading_builds_the_same_map_as_adding_one_by_one() {
    for count in [0, 1, 2, 15, 16, 17, 255, 256, 257, 4_097] {
        let nodes: Vec<BookmarkNode> = (0..count)
            .map(|at| link(at % (count - count / 5).max(1), at % 9))
            .collect();
        let mut one_by_one = NodeMap::<Even>::default();
        let mut reference = Reference::new();
        for node in &nodes {
            one_by_one.insert(node.clone());
            reference.insert(node.id().clone(), node.clone());
        }
        let mut loaded: NodeMap<Even> = nodes.into_iter().collect();
        assert_same(&loaded, &reference);
        assert!(loaded == one_by_one);
        loaded.insert(folder(9_999));
        reference.insert(id(9_999), folder(9_999));
        assert_same(&loaded, &reference);
    }
}

fn assert_same<S: BuildHasher>(map: &NodeMap<S>, reference: &Reference) {
    assert_eq!(map.len(), reference.len());
    assert!(map.values().eq(reference.values()));
    for key in 0..KEYS {
        assert_eq!(map.get(&id(key)), reference.get(&id(key)));
        assert_eq!(map.contains_key(&id(key)), reference.contains_key(&id(key)));
    }
    for url in 0..URLS {
        let wanted = address(url);
        let first = reference
            .values()
            .find(|node| matches!(node, BookmarkNode::Url { url, .. } if *url == wanted));
        assert_eq!(map.find_url(&wanted), first);
    }
    assert_eq!(map.find_url("https://missing.example/"), None);
}

fn follow<S: BuildHasher + Clone + Default>(ops: &[Op]) {
    let mut map = NodeMap::<S>::default();
    let mut reference = Reference::new();
    let mut snapshots = Vec::new();
    for (version, op) in ops.iter().enumerate() {
        let was = (map.clone(), reference.clone());
        apply(op, version, &mut map, &mut reference);
        assert_same(&map, &reference);
        assert_same(&was.0, &was.1);
        assert_eq!(map == was.0, reference == was.1);
        for (snapshot, was) in &snapshots {
            assert_same(snapshot, was);
        }
        if matches!(op, Op::Snapshot) {
            snapshots.push(was);
        }
    }
    assert_eq!(format!("{map:?}"), format!("{reference:?}"));
    let backwards: NodeMap<S> = reference.values().rev().cloned().collect();
    assert!(map == backwards);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn node_map_matches_index_map_and_keeps_earlier_snapshots(
        ops in prop::collection::vec(op(), 1..100),
    ) {
        follow::<Even>(&ops);
        follow::<Crowded>(&ops);
    }
}

#[test]
fn thousands_of_nodes_keep_their_order_as_some_leave_and_come_back() {
    let mut map: NodeMap<Even> = (0..5_000).map(|key| link(key, key % 700)).collect();
    let mut reference: Reference = (0..5_000)
        .map(|key| (id(key), link(key, key % 700)))
        .collect();
    let was = map.clone();
    for key in (0..5_000).step_by(3) {
        assert!(map.remove(id(key).as_str()));
        reference.shift_remove(&id(key));
    }
    for key in (0..5_000).step_by(6) {
        map.insert(link(key, 1));
        reference.insert(id(key), link(key, 1));
    }
    assert_same(&map, &reference);
    assert_eq!(was.len(), 5_000);
    for (key, node) in was.values().enumerate() {
        assert_eq!(*node, link(key, key % 700));
    }
    for key in 0..5_000 {
        assert_eq!(
            map.remove(id(key).as_str()),
            reference.contains_key(&id(key))
        );
    }
    assert_same(&map, &Reference::new());
}

#[test]
fn trees_share_nodes_until_one_of_them_changes() {
    let ids = IdGen::with_launch("share");
    let mut tree = BookmarkTree::new("", 0);
    let bar = tree.bar();
    let page = tree
        .add_url(&ids, &bar, None, "Page", "https://page.example/", 0)
        .unwrap();
    let edits: [fn(&mut BookmarkTree, &BookmarkId); 5] = [
        |tree, page| tree.rename(page.as_str(), "Renamed").unwrap(),
        |tree, page| {
            tree.set_url(page.as_str(), "https://other.example/")
                .unwrap();
        },
        |tree, page| {
            let other = tree.other();
            tree.move_node(page.as_str(), &other, None).unwrap();
        },
        |tree, _| {
            let ids = IdGen::with_launch("more");
            let bar = tree.bar();
            tree.add_folder(&ids, &bar, None, "Folder", 0).unwrap();
        },
        |tree, page| assert_eq!(tree.remove(page.as_str()), Ok(1)),
    ];
    for edit in edits {
        let before = tree.node_snapshot();
        let mut edited = tree.clone();
        assert!(before.shares_nodes(&tree) && edited.shares_nodes(&tree));
        edit(&mut edited, &page);
        assert!(!edited.shares_nodes(&tree));
        assert!(edited != tree);
        assert!(before.shares_nodes(&tree) && before == tree);
    }
}
