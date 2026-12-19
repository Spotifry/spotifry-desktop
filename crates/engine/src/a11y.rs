// the accessibility tree for screen readers (Orca, Narrator, NVDA, VoiceOver) through AccessKit

use crate::gfx::Rect;
use crate::ui::input::KeyPress;
use crate::ui::{Id, Key, Mods, Role, Ui};
use accesskit::{
    Action, ActionData, ActionHandler, ActionRequest, ActivationHandler, DeactivationHandler, Node, NodeId, Role as Ak,
    Toggled, TreeId, TreeInfo, TreeUpdate,
};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const ROOT: NodeId = NodeId(1);

// a value a screen reader asked for
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SetTo {
    Number(f64),
    Text(String),
}

// what the layout knows about one box
pub(crate) struct Spec {
    pub id: Option<Id>,
    pub role: Option<Role>,
    pub label: Option<String>,
    pub value: Option<String>,
    pub toggled: Option<bool>,
    pub range: Option<(f64, f64, f64)>,
    pub text: Option<String>,
    pub rect: Rect,
    pub disabled: bool,
    pub focusable: bool,
    pub passive: bool,
}

struct Entry {
    id: u64,
    role: Role,
    label: Option<String>,
    value: Option<String>,
    toggled: Option<bool>,
    range: Option<(f64, f64, f64)>,
    rect: Rect,
    disabled: bool,
    click: bool,
    focus: bool,
    children: Vec<usize>,
}

// the boxes painted this frame that a screen reader should know about, nested like the box tree
pub(crate) struct Collector {
    scale: f32,
    window: (f32, f32),
    nodes: Vec<Entry>,
    stack: Vec<usize>,
    roots: Vec<usize>,
    used: HashSet<u64>,
}

impl Collector {
    pub(crate) fn new(scale: f32) -> Self {
        Self {
            scale,
            window: (0.0, 0.0),
            nodes: Vec::new(),
            stack: Vec::new(),
            roots: Vec::new(),
            used: HashSet::new(),
        }
    }

    pub(crate) fn clear(&mut self, window: (f32, f32)) {
        self.window = window;
        self.nodes.clear();
        self.stack.clear();
        self.roots.clear();
        self.used.clear();
    }

    // true if the box got a node, which `close` must then be called for after its children
    pub(crate) fn open(&mut self, s: Spec) -> bool {
        let named = s.id.is_some() && s.label.is_some();
        if s.role.is_none() && !named && s.text.is_none() {
            return false;
        }
        let parent = self.stack.last().copied();
        // a button's own words are already its name
        let covered = parent.is_some_and(|p| {
            let p = &self.nodes[p];
            p.label.is_some()
                && matches!(
                    p.role,
                    Role::Button | Role::Link | Role::Toggle | Role::MenuItem | Role::Tab
                )
        });
        if covered && s.role.is_none() && !named {
            return false;
        }
        let role = s.role.unwrap_or(Role::Label);
        let seed = parent.map_or(ROOT.0, |p| self.nodes[p].id);
        let mut n = self.nodes.len() as u64;
        let id =
            s.id.filter(|i| *i > ROOT.0 && !self.used.contains(i))
                .unwrap_or_else(|| {
                    loop {
                        // a box with no id gets one from its place in the tree, so it keeps it from frame to frame
                        let h = (seed.rotate_left(17) ^ 0x9E37_79B9_7F4A_7C15)
                            .wrapping_add(n)
                            .wrapping_mul(0x517c_c1b7_2722_0a95);
                        n += 1;
                        if h > ROOT.0 && !self.used.contains(&h) {
                            break h;
                        }
                    }
                });
        self.used.insert(id);
        let (label, value) = if role == Role::Label {
            (None, s.label.or(s.text))
        } else {
            (s.label.or(s.text), s.value)
        };
        let clickable = matches!(
            role,
            Role::Button | Role::Link | Role::Toggle | Role::MenuItem | Role::Tab | Role::ListItem
        );
        let live = s.id.is_some() && !s.disabled;
        let at = self.nodes.len();
        self.nodes.push(Entry {
            id,
            role,
            label,
            value,
            toggled: s.toggled,
            range: s.range,
            rect: s.rect,
            disabled: s.disabled,
            click: live && clickable,
            focus: live && (s.focusable || !s.passive),
            children: Vec::new(),
        });
        match parent {
            Some(p) => self.nodes[p].children.push(at),
            None => self.roots.push(at),
        }
        self.stack.push(at);
        true
    }

