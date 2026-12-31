//! Core-owned semantic accessibility.
//!
//! The types in this module deliberately contain no AppKit, WinUI, or other native handles. A
//! backend projects the immutable snapshot produced here into its platform accessibility API.

use crate::base::{AffineTransform, Point, Rect, Size};
use crate::ui::UIElementExt;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ACCESSIBILITY_ID: AtomicU64 = AtomicU64::new(1);

/// Stable semantic identity. It is intentionally independent from `render_group_id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AccessibilityId(u64);

impl AccessibilityId {
    pub fn new() -> Self {
        Self(NEXT_ACCESSIBILITY_ID.fetch_add(1, Ordering::Relaxed))
    }

    pub const fn from_raw(value: u64) -> Self {
        Self(value)
    }

    pub const fn raw(self) -> u64 {
        self.0
    }
}

impl Default for AccessibilityId {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessibilityRole {
    Button,
    StaticText,
    TextInput,
    SecureTextInput,
    CheckBox,
    RadioButton,
    Switch,
    Slider,
    ComboBox,
    Group,
    /// A list of tabs: its [`Self::Tab`]s, then the content of the shown page.
    TabList,
    /// One tab of a tab list: `state.selected` tells whether it is the shown one and `Activate`
    /// selects it.
    Tab,
    /// A list whose rows are [`Self::ListItem`]s.
    List,
    /// One row of a list. `state.selected` is `Some` when rows can be selected.
    ListItem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessibilityCheckState {
    Off,
    On,
    Mixed,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ValueRange {
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub step: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AccessibilityChildBehavior {
    #[default]
    Automatic,
    Ignore,
    Contain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessibilityActionKind {
    Activate,
    Increment,
    Decrement,
    SetValue,
    SetText,
    Focus,
    Expand,
    Collapse,
    Select,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AccessibilityAction {
    Activate,
    Increment,
    Decrement,
    SetValue(f64),
    SetText(String),
    Focus,
    Expand,
    Collapse,
    Select,
}

impl AccessibilityAction {
    pub fn kind(&self) -> AccessibilityActionKind {
        match self {
            Self::Activate => AccessibilityActionKind::Activate,
            Self::Increment => AccessibilityActionKind::Increment,
            Self::Decrement => AccessibilityActionKind::Decrement,
            Self::SetValue(_) => AccessibilityActionKind::SetValue,
            Self::SetText(_) => AccessibilityActionKind::SetText,
            Self::Focus => AccessibilityActionKind::Focus,
            Self::Expand => AccessibilityActionKind::Expand,
            Self::Collapse => AccessibilityActionKind::Collapse,
            Self::Select => AccessibilityActionKind::Select,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AccessibilityState {
    pub disabled: bool,
    pub focused: bool,
    pub checked: Option<AccessibilityCheckState>,
    pub expanded: Option<bool>,
    pub selected: Option<bool>,
    pub read_only: bool,
    pub value_range: Option<ValueRange>,
}

impl Default for AccessibilityState {
    fn default() -> Self {
        Self {
            disabled: false,
            focused: false,
            checked: None,
            expanded: None,
            selected: None,
            read_only: false,
            value_range: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AccessibilitySemantics {
    pub role: AccessibilityRole,
    pub label: Option<String>,
    pub value: Option<String>,
    pub hint: Option<String>,
    pub identifier: Option<String>,
    pub state: AccessibilityState,
    pub child_behavior: AccessibilityChildBehavior,
    pub actions: Vec<AccessibilityActionKind>,
}

impl AccessibilitySemantics {
    pub fn new(role: AccessibilityRole) -> Self {
        Self {
            role,
            label: None,
            value: None,
            hint: None,
            identifier: None,
            state: AccessibilityState::default(),
            child_behavior: AccessibilityChildBehavior::Automatic,
            actions: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AccessibilitySnapshotNode {
    pub id: AccessibilityId,
    pub semantics: AccessibilitySemantics,
    pub bounds_in_root: Rect,
    pub children: Vec<AccessibilitySnapshotNode>,
}

/// The semantics of an item that an element shows but that is no `UIElement` itself, such as a tab
/// of a native `TabView`; see `UIElementExt::__accessibility_owned_nodes`.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq)]
pub struct AccessibilityOwnedNode {
    /// Kept by the item, so it survives reordering and renaming.
    pub id: AccessibilityId,
    pub semantics: AccessibilitySemantics,
    /// In the owning element's local coordinates; `None` while unknown.
    pub bounds: Option<Rect>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AccessibilitySnapshot {
    pub roots: Vec<AccessibilitySnapshotNode>,
}

/// Where an owner's nested hosted tree (a native TabView page or ScrollView content hosted
/// separately) is spliced into the owning host's semantic tree; see
/// [`AccessibilityRuntime::hosted_anchor`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccessibilityHostedAnchor {
    /// Nearest snapshot node that is the owner or one of its visual ancestors; `None` is the
    /// host root itself.
    pub parent: Option<AccessibilityId>,
    /// Number of `parent`'s semantic children that precede the owner in traversal order.
    pub index: usize,
}

/// Backend-owned route for coalesced semantic invalidation.
pub trait AccessibilityHost {
    fn request_accessibility_update(&self);
}

/// Per-host Core accessibility state. The snapshot and owner index are replaced as one logical
/// operation; action dispatch copies the weak owner before invoking application code, so callbacks
/// may mutate or remove the target without holding a runtime borrow.
pub struct AccessibilityRuntime {
    snapshot: RefCell<AccessibilitySnapshot>,
    owners: RefCell<HashMap<AccessibilityId, Weak<dyn UIElementExt>>>,
    /// Pre-order position of every participating element visited by the last rebuild, semantic
    /// or transparent. Used only to anchor nested hosted trees.
    order: RefCell<HashMap<AccessibilityId, usize>>,
    root_id: Cell<Option<AccessibilityId>>,
    revision: Cell<u64>,
}

impl AccessibilityRuntime {
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            snapshot: RefCell::new(AccessibilitySnapshot::default()),
            owners: RefCell::new(HashMap::new()),
            order: RefCell::new(HashMap::new()),
            root_id: Cell::new(None),
            revision: Cell::new(0),
        })
    }

    pub fn revision(&self) -> u64 {
        self.revision.get()
    }

    pub fn snapshot(&self) -> AccessibilitySnapshot {
        self.snapshot.borrow().clone()
    }

    pub fn clear(&self) {
        let changed = !self.snapshot.borrow().roots.is_empty() || !self.owners.borrow().is_empty();
        self.snapshot.borrow_mut().roots.clear();
        self.owners.borrow_mut().clear();
        self.order.borrow_mut().clear();
        self.root_id.set(None);
        if changed {
            self.revision.set(self.revision.get().wrapping_add(1));
        }
    }

    pub fn rebuild(&self, root: &Rc<dyn UIElementExt>) -> AccessibilitySnapshot {
        let mut seen = HashSet::new();
        let mut owners = HashMap::new();
        let mut order = HashMap::new();
        let roots = semantic_children(root, &mut seen, &mut owners, &mut order);
        let snapshot = AccessibilitySnapshot { roots };
        let changed = *self.snapshot.borrow() != snapshot;
        *self.snapshot.borrow_mut() = snapshot.clone();
        *self.owners.borrow_mut() = owners;
        *self.order.borrow_mut() = order;
        self.root_id.set(Some(root.accessibility_id()));
        if changed {
            self.revision.set(self.revision.get().wrapping_add(1));
        }
        snapshot
    }

    /// Locates where the semantic content of a nested hosted tree owned by `owner` belongs in
    /// this host's last snapshot: under the nearest snapshot node among `owner` and its visual
    /// ancestors (`None` = the host root), after that node's semantic children that precede
    /// `owner` in traversal order. The nested root itself stays transparent.
    ///
    /// Returns `None` when the last rebuild did not visit `owner` (it is hidden, collapsed,
    /// exiting, under an `Ignore` node, or in another host), or when `owner` is itself a
    /// semantic node whose child behavior is `Ignore`.
    pub fn hosted_anchor(&self, owner: &Rc<dyn UIElementExt>) -> Option<AccessibilityHostedAnchor> {
        let root_id = self.root_id.get()?;
        let owner_order = *self.order.borrow().get(&owner.accessibility_id())?;
        if !belongs_to_root(owner, root_id) {
            return None;
        }
        let parent = {
            let owners = self.owners.borrow();
            let mut current = Some(Rc::clone(owner));
            let mut found = None;
            while let Some(item) = current {
                if owners.contains_key(&item.accessibility_id()) {
                    found = Some(item.accessibility_id());
                    break;
                }
                if item.accessibility_id() == root_id {
                    break;
                }
                current = item.visual_parent();
            }
            found
        };
        let snapshot = self.snapshot.borrow();
        let children = match parent {
            None => &snapshot.roots,
            Some(id) => {
                let node = find_node(&snapshot.roots, id)?;
                if id == owner.accessibility_id()
                    && node.semantics.child_behavior == AccessibilityChildBehavior::Ignore
                {
                    return None;
                }
                &node.children
            }
        };
        let order = self.order.borrow();
        let index = children
            .iter()
            // A node without a position is an owned node, which precedes every element.
            .filter(|child| order.get(&child.id).is_none_or(|&o| o < owner_order))
            .count();
        Some(AccessibilityHostedAnchor { parent, index })
    }

    pub fn dispatch_action(&self, id: AccessibilityId, action: AccessibilityAction) -> bool {
        let owner = self.owners.borrow().get(&id).and_then(Weak::upgrade);
        let Some(owner) = owner else { return false };

        // Revalidate against current participation. A stale platform object must not activate a
        // node that has become hidden, collapsed, inactive, or exiting since the last rebuild.
        if !is_accessible_participant(&owner) {
            return false;
        }
        if !self
            .root_id
            .get()
            .is_some_and(|root_id| belongs_to_root(&owner, root_id))
        {
            return false;
        }
        let Some(semantics) = owner.accessibility_semantics() else {
            return false;
        };
        // A built-in may only be reached through an action it advertises at the platform adapter,
        // while an ordinary `on_accessibility_action` callback is intentionally open-ended: the
        // callback receives the action value itself and is the Core-owned extension point for
        // explicit semantic elements. Disabled nodes remain unsupported in both paths.
        if semantics.state.disabled {
            return false;
        }
        if owner.accessibility_id() != id {
            // An owned node: it must still be provided, and offer this action.
            let offered = owner.__accessibility_owned_nodes().iter().any(|node| {
                node.id == id
                    && !node.semantics.state.disabled
                    && node.semantics.actions.contains(&action.kind())
            });
            return offered && owner.__perform_owned_accessibility_action(id, action);
        }
        if owner.perform_accessibility_action(action.clone()) {
            return true;
        }
        owner.invoke_accessibility_action(action)
    }
}

fn is_accessible_participant(node: &Rc<dyn UIElementExt>) -> bool {
    node.visibility() == crate::layout::Visibility::Visible
        && node.visual_participation() == crate::ui::VisualParticipation::Active
        && !node.accessibility_hidden()
}

fn belongs_to_root(node: &Rc<dyn UIElementExt>, root_id: AccessibilityId) -> bool {
    let mut current = Some(Rc::clone(node));
    while let Some(item) = current {
        if item.accessibility_id() == root_id {
            return true;
        }
        current = item.visual_parent();
    }
    false
}

fn find_node(
    nodes: &[AccessibilitySnapshotNode],
    id: AccessibilityId,
) -> Option<&AccessibilitySnapshotNode> {
    nodes.iter().find_map(|node| {
        if node.id == id {
            Some(node)
        } else {
            find_node(&node.children, id)
        }
    })
}

fn semantic_children(
    node: &Rc<dyn UIElementExt>,
    seen: &mut HashSet<AccessibilityId>,
    owners: &mut HashMap<AccessibilityId, Weak<dyn UIElementExt>>,
    order: &mut HashMap<AccessibilityId, usize>,
) -> Vec<AccessibilitySnapshotNode> {
    if !is_accessible_participant(node) || !seen.insert(node.accessibility_id()) {
        return Vec::new();
    }
    let position = order.len();
    order.insert(node.accessibility_id(), position);

    let semantics = node.accessibility_semantics();
    // A transparent node has no public semantics from which Ignore or Contain could be
    // resolved. Its effective policy is therefore Automatic, which is important for a templated
    // Control: the private template boundary must still be respected while projected content is
    // hoisted through the transparent owner.
    let effective_child_behavior = semantics
        .as_ref()
        .map(|value| value.child_behavior)
        .unwrap_or(AccessibilityChildBehavior::Automatic);
    let child_nodes = match effective_child_behavior {
        AccessibilityChildBehavior::Ignore => Vec::new(),
        AccessibilityChildBehavior::Automatic => node
            .__accessibility_template_children()
            .unwrap_or_else(|| node.visual_children()),
        AccessibilityChildBehavior::Contain => node.visual_children(),
    };
    let semantic_children = child_nodes
        .iter()
        .flat_map(|child| semantic_children(child, seen, owners, order))
        .collect::<Vec<_>>();

    let Some(semantics) = semantics else {
        return semantic_children;
    };

    let id = node.accessibility_id();
    owners.insert(id, Rc::downgrade(node));
    let mut children = Vec::new();
    if effective_child_behavior != AccessibilityChildBehavior::Ignore {
        for mut owned in node.__accessibility_owned_nodes() {
            if !seen.insert(owned.id) {
                continue;
            }
            owners.insert(owned.id, Rc::downgrade(node));
            owned.semantics.state.disabled |= semantics.state.disabled;
            children.push(AccessibilitySnapshotNode {
                id: owned.id,
                semantics: owned.semantics,
                bounds_in_root: owned
                    .bounds
                    .map(|bounds| rect_in_root(node, Some(bounds)))
                    .unwrap_or(Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 0.0,
                        height: 0.0,
                    }),
                children: Vec::new(),
            });
        }
    }
    children.extend(semantic_children);
    vec![AccessibilitySnapshotNode {
        id,
        semantics,
        bounds_in_root: bounds_in_root(node),
        children,
    }]
}

/// Finds logical/projected content inside a Control's private template without depending on the
/// concrete template primitive (`ContentPresenter`, a layout, or a user component). The template
/// root and its presentation chrome have no logical edge back to the Control; projected content
/// retains the owning Control's logical parent edge. Returning that first edge preserves public
/// content while suppressing private template descendants.
pub(crate) fn template_accessibility_children(
    owner: &Rc<dyn UIElementExt>,
    template_root: &Rc<dyn UIElementExt>,
) -> Vec<Rc<dyn UIElementExt>> {
    let owner_id = owner.accessibility_id();
    let mut children = Vec::new();
    let mut seen = HashSet::new();
    collect_template_accessibility_children(template_root, owner_id, &mut seen, &mut children);
    children
}

fn collect_template_accessibility_children(
    node: &Rc<dyn UIElementExt>,
    owner_id: AccessibilityId,
    seen: &mut HashSet<AccessibilityId>,
    children: &mut Vec<Rc<dyn UIElementExt>>,
) {
    // A collapsed, exiting or hidden element excludes its descendants (spec §4), including
    // projected content below it, such as the page of an unselected tab.
    if !is_accessible_participant(node) {
        return;
    }
    let mut logical_parent = node.parent();
    while let Some(parent) = logical_parent {
        if parent.accessibility_id() == owner_id {
            if seen.insert(node.accessibility_id()) {
                children.push(Rc::clone(node));
            }
            return;
        }
        logical_parent = parent.parent();
    }

    for child in node.visual_children() {
        collect_template_accessibility_children(&child, owner_id, seen, children);
    }
}

pub(crate) fn bounds_in_root(node: &Rc<dyn UIElementExt>) -> Rect {
    rect_in_root(node, None)
}

/// The axis-aligned root bounds of `local` (in `node`'s coordinates; `None` = all of `node`).
fn rect_in_root(node: &Rc<dyn UIElementExt>, local: Option<Rect>) -> Rect {
    let mut chain = Vec::new();
    let mut current = Some(Rc::clone(node));
    while let Some(item) = current {
        current = item.visual_parent();
        chain.push(item);
    }
    chain.reverse();

    let mut transform = AffineTransform::IDENTITY;
    let mut size = Size::default();
    for item in chain {
        size = Size {
            width: item.arranged_width().unwrap_or(0.0),
            height: item.arranged_height().unwrap_or(0.0),
        };
        let offset = item.arranged_offset().unwrap_or(Point { x: 0.0, y: 0.0 });
        let layout = AffineTransform::translation(offset.x, offset.y);
        let local = crate::ui::effective_local_presentation_transform(item.as_ref(), size);
        transform = transform.concat(&layout.concat(&local));
    }

    let area = local.unwrap_or(Rect {
        x: 0.0,
        y: 0.0,
        width: size.width,
        height: size.height,
    });
    let (right, bottom) = (area.x + area.width, area.y + area.height);
    let corners = [
        Point {
            x: area.x,
            y: area.y,
        },
        Point {
            x: right,
            y: area.y,
        },
        Point {
            x: area.x,
            y: bottom,
        },
        Point {
            x: right,
            y: bottom,
        },
    ];
    let first = transform.transform_point(corners[0]);
    corners[1..].iter().fold(
        Rect {
            x: first.x,
            y: first.y,
            width: 0.0,
            height: 0.0,
        },
        |bounds, corner| {
            let point = transform.transform_point(*corner);
            bounds.union(Rect {
                x: point.x,
                y: point.y,
                width: 0.0,
                height: 0.0,
            })
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Orientation, Visibility};
    use crate::ui::testsupport::{native, stack};
    use crate::ui::{ContentControl, ContentControlExt, ContentPresenter, ControlExt, TextBlock};

    fn button(label: &str) -> Rc<dyn UIElementExt> {
        let node = native(
            "accessibility-test",
            Size {
                width: 40.0,
                height: 20.0,
            },
        );
        node.set_accessibility_role(AccessibilityRole::Button);
        node.set_accessibility_label(label);
        node
    }

    #[test]
    fn semantic_id_survives_snapshot_rebuild_and_mutation() {
        let node = button("before");
        let runtime = AccessibilityRuntime::new();
        let first = runtime.rebuild(&node);
        let id = first.roots[0].id;

        node.set_accessibility_label("after");
        node.set_accessibility_value("ready");
        let second = runtime.rebuild(&node);

        assert_eq!(id, second.roots[0].id);
        assert_eq!(second.roots[0].semantics.label.as_deref(), Some("after"));
        assert_eq!(second.roots[0].semantics.value.as_deref(), Some("ready"));
    }

    #[test]
    fn transparent_presentation_nodes_hoist_semantic_descendants() {
        let child = button("child");
        let middle = stack(Orientation::Vertical, 0.0, vec![child.clone()]);
        let root = stack(Orientation::Vertical, 0.0, vec![middle]);
        let snapshot = AccessibilityRuntime::new().rebuild(&root);

        assert_eq!(snapshot.roots.len(), 1);
        assert_eq!(snapshot.roots[0].id, child.accessibility_id());
    }

    #[test]
    fn explicit_canvas_semantics_and_child_behavior_are_honored() {
        let parent = button("parent");
        let child = button("child");
        parent.set_accessibility_children(AccessibilityChildBehavior::Ignore);
        parent.as_ui_element().visual_collection.add(child.clone());
        let runtime = AccessibilityRuntime::new();
        let ignored = runtime.rebuild(&parent);
        assert_eq!(ignored.roots[0].children.len(), 0);

        parent.set_accessibility_children(AccessibilityChildBehavior::Contain);
        let contained = runtime.rebuild(&parent);
        assert_eq!(contained.roots[0].children.len(), 1);
        assert_eq!(contained.roots[0].children[0].id, child.accessibility_id());
    }

    #[test]
    fn hidden_and_exiting_subtrees_are_removed_immediately() {
        let child = button("hidden");
        let root = stack(Orientation::Vertical, 0.0, vec![child.clone()]);
        let runtime = AccessibilityRuntime::new();
        assert_eq!(runtime.rebuild(&root).roots.len(), 1);

        child.set_accessibility_hidden(true);
        assert!(runtime.rebuild(&root).roots.is_empty());
        child.set_accessibility_hidden(false);
        assert_eq!(runtime.rebuild(&root).roots.len(), 1);

        child.set_visibility(Visibility::Collapsed);
        assert!(runtime.rebuild(&root).roots.is_empty());
    }

    #[test]
    fn reentrant_action_can_remove_its_owner_without_borrow_panic() {
        let child = button("remove me");
        let root = stack(Orientation::Vertical, 0.0, vec![child.clone()]);
        let weak_child = Rc::downgrade(&child);
        let root_for_callback = root.clone();
        child.set_on_accessibility_action(Box::new(move |_| {
            if let Some(child) = weak_child.upgrade() {
                root_for_callback
                    .as_ui_element()
                    .visual_collection
                    .remove(&child);
            }
        }));
        let runtime = AccessibilityRuntime::new();
        let id = runtime.rebuild(&root).roots[0].id;

        assert!(runtime.dispatch_action(id, AccessibilityAction::Activate));
        assert!(runtime.rebuild(&root).roots.is_empty());
        assert!(!runtime.dispatch_action(id, AccessibilityAction::Activate));
    }

    #[test]
    fn secure_text_semantics_do_not_store_or_debug_plaintext() {
        let node = native(
            "secure",
            Size {
                width: 80.0,
                height: 20.0,
            },
        );
        node.set_accessibility_role(AccessibilityRole::SecureTextInput);
        node.set_accessibility_label("Password");
        let snapshot = AccessibilityRuntime::new().rebuild(&node);
        let debug = format!("{:?}", node.as_ui_element());

        assert!(snapshot.roots[0].semantics.value.is_none());
        assert!(!debug.contains("hunter2"));
    }

    #[test]
    fn automatic_template_traversal_hides_private_chrome_but_keeps_projected_content() {
        let control = ContentControl::new();
        control.set_accessibility_role(AccessibilityRole::Button);
        control.set_accessibility_label("Save");

        let private_text = TextBlock::new();
        private_text.set_accessibility_role(AccessibilityRole::StaticText);
        private_text.set_accessibility_label("Save");
        let private_chrome = stack(Orientation::Vertical, 0.0, vec![private_text]);

        let content = TextBlock::new();
        content.set_accessibility_role(AccessibilityRole::StaticText);
        content.set_accessibility_label("public content");
        control.set_content(content.clone());
        control.__enable_template_presentation();
        let presenter = ContentPresenter::new();
        ContentPresenter::__bind_templated_parent(&presenter, &control);
        let template_root = stack(
            Orientation::Vertical,
            0.0,
            vec![private_chrome, presenter as Rc<dyn UIElementExt>],
        );
        control.__set_template_root(template_root);

        let control_node: Rc<dyn UIElementExt> = control;
        let snapshot = AccessibilityRuntime::new().rebuild(&control_node);

        assert_eq!(snapshot.roots.len(), 1);
        assert_eq!(snapshot.roots[0].semantics.role, AccessibilityRole::Button);
        assert_eq!(snapshot.roots[0].children.len(), 1);
        assert_eq!(snapshot.roots[0].children[0].id, content.accessibility_id());
        assert_eq!(
            snapshot.roots[0].children[0].semantics.label.as_deref(),
            Some("public content")
        );
    }

    #[test]
    fn transparent_templated_control_hides_private_chrome_and_hoists_content() {
        let control = ContentControl::new();

        let private_text = TextBlock::new();
        private_text.set_accessibility_role(AccessibilityRole::StaticText);
        private_text.set_accessibility_label("decorative");
        let private_chrome = stack(Orientation::Vertical, 0.0, vec![private_text]);

        let content = button("Save");
        control.set_content(content.clone());
        control.__enable_template_presentation();
        let presenter = ContentPresenter::new();
        ContentPresenter::__bind_templated_parent(&presenter, &control);
        let template_root = stack(
            Orientation::Vertical,
            0.0,
            vec![private_chrome, presenter as Rc<dyn UIElementExt>],
        );
        control.__set_template_root(template_root);

        let owner: Rc<dyn UIElementExt> = control;
        let snapshot = AccessibilityRuntime::new().rebuild(&owner);

        assert_eq!(snapshot.roots.len(), 1);
        assert_eq!(snapshot.roots[0].id, content.accessibility_id());
        assert_eq!(snapshot.roots[0].semantics.role, AccessibilityRole::Button);
        assert_eq!(snapshot.roots[0].semantics.label.as_deref(), Some("Save"));
    }

    /// Issue #359: projected content reached through the template is still subject to §4, so
    /// content below a collapsed template element (an unselected tab page) is not exposed.
    #[test]
    fn template_traversal_skips_projected_content_under_a_collapsed_template_element() {
        let control = ContentControl::new();
        let content = button("Hidden page");
        control.set_content(content.clone());
        control.__enable_template_presentation();
        let presenter = ContentPresenter::new();
        ContentPresenter::__bind_templated_parent(&presenter, &control);
        let wrapper = stack(
            Orientation::Vertical,
            0.0,
            vec![presenter as Rc<dyn UIElementExt>],
        );
        let template_root = stack(Orientation::Vertical, 0.0, vec![wrapper.clone()]);
        control.__set_template_root(template_root);
        let owner: Rc<dyn UIElementExt> = control;
        let runtime = AccessibilityRuntime::new();

        assert_eq!(
            runtime.rebuild(&owner).roots.len(),
            1,
            "shown content is exposed"
        );

        wrapper.set_visibility(Visibility::Collapsed);
        assert!(
            runtime.rebuild(&owner).roots.is_empty(),
            "content under a collapsed template element is excluded"
        );

        wrapper.set_visibility(Visibility::Visible);
        assert_eq!(
            runtime.rebuild(&owner).roots[0].id,
            content.accessibility_id()
        );

        wrapper.set_accessibility_hidden(true);
        assert!(
            runtime.rebuild(&owner).roots.is_empty(),
            "content under an accessibility-hidden template element is excluded"
        );
        wrapper.set_accessibility_hidden(false);

        wrapper
            .as_ui_element()
            .visual_participation
            .set(crate::ui::VisualParticipation::Exiting);
        assert!(
            runtime.rebuild(&owner).roots.is_empty(),
            "content under an exiting template element is excluded"
        );
    }

    #[test]
    fn rf08_semantic_bounds_follow_the_layout_reflow_presentation() {
        use crate::ui::testsupport::{ReflowFixture, reflow_of};
        let mut fx = ReflowFixture::new(&["a", "b", "c"]);
        let (b, c) = (fx.item(1), fx.item(2));
        crate::ui::with_animation(
            crate::ui::Animation::linear(std::time::Duration::from_millis(100)),
            || assert!(fx.children.remove(&b)),
        );
        fx.relayout();
        assert_eq!(reflow_of(&c).y, 20.0);
        let bounds = bounds_in_root(&c);
        assert_eq!(bounds.y, 40.0, "shown, not target, position");
        assert_eq!(bounds.height, 20.0);
        fx.tick_ms(100);
        fx.relayout();
        assert_eq!(bounds_in_root(&c).y, 20.0);
    }

    struct CountingHost(std::cell::Cell<usize>);

    impl AccessibilityHost for CountingHost {
        fn request_accessibility_update(&self) {
            self.0.set(self.0.get() + 1);
        }
    }

    #[test]
    fn rem07_dead_first_child_does_not_suppress_the_refresh_of_live_reflows() {
        use crate::ui::testsupport::{ReflowFixture, reflow_of, visible_y};
        let mut fx = ReflowFixture::new(&["a", "b", "c", "d"]);
        let (a, b, c, d) = (fx.item(0), fx.item(1), fx.item(2), fx.item(3));
        let host = Rc::new(CountingHost(std::cell::Cell::new(0)));
        fx.root
            .set_accessibility_host(Some(host.clone() as Rc<dyn AccessibilityHost>));
        crate::ui::with_animation(
            crate::ui::Animation::linear(std::time::Duration::from_millis(100)),
            || assert!(fx.children.remove(&a)),
        );
        fx.relayout();
        assert_eq!(fx.host.runtime.layout_reflow_count(), 3);

        // B's reflow target dies; C and D keep reflowing.
        let weak_b = Rc::downgrade(&b);
        assert!(fx.children.remove(&b));
        fx.items.retain(|item| !Rc::ptr_eq(item, &b));
        drop(b);
        assert!(weak_b.upgrade().is_none());

        let before = host.0.get();
        assert!(fx.tick_ms(50));
        assert_eq!(host.0.get(), before + 1, "exactly one refresh for the tick");
        assert!(reflow_of(&c).y > 0.0);
        let bounds = bounds_in_root(&c);
        assert_eq!(
            bounds.y,
            visible_y(&c),
            "semantic bounds use this frame's shown position"
        );
        assert_eq!(bounds_in_root(&d).y, visible_y(&d));
    }

    fn plain_owner() -> Rc<dyn UIElementExt> {
        native(
            "hosted-owner",
            Size {
                width: 40.0,
                height: 20.0,
            },
        )
    }

    #[test]
    fn hosted_anchor_places_nested_content_at_the_owner_position_under_the_root() {
        let (a, owner, b) = (button("a"), plain_owner(), button("b"));
        let root = stack(
            Orientation::Vertical,
            0.0,
            vec![a.clone(), owner.clone(), b.clone()],
        );
        let runtime = AccessibilityRuntime::new();
        assert_eq!(runtime.hosted_anchor(&owner), None, "no rebuild yet");
        runtime.rebuild(&root);
        assert_eq!(
            runtime.hosted_anchor(&owner),
            Some(AccessibilityHostedAnchor {
                parent: None,
                index: 1
            })
        );
    }

    #[test]
    fn hosted_anchor_uses_the_nearest_semantic_ancestor() {
        let (x, owner, y) = (button("x"), plain_owner(), button("y"));
        let inner = stack(Orientation::Vertical, 0.0, vec![owner.clone(), y.clone()]);
        let group = button("group");
        group.as_ui_element().visual_collection.add(x.clone());
        group.as_ui_element().visual_collection.add(inner);
        let root = stack(
            Orientation::Vertical,
            0.0,
            vec![button("first"), group.clone()],
        );
        let runtime = AccessibilityRuntime::new();
        runtime.rebuild(&root);
        assert_eq!(
            runtime.hosted_anchor(&owner),
            Some(AccessibilityHostedAnchor {
                parent: Some(group.accessibility_id()),
                index: 1
            })
        );
    }

    #[test]
    fn hosted_anchor_on_a_semantic_owner_honors_its_child_behavior() {
        let owner = button("owner");
        let root = stack(Orientation::Vertical, 0.0, vec![owner.clone()]);
        let runtime = AccessibilityRuntime::new();
        runtime.rebuild(&root);
        assert_eq!(
            runtime.hosted_anchor(&owner),
            Some(AccessibilityHostedAnchor {
                parent: Some(owner.accessibility_id()),
                index: 0
            })
        );
        owner.set_accessibility_children(AccessibilityChildBehavior::Ignore);
        runtime.rebuild(&root);
        assert_eq!(runtime.hosted_anchor(&owner), None);
    }

    #[test]
    fn hosted_anchor_is_none_for_owners_the_rebuild_did_not_visit() {
        let owner = plain_owner();
        let group = button("group");
        group.as_ui_element().visual_collection.add(owner.clone());
        let root = stack(Orientation::Vertical, 0.0, vec![group.clone()]);
        let runtime = AccessibilityRuntime::new();
        runtime.rebuild(&root);
        assert!(runtime.hosted_anchor(&owner).is_some());

        group.set_accessibility_children(AccessibilityChildBehavior::Ignore);
        runtime.rebuild(&root);
        assert_eq!(runtime.hosted_anchor(&owner), None, "Ignore ancestor");
        group.set_accessibility_children(AccessibilityChildBehavior::Automatic);

        owner.set_visibility(Visibility::Collapsed);
        runtime.rebuild(&root);
        assert_eq!(runtime.hosted_anchor(&owner), None, "collapsed owner");
        owner.set_visibility(Visibility::Visible);

        owner.set_accessibility_hidden(true);
        runtime.rebuild(&root);
        assert_eq!(runtime.hosted_anchor(&owner), None, "hidden owner");
        owner.set_accessibility_hidden(false);

        let foreign = plain_owner();
        let _other_root = stack(Orientation::Vertical, 0.0, vec![foreign.clone()]);
        runtime.rebuild(&root);
        assert!(runtime.hosted_anchor(&owner).is_some());
        assert_eq!(runtime.hosted_anchor(&foreign), None, "other host's owner");

        runtime.clear();
        assert_eq!(runtime.hosted_anchor(&owner), None, "cleared runtime");
    }
}
