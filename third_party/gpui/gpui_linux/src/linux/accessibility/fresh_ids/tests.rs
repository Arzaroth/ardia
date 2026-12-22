use super::FreshIds;
use accesskit::{
    Action, ActionData, ActionHandler, ActionRequest, Node, NodeId, Role, TextPosition,
    TextSelection, Tree, TreeId, TreeUpdate,
};
use accesskit_atspi_common::{
    Adapter, AdapterCallback, AppContext, Event, InterfaceSet, NodeId as ObjectId, NodeIdOrRoot,
    ObjectEvent, State, WindowBounds,
};
use collections::{FxHashMap, FxHashSet};
use parking_lot::Mutex;
use std::sync::Arc;

const WINDOW: NodeId = NodeId(0);
const FIELD: NodeId = NodeId(7_001);
const FIELD_TEXT: NodeId = NodeId(7_002);
const MENU: NodeId = NodeId(8_001);
const ITEM: NodeId = NodeId(8_002);
const CLOSABLE: [NodeId; 3] = [FIELD, MENU, ITEM];

#[derive(Default)]
struct Bus {
    objects: FxHashMap<NodeId, ObjectId>,
    gone: FxHashSet<NodeId>,
}

fn published_id(object: ObjectId) -> NodeId {
    NodeId((u128::from(object) >> 64) as u64)
}

struct Listener(Arc<Mutex<Bus>>);

impl AdapterCallback for Listener {
    fn register_interfaces(&self, _: &Adapter, object: ObjectId, _: InterfaceSet) {
        self.0.lock().objects.insert(published_id(object), object);
    }

    fn unregister_interfaces(&self, _: &Adapter, _: ObjectId, _: InterfaceSet) {}

    fn emit_event(&self, _: &Adapter, event: Event) {
        if let Event::Object {
            target: NodeIdOrRoot::Node(object),
            event: ObjectEvent::StateChanged(State::Defunct, true),
        } = event
        {
            self.0.lock().gone.insert(published_id(object));
        }
    }
}

struct Performed(Arc<Mutex<Vec<ActionRequest>>>);

impl ActionHandler for Performed {
    fn do_action(&mut self, request: ActionRequest) {
        self.0.lock().push(request);
    }
}

#[derive(Clone, Copy, Default)]
struct Shown {
    field: bool,
    menu: bool,
    item: bool,
    focus: Option<NodeId>,
}

impl Shown {
    fn has(&self, element: NodeId) -> bool {
        match element {
            FIELD => self.field,
            MENU => self.menu,
            ITEM => self.menu && self.item,
            _ => true,
        }
    }

