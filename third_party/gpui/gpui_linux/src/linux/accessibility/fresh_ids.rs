use accesskit::{ActionData, ActionRequest, Node, NodeId, TextPosition, TextSelection, TreeUpdate};
use collections::FxHashMap;

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(crate) struct FreshIds {
    live: FxHashMap<NodeId, NodeId>,
    next: u64,
}

impl FreshIds {
    pub(crate) fn publish(&mut self, mut whole_tree: TreeUpdate) -> TreeUpdate {
        let mut live =
            FxHashMap::with_capacity_and_hasher(whole_tree.nodes.len(), Default::default());
        for (id, _) in &whole_tree.nodes {
            live.entry(*id).or_insert_with(|| {
                self.live.get(id).copied().unwrap_or_else(|| {
                    let fresh = NodeId(self.next);
                    self.next += 1;
                    fresh
                })
            });
        }
        self.live = live;

        for (id, node) in &mut whole_tree.nodes {
            *id = self.live[id];
            relink(node, &self.live);
        }
        let root = whole_tree.tree.as_mut().and_then(|tree| {
            tree.root = *self.live.get(&tree.root)?;
            Some(tree.root)
        });
        if let Some(focus) = self.live.get(&whole_tree.focus).copied().or(root) {
            whole_tree.focus = focus;
        }
        whole_tree
    }

    pub(crate) fn resolve(&self, mut request: ActionRequest) -> Option<ActionRequest> {
        request.target_node = self.element(request.target_node)?;
        if let Some(ActionData::SetTextSelection(selection)) = &mut request.data {
            selection.anchor.node = self.element(selection.anchor.node)?;
            selection.focus.node = self.element(selection.focus.node)?;
        }
        Some(request)
    }

    fn element(&self, published: NodeId) -> Option<NodeId> {
        self.live
            .iter()
            .find_map(|(element, id)| (*id == published).then_some(*element))
    }
}

fn relink(node: &mut Node, live: &FxHashMap<NodeId, NodeId>) {
    macro_rules! lists {
        ($($get:ident $set:ident),+ $(,)?) => {$(
            if !node.$get().is_empty() {
                let linked: Vec<NodeId> =
                    node.$get().iter().filter_map(|id| live.get(id).copied()).collect();
                node.$set(linked);
            }
        )+};
    }
    macro_rules! links {
        ($($get:ident $set:ident $clear:ident),+ $(,)?) => {$(
            if let Some(id) = node.$get() {
                match live.get(&id) {
                    Some(id) => node.$set(*id),
                    None => node.$clear(),
                }
            }
        )+};
    }
    lists!(
        children set_children,
        controls set_controls,
        details set_details,
        described_by set_described_by,
        flow_to set_flow_to,
        labelled_by set_labelled_by,
        owns set_owns,
        radio_group set_radio_group,
    );
    links!(
        active_descendant set_active_descendant clear_active_descendant,
        error_message set_error_message clear_error_message,
        in_page_link_target set_in_page_link_target clear_in_page_link_target,
        member_of set_member_of clear_member_of,
        next_on_line set_next_on_line clear_next_on_line,
        previous_on_line set_previous_on_line clear_previous_on_line,
        popup_for set_popup_for clear_popup_for,
    );
    if let Some(selection) = node.text_selection().copied() {
        let position = |at: TextPosition| {
            Some(TextPosition {
                node: *live.get(&at.node)?,
                ..at
            })
        };
        match (position(selection.anchor), position(selection.focus)) {
            (Some(anchor), Some(focus)) => {
                node.set_text_selection(TextSelection { anchor, focus });
            }
            _ => node.clear_text_selection(),
        }
    }
}
