use crate::groups::{self, Groups};
use crate::ids::{GroupId, TabId};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq)]
enum Edge {
    Left,
    Right,
}

struct Node {
    panes: usize,
    size: usize,
    kind: Kind,
}

enum Kind {
    Tab(TabId),
    Group(Vec<Node>),
}

impl Node {
    fn is_partial(&self) -> bool {
        self.panes > 0 && self.panes < self.size
    }
}

#[derive(Default)]
struct Builder {
    root: Vec<Node>,
    open: Vec<(GroupId, Vec<Node>)>,
    closed: HashSet<GroupId>,
}

impl Builder {
    fn push(&mut self, node: Node) {
        match self.open.last_mut() {
            Some((_, children)) => children.push(node),
            None => self.root.push(node),
        }
    }

    fn close_to(&mut self, keep: usize) {
        while self.open.len() > keep {
            let Some((id, children)) = self.open.pop() else {
                break;
            };
            self.closed.insert(id);
            self.push(Node {
                panes: children.iter().map(|c| c.panes).sum(),
                size: children.iter().map(|c| c.size).sum(),
                kind: Kind::Group(children),
            });
        }
    }
}

fn tree(
    tab_ids: &[TabId],
    block: &HashSet<&TabId>,
    groups: &Groups,
    innermost: &HashMap<TabId, GroupId>,
) -> Option<Vec<Node>> {
    let mut builder = Builder::default();
    for tab in tab_ids {
        let mut path = innermost
            .get(tab)
            .map(|gid| groups::ancestors(groups, gid.as_str()))
            .unwrap_or_default();
        path.reverse();
        path.extend(innermost.get(tab).cloned());
        let shared = builder
            .open
            .iter()
            .zip(&path)
            .take_while(|((open, _), wanted)| open == *wanted)
            .count();
        builder.close_to(shared);
        for gid in &path[shared..] {
            if builder.closed.contains(gid) {
                return None;
            }
            builder.open.push((gid.clone(), Vec::new()));
        }
        builder.push(Node {
            panes: usize::from(block.contains(tab)),
            size: 1,
            kind: Kind::Tab(tab.clone()),
        });
    }
    builder.close_to(0);
    Some(builder.root)
}

fn narrowed(node: Node, edge: Option<Edge>) -> Option<Node> {
    let Node { panes, size, kind } = node;
    let kind = match kind {
        Kind::Group(children) => Kind::Group(gather(children, edge)?),
        tab @ Kind::Tab(_) => tab,
    };
    Some(Node { panes, size, kind })
}

fn gather(children: Vec<Node>, edge: Option<Edge>) -> Option<Vec<Node>> {
    let holders: Vec<usize> = children
        .iter()
        .enumerate()
        .filter(|(_, child)| child.panes > 0)
        .map(|(i, _)| i)
        .collect();
    let partial: Vec<usize> = holders
        .iter()
        .copied()
        .filter(|&i| children[i].is_partial())
        .collect();
    let most_partial = if edge.is_some() { 1 } else { 2 };
    if partial.len() > most_partial {
        return None;
    }
    if edge.is_none() && holders.len() <= 1 {
        return children
            .into_iter()
            .enumerate()
            .map(|(i, child)| {
                if holders.contains(&i) && child.is_partial() {
                    narrowed(child, None)
                } else {
                    Some(child)
                }
            })
            .collect();
    }
    let (lead, tail) = match (edge, partial.as_slice()) {
        (_, []) => (None, None),
        (Some(Edge::Right), [only]) => (Some(*only), None),
        (Some(Edge::Left), [only]) => (None, Some(*only)),
        (None, [only]) if holders.first() == Some(only) => (Some(*only), None),
        (None, [only]) => (None, Some(*only)),
        (_, [first, last]) => (Some(*first), Some(*last)),
        _ => return None,
    };
    let anchor = lead.or(tail).or_else(|| holders.first().copied());
    let gap = match (edge, anchor) {
        (Some(Edge::Left), _) => 0,
        (Some(Edge::Right), _) => children.len() - holders.len(),
        (None, anchor) => anchor.map_or(0, |at| at - holders.iter().filter(|&&i| i < at).count()),
    };
    let mut order: Vec<usize> = Vec::with_capacity(holders.len());
    order.extend(lead);
    order.extend(
        holders
            .iter()
            .copied()
            .filter(|&i| Some(i) != lead && Some(i) != tail),
    );
    order.extend(tail);
    let mut slots: Vec<Option<Node>> = children.into_iter().map(Some).collect();
    let mut run: Vec<Node> = Vec::with_capacity(order.len());
    for i in order {
        let node = slots[i].take()?;
        run.push(if Some(i) == lead {
            narrowed(node, Some(Edge::Right))?
        } else if Some(i) == tail {
            narrowed(node, Some(Edge::Left))?
        } else {
            node
        });
    }
    let mut rest: Vec<Node> = slots.into_iter().flatten().collect();
    let after = rest.split_off(gap);
    rest.extend(run);
    rest.extend(after);
    Some(rest)
}

fn flatten(nodes: Vec<Node>, out: &mut Vec<TabId>) {
    for node in nodes {
        match node.kind {
            Kind::Tab(id) => out.push(id),
            Kind::Group(children) => flatten(children, out),
        }
    }
}

pub(super) fn gather_block(
    tab_ids: &[TabId],
    block: &[TabId],
    groups: &Groups,
    innermost: &HashMap<TabId, GroupId>,
) -> Option<Vec<TabId>> {
    let block: HashSet<&TabId> = block.iter().collect();
    let roots = gather(tree(tab_ids, &block, groups, innermost)?, None)?;
    let mut order = Vec::with_capacity(tab_ids.len());
    flatten(roots, &mut order);
    let spots: Vec<usize> = order
        .iter()
        .enumerate()
        .filter_map(|(i, tab)| block.contains(tab).then_some(i))
        .collect();
    let together = spots
        .first()
        .zip(spots.last())
        .is_some_and(|(first, last)| last - first + 1 == spots.len());
    (together && order.len() == tab_ids.len()).then_some(order)
}