    pub(crate) fn close(&mut self) {
        self.stack.pop();
    }

    // the words of a node: its label, else its text, else its children's words
    fn words_of(&self, e: &Entry) -> String {
        match e.label.as_ref().or(e.value.as_ref()) {
            Some(w) => w.clone(),
            None => e
                .children
                .iter()
                .map(|&c| self.words_of(&self.nodes[c]))
                .filter(|w| !w.is_empty())
                .collect::<Vec<_>>()
                .join(" "),
        }
    }

    pub(crate) fn clickables(&self) -> Vec<(u64, String)> {
        self.nodes
            .iter()
            .filter(|e| e.click)
            .map(|e| (e.id, self.words_of(e)))
            .collect()
    }

    pub(crate) fn words(&self) -> Vec<String> {
        self.nodes
            .iter()
            .filter_map(|e| e.label.as_ref().or(e.value.as_ref()).cloned())
            .collect()
    }

    fn node(&self, e: &Entry) -> Node {
        let mut n = Node::new(match e.role {
            Role::Button => Ak::Button,
            Role::Link => Ak::Link,
            Role::Toggle => Ak::Switch,
            Role::Slider => Ak::Slider,
            Role::TextInput => Ak::TextInput,
            Role::Heading => Ak::Heading,
            Role::List => Ak::List,
            Role::ListItem => Ak::ListItem,
            Role::Menu => Ak::Menu,
            Role::MenuItem => Ak::MenuItem,
            Role::Dialog => Ak::Dialog,
            Role::Tab => Ak::Tab,
            Role::Image => Ak::Image,
            Role::Label => Ak::Label,
            Role::Group => Ak::Group,
            Role::ProgressBar => Ak::ProgressIndicator,
        });
        if let Some(l) = &e.label {
            n.set_label(l.clone());
        }
        if let Some(v) = &e.value {
            n.set_value(v.clone());
        }
        match (e.toggled, e.role) {
            (Some(on), Role::Tab) => n.set_selected(on),
            (Some(on), _) => n.set_toggled(Toggled::from(on)),
            _ => {}
        }
        if matches!(e.role, Role::Slider | Role::ProgressBar) {
            if let Some(v) = e.value.as_deref().and_then(|v| v.parse::<f64>().ok()) {
                n.set_numeric_value(v);
            }
            if let Some((min, max, step)) = e.range {
                n.set_min_numeric_value(min);
                n.set_max_numeric_value(max);
                if step > 0.0 {
                    n.set_numeric_value_step(step);
                }
            }
        }
        if e.role == Role::Dialog {
            n.set_modal();
        }
        if e.disabled {
            n.set_disabled();
        }
        if e.click {
            n.add_action(Action::Click);
        }
        if e.focus {
            n.add_action(Action::Focus);
        }
        if matches!(e.role, Role::Slider) && !e.disabled {
            for a in [Action::Increment, Action::Decrement, Action::SetValue] {
                n.add_action(a);
            }
        }
        if e.role == Role::TextInput && !e.disabled {
            n.add_action(Action::SetValue);
        }
        let s = f64::from(self.scale);
        let r = e.rect;
        n.set_bounds(accesskit::Rect {
            x0: f64::from(r.x) * s,
            y0: f64::from(r.y) * s,
            x1: f64::from(r.right()) * s,
            y1: f64::from(r.bottom()) * s,
        });
        n.set_children(e.children.iter().map(|&c| NodeId(self.nodes[c].id)).collect::<Vec<_>>());
        n
    }
}

