use super::BookmarkNode;
use super::trie::Trie;
use crate::ids::BookmarkId;
use foldhash::fast::RandomState;
use hashbrown::HashTable;
use hashbrown::hash_table::Entry;
use std::fmt;
use std::hash::BuildHasher;
use std::sync::Arc;

#[derive(Clone, Default)]
pub(super) struct NodeMap<S = RandomState> {
    nodes: Trie<Arc<BookmarkNode>>,
    ids: Places,
    urls: Places,
    hasher: S,
    next_place: u64,
    len: usize,
}

#[derive(Clone, Default)]
struct Places {
    loaded: Arc<HashTable<(u64, u64)>>,
    later: Trie<Trie<()>>,
}

impl Places {
    fn first(&self, hash: u64, mut wanted: impl FnMut(u64) -> bool) -> Option<u64> {
        let loaded = self.loaded.find(hash, |(at, _)| *at == hash);
        let loaded = loaded
            .map(|(_, place)| *place)
            .filter(|place| wanted(*place));
        let mut later = self.later.get(hash).into_iter().flat_map(Trie::iter);
        let later = later.find_map(|(place, _)| wanted(place).then_some(place));
        loaded.into_iter().chain(later).min()
    }

    fn load(&mut self, hash: u64, place: u64) {
        let table = Arc::make_mut(&mut self.loaded);
        match table.entry(hash, |(at, _)| *at == hash, |(at, _)| *at) {
            Entry::Vacant(free) => {
                free.insert((hash, place));
            }
            Entry::Occupied(_) => self.insert(hash, place),
        }
    }

    fn insert(&mut self, hash: u64, place: u64) {
        if let Some(places) = self.later.get_mut(hash) {
            places.insert(place, ());
            return;
        }
        let mut places = Trie::default();
        places.insert(place, ());
        self.later.insert(hash, places);
    }

    fn remove(&mut self, hash: u64, place: u64) {
        let Some(places) = self.later.get_mut(hash) else {
            return;
        };
        places.remove(place);
        if places.is_empty() {
            self.later.remove(hash);
        }
    }
}

impl<S: BuildHasher> NodeMap<S> {
    fn at(&self, place: u64) -> Option<&BookmarkNode> {
        self.nodes
            .get(place)
            .map(|node| crate::work::bookmark(&**node))
    }

    fn place(&self, id: &str) -> Option<u64> {
        let named = |place| self.at(place).is_some_and(|node| node.id() == id);
        self.ids.first(self.hasher.hash_one(id), named)
    }

    fn url_hash(&self, node: &BookmarkNode) -> Option<u64> {
        match node {
            BookmarkNode::Url { url, .. } => Some(self.hasher.hash_one(url.as_str())),
            BookmarkNode::Folder { .. } => None,
        }
    }

