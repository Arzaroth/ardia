use std::mem;
use std::sync::Arc;

const DIGIT_BITS: u32 = 4;
const FANOUT: usize = 1 << DIGIT_BITS;
const MAX_LEVELS: u32 = u64::BITS / DIGIT_BITS;

#[derive(Clone)]
pub(super) struct Trie<T> {
    root: Option<Slot<T>>,
    levels: u32,
}

#[derive(Clone)]
enum Slot<T> {
    Leaf(u64, T),
    Branch(Arc<Branch<T>>),
}

#[derive(Clone)]
struct Branch<T> {
    used: u16,
    slots: Vec<Slot<T>>,
}

fn digit(key: u64, level: u32) -> u32 {
    ((key >> (DIGIT_BITS * (level - 1))) & 0xF) as u32
}

impl<T> Branch<T> {
    fn position(&self, digit: u32) -> Result<usize, usize> {
        let bit = 1u16 << digit;
        let before = (self.used & (bit - 1)).count_ones() as usize;
        if self.used & bit == 0 {
            Err(before)
        } else {
            Ok(before)
        }
    }
}

impl<T> Default for Trie<T> {
    fn default() -> Self {
        Trie {
            root: None,
            levels: 0,
        }
    }
}

impl<T> FromIterator<T> for Trie<T> {
    fn from_iter<I: IntoIterator<Item = T>>(values: I) -> Self {
        let leaves = (0..).zip(values).map(|(key, value)| Slot::Leaf(key, value));
        let mut slots: Vec<Slot<T>> = leaves.collect();
        let mut levels = 0;
        while slots.len() > 1 {
            let mut rest = slots.into_iter();
            slots =
                std::iter::from_fn(|| parent_of(rest.by_ref().take(FANOUT).collect())).collect();
            levels += 1;
        }
        Trie {
            root: slots.pop(),
            levels,
        }
    }
}

fn parent_of<T>(slots: Vec<Slot<T>>) -> Option<Slot<T>> {
    if matches!(slots.as_slice(), [] | [Slot::Leaf(..)]) {
        return slots.into_iter().next();
    }
    let used = u16::MAX >> (FANOUT - slots.len());
    Some(Slot::Branch(Arc::new(Branch { used, slots })))
}

impl<T> Trie<T> {
    pub fn is_empty(&self) -> bool {
        self.root.is_none()
    }

    pub fn get(&self, key: u64) -> Option<&T> {
        let mut slot = self.root.as_ref()?;
        let mut level = self.levels;
        loop {
            match slot {
                Slot::Leaf(at, value) => return (*at == key).then_some(value),
                Slot::Branch(branch) => {
                    slot = &branch.slots[branch.position(digit(key, level)).ok()?];
                    level -= 1;
                }
            }
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (u64, &T)> {
        let mut slots = self.root.as_slice().iter();
        let mut above = Vec::new();
        std::iter::from_fn(move || {
            loop {
                match slots.next() {
                    Some(Slot::Leaf(key, value)) => return Some((*key, value)),
                    Some(Slot::Branch(branch)) => {
                        above.push(mem::replace(&mut slots, branch.slots.iter()));
                    }
                    None => slots = above.pop()?,
                }
            }
        })
    }
}

impl<T: Clone> Trie<T> {
    pub fn get_mut(&mut self, key: u64) -> Option<&mut T> {
        self.get(key)?;
        let mut slot = self.root.as_mut()?;
        let mut level = self.levels;
        loop {
            match slot {
                Slot::Leaf(_, value) => return Some(value),
                Slot::Branch(branch) => {
                    let at = branch.position(digit(key, level)).ok()?;
                    slot = &mut Arc::make_mut(branch).slots[at];
                    level -= 1;
                }
            }
        }
    }

    pub fn insert(&mut self, key: u64, value: T) -> Option<T> {
        while self.levels < MAX_LEVELS && key >> (DIGIT_BITS * self.levels) != 0 {
            self.add_level();
        }
        if let Some(root) = &mut self.root {
            return put(root, self.levels, key, value);
        }
        self.root = Some(Slot::Leaf(key, value));
        None
    }

    fn add_level(&mut self) {
        if let Some(Slot::Branch(root)) = &self.root {
            let below = Slot::Branch(Arc::clone(root));
            self.root = Some(Slot::Branch(Arc::new(Branch {
                used: 1,
                slots: vec![below],
            })));
        }
        self.levels += 1;
    }

    pub fn remove(&mut self, key: u64) -> Option<T> {
        self.get(key)?;
        if let Some(root @ Slot::Branch(_)) = &mut self.root {
            return cut(root, self.levels, key);
        }
        match self.root.take() {
            Some(Slot::Leaf(_, value)) => Some(value),
            _ => None,
        }
    }
}

fn put<T: Clone>(slot: &mut Slot<T>, level: u32, key: u64, value: T) -> Option<T> {
    if let Slot::Leaf(at, held) = slot {
        if *at == key {
            return Some(mem::replace(held, value));
        }
        let used = 1 << digit(*at, level);
        let leaf = Slot::Leaf(*at, held.clone());
        *slot = Slot::Branch(Arc::new(Branch {
            used,
            slots: vec![leaf],
        }));
    }
    let Slot::Branch(branch) = slot else {
        return None;
    };
    let branch = Arc::make_mut(branch);
    let digit = digit(key, level);
    match branch.position(digit) {
        Ok(at) => put(&mut branch.slots[at], level - 1, key, value),
        Err(at) => {
            branch.used |= 1 << digit;
            branch.slots.insert(at, Slot::Leaf(key, value));
            None
        }
    }
}

fn cut<T: Clone>(slot: &mut Slot<T>, level: u32, key: u64) -> Option<T> {
    let Slot::Branch(branch) = slot else {
        return None;
    };
    let branch = Arc::make_mut(branch);
    let digit = digit(key, level);
    let at = branch.position(digit).ok()?;
    let removed = if matches!(branch.slots[at], Slot::Branch(_)) {
        cut(&mut branch.slots[at], level - 1, key)
    } else {
        branch.used &= !(1 << digit);
        match branch.slots.remove(at) {
            Slot::Leaf(_, value) => Some(value),
            Slot::Branch(_) => None,
        }
    };
    if let [Slot::Leaf(at, value)] = branch.slots.as_slice() {
        *slot = Slot::Leaf(*at, value.clone());
    }
    removed
}