// the whole tree of the last painted frame; None when no screen reader is on
pub(crate) fn tree(ui: &Ui) -> Option<TreeUpdate> {
    let c = ui.a11y.as_ref()?;
    let s = f64::from(c.scale);
    let mut window = Node::new(Ak::Window);
    window.set_bounds(accesskit::Rect {
        x0: 0.0,
        y0: 0.0,
        x1: f64::from(c.window.0) * s,
        y1: f64::from(c.window.1) * s,
    });
    window.set_children(c.roots.iter().map(|&i| NodeId(c.nodes[i].id)).collect::<Vec<_>>());
    let mut nodes = Vec::with_capacity(c.nodes.len() + 1);
    nodes.push((ROOT, window));
    nodes.extend(c.nodes.iter().map(|e| (NodeId(e.id), c.node(e))));
    let focus = ui.focused().filter(|f| c.used.contains(f)).map_or(ROOT, NodeId);
    Some(TreeUpdate {
        nodes,
        tree: Some(TreeInfo::new(ROOT)),
        tree_id: TreeId::ROOT,
        focus,
    })
}

impl Ui {
    // the screen reader is on: the next frames collect the tree at this scale
    pub(crate) fn a11y_on(&mut self, scale: f32) {
        match &mut self.a11y {
            Some(c) => c.scale = scale,
            None => self.a11y = Some(Collector::new(scale)),
        }
    }

    pub(crate) fn a11y_off(&mut self) {
        self.a11y = None;
    }

    // a number a screen reader set on this box this frame
    pub(crate) fn a11y_number(&mut self, id: Id) -> Option<f64> {
        let i = self.a11y_set.iter().position(|(t, _)| *t == id)?;
        match self.a11y_set.remove(i).1 {
            SetTo::Number(n) => Some(n),
            SetTo::Text(s) => s.trim().parse().ok(),
        }
    }

    // the text a screen reader set on this box this frame
    pub(crate) fn a11y_text(&mut self, id: Id) -> Option<String> {
        let i = self.a11y_set.iter().position(|(t, _)| *t == id)?;
        match self.a11y_set.remove(i).1 {
            SetTo::Text(s) => Some(s),
            SetTo::Number(n) => Some(n.to_string()),
        }
    }
}

// a screen reader's request, as the input it stands for; call it after `begin` and before the frame is built
pub(crate) fn act(ui: &mut Ui, req: ActionRequest) {
    let id = req.target_node.0;
    let key = |ui: &mut Ui, key| {
        ui.focus(id);
        ui.input.keys.push(KeyPress {
            key,
            mods: Mods::default(),
            repeat: false,
            used: false,
        });
    };
    match req.action {
        Action::Click => ui.click(id),
        Action::Focus => ui.focus(id),
        Action::Increment => key(ui, Key::Right),
        Action::Decrement => key(ui, Key::Left),
        Action::SetValue => match req.data {
            Some(ActionData::NumericValue(n)) => ui.a11y_set.push((id, SetTo::Number(n))),
            Some(ActionData::Value(s)) => ui.a11y_set.push((id, SetTo::Text(s.into()))),
            _ => {}
        },
        _ => {}
    }
}

// what the adapter's callbacks (any thread) leave for the window loop
pub(crate) struct Shared {
    pub active: AtomicBool,
    pub actions: Mutex<Vec<ActionRequest>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Shared {
    pub(crate) fn take(&self) -> Vec<ActionRequest> {
        self.actions
            .lock()
            .map(|mut a| std::mem::take(&mut *a))
            .unwrap_or_default()
    }
}

struct Handler(Arc<Shared>);

impl ActivationHandler for Handler {
    // the tree comes with the next frame, which this asks for
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.0.active.store(true, Ordering::Relaxed);
        (self.0.wake)();
        None
    }
}