    fn reindex_url(&mut self, place: u64, was: Option<u64>, now: Option<u64>) {
        if was == now {
            return;
        }
        if let Some(hash) = was {
            self.urls.remove(hash, place);
        }
        if let Some(hash) = now {
            self.urls.insert(hash, place);
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn get(&self, id: &(impl AsRef<str> + ?Sized)) -> Option<&BookmarkNode> {
        let place = self.place(id.as_ref())?;
        self.nodes.get(place).map(|node| &**node)
    }

    pub fn contains_key(&self, id: &(impl AsRef<str> + ?Sized)) -> bool {
        self.place(id.as_ref()).is_some()
    }

    pub fn values(&self) -> impl Iterator<Item = &BookmarkNode> {
        self.nodes
            .iter()
            .map(|(_, node)| crate::work::bookmark(&**node))
    }

    pub fn find_url(&self, url: &str) -> Option<&BookmarkNode> {
        let leads_there =
            |node: &BookmarkNode| matches!(node, BookmarkNode::Url { url: at, .. } if at == url);
        let leads_there = |place| self.at(place).is_some_and(leads_there);
        let place = self.urls.first(self.hasher.hash_one(url), leads_there)?;
        self.nodes.get(place).map(|node| &**node)
    }

    pub fn insert(&mut self, node: BookmarkNode) {
        let id = self.hasher.hash_one(node.id().as_str());
        let url = self.url_hash(&node);
        let place = self.place(node.id().as_str()).unwrap_or(self.next_place);
        if place == self.next_place {
            self.next_place += 1;
            self.len += 1;
            self.ids.insert(id, place);
        }
        let replaced = self.nodes.insert(place, Arc::new(node));
        let was = replaced.and_then(|node| self.url_hash(&node));
        self.reindex_url(place, was, url);
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let Some(place) = self.place(id) else {
            return false;
        };
        let Some(node) = self.nodes.remove(place) else {
            return false;
        };
        self.len -= 1;
        self.ids.remove(self.hasher.hash_one(id), place);
        self.reindex_url(place, self.url_hash(&node), None);
        true
    }

    fn node_mut(&mut self, id: &str) -> Option<&mut BookmarkNode> {
        let place = self.place(id)?;
        self.nodes.get_mut(place).map(Arc::make_mut)
    }

    pub fn children_mut(&mut self, folder: &BookmarkId) -> Option<&mut Vec<BookmarkId>> {
        match self.node_mut(folder.as_str())? {
            BookmarkNode::Folder { children, .. } => Some(children),
            BookmarkNode::Url { .. } => None,
        }
    }

    pub fn set_parent(&mut self, id: &str, parent: Option<BookmarkId>) {
        match (self.node_mut(id), parent) {
            (Some(BookmarkNode::Folder { parent_id, .. }), parent) => *parent_id = parent,
            (Some(BookmarkNode::Url { parent_id, .. }), Some(parent)) => *parent_id = parent,
            (Some(BookmarkNode::Url { .. }), None) | (None, _) => {}
        }
    }

    pub fn set_title(&mut self, id: &str, new_title: &str) {
        if let Some(BookmarkNode::Url { title, .. } | BookmarkNode::Folder { title, .. }) =
            self.node_mut(id)
        {
            new_title.clone_into(title);
        }
    }

    pub fn set_url(&mut self, id: &str, new_url: &str) {
        let Some(place) = self.place(id) else {
            return;
        };
        let Some(node) = self.nodes.get_mut(place).map(Arc::make_mut) else {
            return;
        };
        if let BookmarkNode::Url { url, .. } = node {
            let was = self.hasher.hash_one(url.as_str());
            new_url.clone_into(url);
            let now = self.hasher.hash_one(new_url);
            self.reindex_url(place, Some(was), Some(now));
        }
    }
}

impl<S: BuildHasher + Default> FromIterator<BookmarkNode> for NodeMap<S> {
    fn from_iter<I: IntoIterator<Item = BookmarkNode>>(nodes: I) -> Self {
        let mut map = Self::default();
        let mut kept: Vec<Arc<BookmarkNode>> = Vec::new();
        for node in nodes {
            let hash = map.hasher.hash_one(node.id().as_str());
            let named = |place| kept[place as usize].id() == node.id();
            match map.ids.first(hash, named) {
                Some(place) => kept[place as usize] = Arc::new(node),
                None => {
                    map.ids.load(hash, kept.len() as u64);
                    kept.push(Arc::new(node));
                }
            }
        }
        for (place, node) in (0..).zip(&kept) {
            if let Some(hash) = map.url_hash(node) {
                map.urls.load(hash, place);
            }
        }
        map.len = kept.len();
        map.next_place = kept.len() as u64;
        map.nodes = kept.into_iter().collect();
        map
    }
}

impl<S: BuildHasher> PartialEq for NodeMap<S> {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len && self.values().all(|node| other.get(node.id()) == Some(node))
    }
}

impl<S: BuildHasher> fmt::Debug for NodeMap<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map()
            .entries(self.values().map(|node| (node.id(), node)))
            .finish()
    }
}

#[cfg(test)]
mod tests;