    fn tree(&self) -> TreeUpdate {
        let mut window = Node::new(Role::Window);
        let mut nodes = Vec::new();
        let mut children = Vec::new();
        if self.field {
            children.push(FIELD);
            let mut field = Node::new(Role::TextInput);
            field.set_children([FIELD_TEXT]);
            field.set_controls([MENU]);
            field.set_active_descendant(ITEM);
            let at = |character_index| TextPosition {
                node: FIELD_TEXT,
                character_index,
            };
            field.set_text_selection(TextSelection {
                anchor: at(0),
                focus: at(1),
            });
            nodes.push((FIELD, field));
            let mut text = Node::new(Role::TextRun);
            text.set_value("a");
            text.set_character_lengths([1]);
            nodes.push((FIELD_TEXT, text));
        }
        if self.menu {
            children.push(MENU);
            let mut menu = Node::new(Role::Menu);
            menu.set_popup_for(FIELD);
            if self.item {
                menu.set_children([ITEM]);
                let mut item = Node::new(Role::MenuItem);
                item.set_labelled_by([MENU, FIELD]);
                nodes.push((ITEM, item));
            }
            nodes.push((MENU, menu));
        }
        window.set_children(children);
        nodes.push((WINDOW, window));
        TreeUpdate {
            nodes,
            tree: Some(Tree::new(WINDOW)),
            tree_id: TreeId::ROOT,
            focus: self.focus.filter(|id| self.has(*id)).unwrap_or(WINDOW),
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Toggle(NodeId),
    Focus(NodeId),
    Press(NodeId),
}

const STEPS: [Step; 8] = [
    Step::Toggle(FIELD),
    Step::Toggle(MENU),
    Step::Toggle(ITEM),
    Step::Focus(FIELD),
    Step::Focus(ITEM),
    Step::Press(FIELD),
    Step::Press(MENU),
    Step::Press(ITEM),
];

struct Window {
    ids: Option<FreshIds>,
    adapter: Adapter,
    bus: Arc<Mutex<Bus>>,
    performed: Arc<Mutex<Vec<ActionRequest>>>,
    shown: Shown,
    on_screen: FxHashSet<NodeId>,
    last_seen: FxHashMap<NodeId, NodeId>,
}

fn references(node: &Node) -> Vec<NodeId> {
    let mut ids: Vec<NodeId> = [node.children(), node.controls(), node.labelled_by()].concat();
    ids.extend(node.active_descendant());
    ids.extend(node.popup_for());
    if let Some(selection) = node.text_selection() {
        ids.extend([selection.anchor.node, selection.focus.node]);
    }
    ids
}

impl Window {
    fn open(fresh: bool) -> Self {
        let mut ids = fresh.then(FreshIds::default);
        let shown = Shown::default();
        let first = match &mut ids {
            Some(ids) => ids.publish(shown.tree()),
            None => shown.tree(),
        };
        let bus = Arc::new(Mutex::new(Bus::default()));
        let performed = Arc::new(Mutex::new(Vec::new()));
        let adapter = Adapter::new(
            &AppContext::new(None),
            Listener(bus.clone()),
            first,
            true,
            WindowBounds::default(),
            Performed(performed.clone()),
        );
        Self {
            ids,
            adapter,
            bus,
            performed,
            shown,
            on_screen: FxHashSet::default(),
            last_seen: FxHashMap::default(),
        }
    }

    fn draw(&mut self) -> Result<(), String> {
        let plain = self.shown.tree();
        let elements: Vec<NodeId> = plain.nodes.iter().map(|(id, _)| *id).collect();
        let tree = match &mut self.ids {
            Some(ids) => ids.publish(plain),
            None => plain,
        };
        let live: FxHashSet<NodeId> = tree.nodes.iter().map(|(id, _)| *id).collect();
        for (element, (id, _)) in elements.iter().zip(&tree.nodes) {
            let before = self.last_seen.insert(*element, *id);
            if self.on_screen.contains(element) && before != Some(*id) {
                return Err(format!("{element:?} stayed but its id changed"));
            }
        }
        self.on_screen = elements.iter().copied().collect();
        if live.len() != elements.len() {
            return Err("two elements share an id".into());
        }
        let linked = tree.nodes.iter().flat_map(|(_, node)| references(node));
        let roots = [tree.focus, tree.tree.as_ref().expect("whole tree").root];
        let dangling = linked.chain(roots).find(|id| !live.contains(id));
        if self.ids.is_some() && dangling.is_some() {
            return Err(format!("{dangling:?} is linked but not in the tree"));
        }
        self.adapter.update(tree);
        match live.iter().find(|id| self.bus.lock().gone.contains(id)) {
            Some(id) => Err(format!("{id:?} was reported gone and is back")),
            None => Ok(()),
        }
    }

    fn press(&mut self, element: NodeId) -> Result<(), String> {
        let Some(published) = self.last_seen.get(&element).copied() else {
            return Ok(());
        };
        let request = ActionRequest {
            action: Action::Click,
            target_tree: TreeId::ROOT,
            target_node: published,
            data: None,
        };
        let resolved = match &self.ids {
            Some(ids) => ids.resolve(request),
            None => self.shown.has(element).then_some(request),
        };
        let expected = self.shown.has(element).then_some(element);
        if resolved.map(|request| request.target_node) != expected {
            return Err(format!("a press meant for {expected:?} went elsewhere"));
        }
        let object = self.bus.lock().objects[&published];
        let accepted = self.adapter.platform_node(object).grab_focus().is_ok();
        let requested = self
            .performed
            .lock()
            .pop()
            .map(|request| request.target_node);
        if accepted != expected.is_some() || requested != expected.map(|_| published) {
            return Err(format!("the adapter sent {requested:?} for {element:?}"));
        }
        Ok(())
    }

    fn take(&mut self, step: Step) -> Result<(), String> {
        match step {
            Step::Toggle(FIELD) => self.shown.field ^= true,
            Step::Toggle(MENU) => self.shown.menu ^= true,
            Step::Toggle(_) => self.shown.item ^= true,
            Step::Focus(element) => self.shown.focus = Some(element),
            Step::Press(element) => return self.press(element),
        }
        self.draw()
    }
}

fn every_sequence(fresh: bool, length: u32) -> Result<usize, String> {
    let count = STEPS.len().pow(length);
    for sequence in 0..count {
        let mut window = Window::open(fresh);
        let mut taken = Vec::new();
        for place in 0..length {
            let step = STEPS[sequence / STEPS.len().pow(place) % STEPS.len()];
            taken.push(step);
            window
                .take(step)
                .map_err(|problem| format!("{problem} after {taken:?}"))?;
        }
    }
    Ok(count)
}

#[test]
fn an_id_reported_gone_never_comes_back() {
    assert_eq!(every_sequence(true, 5), Ok(32_768));
}

#[test]
fn accesskit_still_reports_reused_ids_gone() {
    let problem = every_sequence(false, 3).expect_err("plain element ids come back");
    assert!(
        problem.contains("was reported gone and is back"),
        "{problem}"
    );
}

#[test]
fn only_what_is_on_screen_is_remembered() {
    let mut window = Window::open(true);
    for _ in 0..1_000 {
        for element in CLOSABLE {
            assert_eq!(window.take(Step::Toggle(element)), Ok(()));
        }
    }
    let ids = window.ids.expect("fresh ids");
    assert_eq!(ids.live.len(), window.shown.tree().nodes.len());
    assert!(ids.next > 1_000);
}

fn node_with_every_link(to: NodeId) -> Node {
    let mut node = Node::new(Role::TextInput);
    node.set_controls([to]);
    node.set_details([to]);
    node.set_described_by([to]);
    node.set_flow_to([to]);
    node.set_labelled_by([to]);
    node.set_owns([to]);
    node.set_radio_group([to]);
    node.set_active_descendant(to);
    node.set_error_message(to);
    node.set_in_page_link_target(to);
    node.set_member_of(to);
    node.set_next_on_line(to);
    node.set_previous_on_line(to);
    node.set_popup_for(to);
    let at = TextPosition {
        node: to,
        character_index: 0,
    };
    node.set_text_selection(TextSelection {
        anchor: at,
        focus: at,
    });
    node
}

fn published_field(link: NodeId) -> (Node, NodeId) {
    let mut window = Node::new(Role::Window);
    window.set_children([FIELD, MENU]);
    let tree = FreshIds::default().publish(TreeUpdate {
        nodes: vec![
            (FIELD, node_with_every_link(link)),
            (MENU, Node::new(Role::Menu)),
            (WINDOW, window),
        ],
        tree: Some(Tree::new(WINDOW)),
        tree_id: TreeId::ROOT,
        focus: FIELD,
    });
    (tree.nodes[0].1.clone(), tree.nodes[1].0)
}

#[test]
fn every_link_follows_its_node_or_goes_with_it() {
    let (linked, menu) = published_field(MENU);
    assert_eq!(linked, node_with_every_link(menu));
    let (unlinked, _) = published_field(ITEM);
    assert!(!format!("{unlinked:?}").contains(&format!("{ITEM:?}")));
    assert!(unlinked.text_selection().is_none());
}

#[test]
fn a_text_selection_reaches_the_live_text_or_nothing() {
    let mut ids = FreshIds::default();
    let shown = Shown {
        field: true,
        ..Shown::default()
    };
    let tree = ids.publish(shown.tree());
    let [field, text] = [tree.nodes[0].0, tree.nodes[1].0];
    let at = |node| TextPosition {
        node,
        character_index: 1,
    };
    let select = |anchor, focus| ActionRequest {
        action: Action::SetTextSelection,
        target_tree: TreeId::ROOT,
        target_node: field,
        data: Some(ActionData::SetTextSelection(TextSelection {
            anchor: at(anchor),
            focus: at(focus),
        })),
    };
    let resolved = ids.resolve(select(text, text)).expect("the field is live");
    assert_eq!(resolved.target_node, FIELD);
    let selection = TextSelection {
        anchor: at(FIELD_TEXT),
        focus: at(FIELD_TEXT),
    };
    assert_eq!(resolved.data, Some(ActionData::SetTextSelection(selection)));
    assert_eq!(ids.resolve(select(text, NodeId(999))), None);
}