impl ActionHandler for Handler {
    fn do_action(&mut self, request: ActionRequest) {
        if let Ok(mut a) = self.0.actions.lock() {
            a.push(request);
        }
        (self.0.wake)();
    }
}

impl DeactivationHandler for Handler {
    fn deactivate_accessibility(&mut self) {
        self.0.active.store(false, Ordering::Relaxed);
    }
}

// the adapter, made while the window is still hidden (a winit rule); None if it was shown already
pub(crate) fn attach(
    event_loop: &winit::event_loop::ActiveEventLoop,
    window: &winit::window::Window,
    wake: Arc<dyn Fn() + Send + Sync>,
) -> Option<(accesskit_winit::Adapter, Arc<Shared>)> {
    if window.is_visible() == Some(true) {
        return None;
    }
    let shared = Arc::new(Shared {
        active: AtomicBool::new(false),
        actions: Mutex::new(Vec::new()),
        wake,
    });
    let adapter = accesskit_winit::Adapter::with_direct_handlers(
        event_loop,
        window,
        Handler(shared.clone()),
        Handler(shared.clone()),
        Handler(shared.clone()),
    );
    Some((adapter, shared))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Color;
    use crate::testing::{layout, ui_only};
    use crate::ui::{col, id, row};
    use crate::widgets::{SliderLook, icon_button, slider, switch};

    fn request(action: Action, target: Id, data: Option<ActionData>) -> ActionRequest {
        ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node: NodeId(target),
            data,
        }
    }

    fn on() -> Ui {
        let mut ui = ui_only();
        ui.a11y_on(1.0);
        ui
    }

    fn find(t: &TreeUpdate, id: Id) -> &Node {
        &t.nodes.iter().find(|(n, _)| n.0 == id).expect("node").1
    }

    fn look() -> SliderLook {
        SliderLook {
            width: Some(200.0),
            track: 3.0,
            fill: Color::hex(0xFF8A3D),
            knob: 14.0,
            knob_on_hover: false,
        }
    }

    #[test]
    fn button_node_has_name() {
        let mut ui = on();
        layout(&mut ui, 200.0, 100.0, |ui| {
            col().child(icon_button(ui, id("play"), "play", 40.0, 18.0, "Play"))
        });
        let t = tree(&ui).unwrap();
        let n = find(&t, id("play"));
        assert_eq!((n.role(), n.label()), (Ak::Button, Some("Play")));
        assert!(n.supports_action(Action::Click));
        assert_eq!(n.bounds().map(|b| (b.x1 - b.x0, b.y1 - b.y0)), Some((40.0, 40.0)));
    }

    #[test]
    fn bounds_are_physical_pixels() {
        let mut ui = ui_only();
        ui.a11y_on(2.0);
        layout(&mut ui, 200.0, 100.0, |ui| {
            col().child(icon_button(ui, id("play"), "play", 40.0, 18.0, "Play"))
        });
        let t = tree(&ui).unwrap();
        assert_eq!(find(&t, id("play")).bounds().map(|b| b.x1 - b.x0), Some(80.0));
    }

    #[test]
    fn switch_row_reports_checked() {
        for want in [true, false] {
            let mut ui = on();
            layout(&mut ui, 300.0, 60.0, |ui| {
                col().child(
                    row()
                        .id(id("shuffle"))
                        .role(Role::Toggle)
                        .label("Shuffle")
                        .toggled(want)
                        .child(switch(ui, id("sw"), want)),
                )
            });
            let t = tree(&ui).unwrap();
            let n = find(&t, id("shuffle"));
            assert_eq!(n.role(), Ak::Switch);
            assert_eq!(n.toggled(), Some(Toggled::from(want)));
        }
    }

    fn slide(ui: &mut Ui, value: f32) -> Option<f32> {
        let mut out = None;
        layout(ui, 300.0, 40.0, |ui| {
            let (el, new, _) = slider(ui, id("vol"), value, 0.0, 1.0, 0.1, look());
            out = new;
            col().child(el)
        });
        out
    }

    #[test]
    fn slider_value_and_increment() {
        let mut ui = on();
        slide(&mut ui, 0.5);
        let t = tree(&ui).unwrap();
        let n = find(&t, id("vol"));
        assert_eq!((n.role(), n.numeric_value()), (Ak::Slider, Some(0.5)));
        assert_eq!((n.min_numeric_value(), n.max_numeric_value()), (Some(0.0), Some(1.0)));
        assert!(n.supports_action(Action::Increment));

        // a request lands after `begin`, like in the window loop
        let mut got = None;
        layout(&mut ui, 300.0, 40.0, |ui| {
            act(ui, request(Action::Increment, id("vol"), None));
            let (el, new, _) = slider(ui, id("vol"), 0.5, 0.0, 1.0, 0.1, look());
            got = new;
            col().child(el)
        });
        assert!((got.unwrap() - 0.6).abs() < 1e-5);

        let mut got = None;
        layout(&mut ui, 300.0, 40.0, |ui| {
            act(
                ui,
                request(Action::SetValue, id("vol"), Some(ActionData::NumericValue(0.8))),
            );
            let (el, new, _) = slider(ui, id("vol"), 0.5, 0.0, 1.0, 0.1, look());
            got = new;
            col().child(el)
        });
        assert!((got.unwrap() - 0.8).abs() < 1e-5);
    }

    #[test]
    fn set_value_fills_text_field() {
        use crate::widgets::{FieldOpts, text_field};
        let mut ui = on();
        let mut value = String::from("old");
        layout(&mut ui, 300.0, 40.0, |ui| {
            let (el, _) = text_field(ui, id("name"), &mut value, FieldOpts::default());
            col().child(el)
        });
        let t = tree(&ui).unwrap();
        assert_eq!(find(&t, id("name")).role(), accesskit::Role::TextInput);
        assert!(find(&t, id("name")).supports_action(Action::SetValue));
        layout(&mut ui, 300.0, 40.0, |ui| {
            act(
                ui,
                request(Action::SetValue, id("name"), Some(ActionData::Value("new".into()))),
            );
            let (el, _) = text_field(ui, id("name"), &mut value, FieldOpts::default());
            col().child(el)
        });
        assert_eq!(value, "new");
    }

    #[test]
    fn focus_follows_ui() {
        let mut ui = on();
        ui.focus(id("b"));
        let build = |ui: &mut Ui| {
            col()
                .child(icon_button(ui, id("a"), "play", 40.0, 18.0, "A"))
                .child(icon_button(ui, id("b"), "play", 40.0, 18.0, "B"))
        };
        layout(&mut ui, 200.0, 100.0, build);
        assert_eq!(tree(&ui).unwrap().focus, NodeId(id("b")));
        ui.blur();
        layout(&mut ui, 200.0, 100.0, build);
        assert_eq!(tree(&ui).unwrap().focus, ROOT);
    }

    #[test]
    fn click_action_clicks() {
        let mut ui = on();
        let mut clicked = false;
        layout(&mut ui, 200.0, 100.0, |ui| {
            act(ui, request(Action::Click, id("play"), None));
            let el = icon_button(ui, id("play"), "play", 40.0, 18.0, "Play");
            clicked = ui.clicked(id("play"));
            col().child(el)
        });
        assert!(clicked);
        layout(&mut ui, 200.0, 100.0, |ui| {
            act(ui, request(Action::Focus, id("play"), None));
            col().child(icon_button(ui, id("play"), "play", 40.0, 18.0, "Play"))
        });
        assert!(ui.is_focused(id("play")));
    }

    #[test]
    fn no_tree_when_inactive() {
        let mut ui = ui_only();
        layout(&mut ui, 200.0, 100.0, |ui| {
            col().child(icon_button(ui, id("play"), "play", 40.0, 18.0, "Play"))
        });
        assert!(tree(&ui).is_none());
        ui.a11y_on(1.0);
        ui.a11y_off();
        assert!(ui.a11y.is_none());
    }
}
