//! Synthetic AppKit accessibility projection for a `TreeHost`.
//!
//! The objects in this module are deliberately thin. They retain only a stable Core
//! `AccessibilityId` and a weak host route; all public semantics, geometry, children, and action
//! decisions come from the host's immutable `AccessibilitySnapshot`.

use super::TreeHost;
use elwindui_core::accessibility::{
    AccessibilityAction, AccessibilityHost, AccessibilityHostedAnchor, AccessibilityId,
    AccessibilityRole, AccessibilitySnapshot, AccessibilitySnapshotNode,
};
use elwindui_core::base::{Point, Rect};
use elwindui_core::ui::UIElementExt;
use objc2::rc::{Retained, Weak};
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSAccessibilityElement, NSAccessibilityRole, NSScreen};
use objc2_app_kit::{NSAccessibilityLayoutChangedNotification, NSAccessibilityPostNotification};
use objc2_foundation::{
    NSArray, NSNumber, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSValue,
};
use std::cell::RefCell;
use std::rc::Rc;

pub(crate) struct AppKitAccessibilityHost(pub(crate) Weak<TreeHost>);

impl AccessibilityHost for AppKitAccessibilityHost {
    fn request_accessibility_update(&self) {
        if let Some(host) = self.0.load() {
            host.rebuild_accessibility();
        }
    }
}

pub(crate) struct SyntheticAccessibilityElementIvars {
    pub(crate) id: AccessibilityId,
    pub(crate) host: Weak<TreeHost>,
}

define_class!(
    #[unsafe(super(NSAccessibilityElement))]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = SyntheticAccessibilityElementIvars]
    pub(crate) struct SyntheticAccessibilityElement;

    unsafe impl NSObjectProtocol for SyntheticAccessibilityElement {}

    impl SyntheticAccessibilityElement {
        #[unsafe(method_id(accessibilityChildren))]
        fn accessibility_children(&self) -> Option<Retained<NSArray>> {
            self.ivars()
                .host
                .load()
                .and_then(|host| children_for_host(&host, Some(self.ivars().id)))
        }

        #[unsafe(method_id(accessibilityVisibleChildren))]
        fn accessibility_visible_children(&self) -> Option<Retained<NSArray>> {
            self.ivars()
                .host
                .load()
                .and_then(|host| children_for_host(&host, Some(self.ivars().id)))
        }

        /// The tabs of a tab group, apart from the other children it has.
        #[unsafe(method_id(accessibilityTabs))]
        fn accessibility_tabs(&self) -> Option<Retained<NSArray>> {
            tab_elements(self, false).map(|tabs| NSArray::from_retained_slice(&tabs))
        }

        #[unsafe(method(accessibilityFrame))]
        fn accessibility_frame(&self) -> NSRect {
            self.ivars()
                .host
                .load()
                .map(|host| host.accessibility_frame_for(self.ivars().id))
                .unwrap_or_default()
        }

        #[unsafe(method_id(accessibilityParent))]
        fn accessibility_parent(&self) -> Option<Retained<AnyObject>> {
            self.ivars()
                .host
                .load()
                .and_then(|host| host.accessibility_parent_for(self.ivars().id))
        }

        #[unsafe(method(isAccessibilityFocused))]
        fn is_accessibility_focused(&self) -> bool {
            current_node(self)
                .is_some_and(|node| node.semantics.state.focused)
        }

        #[unsafe(method_id(accessibilityIdentifier))]
        fn accessibility_identifier(&self) -> Retained<NSString> {
            current_node(self)
                .and_then(|node| node.semantics.identifier.clone())
                .map(|value| NSString::from_str(&value))
                .unwrap_or_else(|| NSString::from_str(&self.ivars().id.raw().to_string()))
        }

        #[unsafe(method_id(accessibilityRole))]
        fn accessibility_role(&self) -> Option<Retained<NSAccessibilityRole>> {
            match current_node(self) {
                Some(node) => Some(NSString::from_str(role_name(node.semantics.role))),
                None => None,
            }
        }

        #[unsafe(method_id(accessibilitySubrole))]
        fn accessibility_subrole(&self) -> Option<Retained<NSString>> {
            current_node(self)
                .and_then(|node| subrole_name(node.semantics.role))
                .map(NSString::from_str)
        }

        #[unsafe(method_id(accessibilityLabel))]
        fn accessibility_label(&self) -> Option<Retained<NSString>> {
            current_node(self).and_then(|node| node.semantics.label.clone().map(|value| NSString::from_str(&value)))
        }

        #[unsafe(method_id(accessibilityHelp))]
        fn accessibility_help(&self) -> Option<Retained<NSString>> {
            current_node(self).and_then(|node| node.semantics.hint.clone().map(|value| NSString::from_str(&value)))
        }

        #[unsafe(method_id(accessibilityValue))]
        fn accessibility_value(&self) -> Option<Retained<AnyObject>> {
            match current_node(self) {
                Some(node) => {
                    if let Some(range) = node.semantics.state.value_range {
                        Some(number_as_any(NSNumber::new_f64(range.value)))
                    } else if let Some(checked) = node.semantics.state.checked {
                        let value = match checked {
                            elwindui_core::accessibility::AccessibilityCheckState::Off => 0.0,
                            elwindui_core::accessibility::AccessibilityCheckState::On => 1.0,
                            elwindui_core::accessibility::AccessibilityCheckState::Mixed => 2.0,
                        };
                        Some(number_as_any(NSNumber::new_f64(value)))
                    } else if node.semantics.role == AccessibilityRole::Tab {
                        // Like an AppKit tab button: 1 for the shown tab, 0 otherwise.
                        let selected = node.semantics.state.selected == Some(true);
                        Some(number_as_any(NSNumber::new_f64(if selected { 1.0 } else { 0.0 })))
                    } else if node.semantics.role == AccessibilityRole::TabList {
                        // Like an AppKit tab group: the shown tab.
                        tab_elements(self, true).and_then(|tabs| tabs.into_iter().next())
                    } else {
                        node.semantics.value.clone().map(string_as_any)
                    }
                }
                None => None,
            }
        }

        #[unsafe(method_id(accessibilityMinValue))]
        fn accessibility_min_value(&self) -> Option<Retained<AnyObject>> {
            current_node(self)
                .and_then(|node| node.semantics.state.value_range)
                .map(|range| number_as_any(NSNumber::new_f64(range.min)))
        }

        #[unsafe(method_id(accessibilityMaxValue))]
        fn accessibility_max_value(&self) -> Option<Retained<AnyObject>> {
            current_node(self)
                .and_then(|node| node.semantics.state.value_range)
                .map(|range| number_as_any(NSNumber::new_f64(range.max)))
        }

        #[unsafe(method_id(accessibilityValueIncrement))]
        fn accessibility_value_increment(&self) -> Option<Retained<AnyObject>> {
            current_node(self)
                .and_then(|node| node.semantics.state.value_range)
                .and_then(|range| range.step)
                .map(|step| number_as_any(NSNumber::new_f64(step)))
        }

        #[unsafe(method(isAccessibilityEnabled))]
        fn is_accessibility_enabled(&self) -> bool {
            current_node(self).is_some_and(|node| !node.semantics.state.disabled)
        }

        #[unsafe(method(isAccessibilitySelected))]
        fn is_accessibility_selected(&self) -> bool {
            current_node(self).is_some_and(|node| {
                node.semantics.role == AccessibilityRole::ListItem
                    && node.semantics.state.selected == Some(true)
            })
        }

        #[unsafe(method(setAccessibilityFocused:))]
        fn set_accessibility_focused(&self, focused: bool) {
            if focused {
                if let Some(host) = self.ivars().host.load() {
                    host.ivars()
                        .accessibility_runtime
                        .dispatch_action(self.ivars().id, AccessibilityAction::Focus);
                }
            }
        }

        #[unsafe(method(accessibilityPerformPress))]
        fn accessibility_perform_press(&self) -> bool {
            self.dispatch(AccessibilityAction::Activate)
        }

        #[unsafe(method(accessibilityPerformIncrement))]
        fn accessibility_perform_increment(&self) -> bool {
            self.dispatch(AccessibilityAction::Increment)
        }

        #[unsafe(method(accessibilityPerformDecrement))]
        fn accessibility_perform_decrement(&self) -> bool {
            self.dispatch(AccessibilityAction::Decrement)
        }

        #[unsafe(method(setAccessibilityValue:))]
        fn set_accessibility_value(&self, value: Option<&AnyObject>) {
            let Some(host) = self.ivars().host.load() else { return };
            let Some(value) = value else { return };
            if let Some(number) = value.downcast_ref::<NSNumber>() {
                host.ivars().accessibility_runtime.dispatch_action(
                    self.ivars().id,
                    AccessibilityAction::SetValue(number.as_f64()),
                );
            } else if let Some(string) = value.downcast_ref::<NSString>() {
                host.ivars().accessibility_runtime.dispatch_action(
                    self.ivars().id,
                    AccessibilityAction::SetText(string.to_string()),
                );
            }
        }
    }
);

impl SyntheticAccessibilityElement {
    pub(crate) fn new(id: AccessibilityId, host: Weak<TreeHost>) -> Retained<Self> {
        let this = <Self as MainThreadOnly>::alloc(super::mtm())
            .set_ivars(SyntheticAccessibilityElementIvars { id, host });
        unsafe { msg_send![super(this), init] }
    }

    fn dispatch(&self, action: AccessibilityAction) -> bool {
        self.ivars().host.load().is_some_and(|host| {
            host.ivars()
                .accessibility_runtime
                .dispatch_action(self.ivars().id, action)
        })
    }
}

fn number_as_any(number: Retained<NSNumber>) -> Retained<AnyObject> {
    let number: Retained<NSValue> = Retained::into_super(number);
    let number: Retained<NSObject> = Retained::into_super(number);
    Retained::into_super(number)
}

fn string_as_any(value: String) -> Retained<AnyObject> {
    let value: Retained<NSString> = NSString::from_str(&value);
    let value: Retained<NSObject> = Retained::into_super(value);
    Retained::into_super(value)
}

fn element_as_any(element: Retained<SyntheticAccessibilityElement>) -> Retained<AnyObject> {
    let element: Retained<NSAccessibilityElement> = Retained::into_super(element);
    let element: Retained<NSObject> = Retained::into_super(element);
    Retained::into_super(element)
}

fn current_node(element: &SyntheticAccessibilityElement) -> Option<AccessibilitySnapshotNode> {
    let host = element.ivars().host.load()?;
    let snapshot = host.ivars().accessibility_runtime.snapshot();
    find_node(&snapshot, element.ivars().id).cloned()
}

/// The tabs of a tab list, or only the shown one; `None` for any other element.
fn tab_elements(
    list: &SyntheticAccessibilityElement,
    selected_only: bool,
) -> Option<Vec<Retained<AnyObject>>> {
    let host = list.ivars().host.load()?;
    let node = current_node(list)?;
    (node.semantics.role == AccessibilityRole::TabList).then(|| {
        node.children
            .iter()
            .filter(|child| child.semantics.role == AccessibilityRole::Tab)
            .filter(|child| !selected_only || child.semantics.state.selected == Some(true))
            .map(|child| element_as_any(host.accessibility_element_for(child.id)))
            .collect()
    })
}

fn subrole_name(role: AccessibilityRole) -> Option<&'static str> {
    (role == AccessibilityRole::Tab).then_some("AXTabButton")
}

fn role_name(role: AccessibilityRole) -> &'static str {
    match role {
        AccessibilityRole::Button => "AXButton",
        AccessibilityRole::StaticText => "AXStaticText",
        AccessibilityRole::TextInput | AccessibilityRole::SecureTextInput => "AXTextField",
        AccessibilityRole::CheckBox => "AXCheckBox",
        AccessibilityRole::RadioButton => "AXRadioButton",
        AccessibilityRole::Switch => "AXSwitch",
        AccessibilityRole::Slider => "AXSlider",
        AccessibilityRole::ComboBox => "AXComboBox",
        AccessibilityRole::Group => "AXGroup",
        AccessibilityRole::TabList => "AXTabGroup",
        // AppKit's own tab buttons are radio buttons with the AXTabButton subrole (Issue #359).
        AccessibilityRole::Tab => "AXRadioButton",
        AccessibilityRole::List => "AXList",
        // macOS has no list-item role; the items of an AXList are groups with AXSelected.
        AccessibilityRole::ListItem => "AXGroup",
    }
}

fn find_node<'a>(
    snapshot: &'a AccessibilitySnapshot,
    id: AccessibilityId,
) -> Option<&'a AccessibilitySnapshotNode> {
    snapshot
        .roots
        .iter()
        .find_map(|node| find_node_in(node, id))
}

fn find_node_in<'a>(
    node: &'a AccessibilitySnapshotNode,
    id: AccessibilityId,
) -> Option<&'a AccessibilitySnapshotNode> {
    if node.id == id {
        return Some(node);
    }
    node.children
        .iter()
        .find_map(|child| find_node_in(child, id))
}

fn child_ids(
    snapshot: &AccessibilitySnapshot,
    parent: Option<AccessibilityId>,
) -> Vec<AccessibilityId> {
    match parent {
        None => snapshot.roots.iter().map(|node| node.id).collect(),
        Some(id) => find_node(snapshot, id)
            .map(|node| node.children.iter().map(|child| child.id).collect())
            .unwrap_or_default(),
    }
}

thread_local! {
    /// Every `TreeHost` on this UI thread, so an owning host can find the nested hosted trees
    /// anchored in it and a nested host can notify the host that owns it (Issue #330). Weak only.
    static LIVE_HOSTS: RefCell<Vec<Weak<TreeHost>>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn register_host(host: &Retained<TreeHost>) {
    LIVE_HOSTS.with(|hosts| hosts.borrow_mut().push(Weak::from_retained(host)));
}

/// The live hosts, pruning released ones. The registry borrow ends before any host is queried.
fn live_hosts() -> Vec<Retained<TreeHost>> {
    LIVE_HOSTS.with(|hosts| {
        let mut live = Vec::new();
        hosts.borrow_mut().retain(|host| match host.load() {
            Some(host) => {
                live.push(host);
                true
            }
            None => false,
        });
        live
    })
}

/// Every active nested host whose owner anchors in `host`, with that anchor, in registration
/// order. `host` itself is never included.
fn anchored_nested_hosts(host: &TreeHost) -> Vec<(AccessibilityHostedAnchor, Retained<TreeHost>)> {
    live_hosts()
        .into_iter()
        .filter(|nested| !std::ptr::eq::<TreeHost>(&**nested, host))
        .filter_map(|nested| {
            let owner = nested.nested_owner()?;
            let anchor = host.ivars().accessibility_runtime.hosted_anchor(&owner)?;
            Some((anchor, nested))
        })
        .collect()
}

/// Posts a layout change on every host (other than `nested`) whose tree anchors `owner`.
fn notify_hosts_anchoring(nested: &TreeHost, owner: &Rc<dyn UIElementExt>) {
    for host in live_hosts() {
        if std::ptr::eq::<TreeHost>(&*host, nested) {
            continue;
        }
        if host
            .ivars()
            .accessibility_runtime
            .hosted_anchor(owner)
            .is_some()
        {
            unsafe {
                NSAccessibilityPostNotification(
                    &*host as &AnyObject,
                    NSAccessibilityLayoutChangedNotification,
                );
            }
        }
    }
}

/// Lets the host `nested` is spliced into re-enumerate after `nested` changed.
pub(crate) fn notify_owning_hosts(nested: &TreeHost) {
    let owner = nested
        .ivars()
        .hosted_owner
        .borrow()
        .as_ref()
        .and_then(std::rc::Weak::upgrade);
    if let Some(owner) = owner {
        notify_hosts_anchoring(nested, &owner);
    }
}

/// The public children of `parent` (`None` = the host root): this host's own semantic children,
/// with the root children of every active nested host anchored under `parent` spliced in at the
/// anchor's position. A nested root is transparent, so its nested-in-nested hosts expand too.
fn child_objects(host: &TreeHost, parent: Option<AccessibilityId>) -> Vec<Retained<AnyObject>> {
    let snapshot = host.ivars().accessibility_runtime.snapshot();
    let ids = child_ids(&snapshot, parent);
    let mut nested: Vec<(usize, Retained<TreeHost>)> = anchored_nested_hosts(host)
        .into_iter()
        .filter(|(anchor, _)| anchor.parent == parent)
        .map(|(anchor, nested)| (anchor.index, nested))
        .collect();
    // Stable: nested hosts sharing an index keep registration order.
    nested.sort_by_key(|(index, _)| *index);
    let mut nested = nested.into_iter().peekable();
    let mut children = Vec::new();
    for (position, id) in ids.into_iter().enumerate() {
        while let Some((_, nested_host)) = nested.next_if(|(index, _)| *index <= position) {
            children.extend(child_objects(&nested_host, None));
        }
        children.push(element_as_any(host.accessibility_element_for(id)));
    }
    for (_, nested_host) in nested {
        children.extend(child_objects(&nested_host, None));
    }
    children
}

pub(crate) fn children_for_host(
    host: &TreeHost,
    parent: Option<AccessibilityId>,
) -> Option<Retained<NSArray>> {
    Some(NSArray::from_retained_slice(&child_objects(host, parent)))
}

pub(crate) fn hit_test_host(host: &TreeHost, point: NSPoint) -> Option<Retained<AnyObject>> {
    // Nested content is drawn inside its owner, in front of it — but only where the nested host
    // is actually visible: ScrollView content scrolled out of the viewport must not claim points
    // over the owning host's other elements.
    for (_, nested) in anchored_nested_hosts(host) {
        if !nested.visibly_contains_screen_point(point) {
            continue;
        }
        if let Some(hit) = hit_test_host(&nested, point) {
            return Some(hit);
        }
    }
    let primary_height = NSScreen::screens(super::mtm())
        .firstObject()
        .or_else(|| NSScreen::mainScreen(super::mtm()))
        .map(|screen| screen.frame().size.height)?;
    let root_point =
        host.screen_to_root_point(super::appkit_screen_to_core(point, primary_height))?;
    let snapshot = host.ivars().accessibility_runtime.snapshot();
    let id = hit_test_snapshot(&snapshot, root_point)?;
    Some(element_as_any(host.accessibility_element_for(id)))
}

fn hit_test_snapshot(snapshot: &AccessibilitySnapshot, point: Point) -> Option<AccessibilityId> {
    fn visit(node: &AccessibilitySnapshotNode, point: Point) -> Option<AccessibilityId> {
        if !contains(node.bounds_in_root, point) {
            return None;
        }
        node.children
            .iter()
            .rev()
            .find_map(|child| visit(child, point))
            .or(Some(node.id))
    }
    snapshot
        .roots
        .iter()
        .rev()
        .find_map(|node| visit(node, point))
}

fn contains(rect: Rect, point: Point) -> bool {
    point.x >= rect.x
        && point.x <= rect.x + rect.width
        && point.y >= rect.y
        && point.y <= rect.y + rect.height
}

#[cfg(test)]
mod tests {
    use super::*;
    use elwindui_core::accessibility::{AccessibilitySemantics, AccessibilityState};

    fn node(id: u64, role: AccessibilityRole, bounds: Rect) -> AccessibilitySnapshotNode {
        AccessibilitySnapshotNode {
            id: AccessibilityId::from_raw(id),
            semantics: AccessibilitySemantics {
                role,
                label: None,
                value: None,
                hint: None,
                identifier: None,
                state: AccessibilityState::default(),
                child_behavior: elwindui_core::accessibility::AccessibilityChildBehavior::Automatic,
                actions: Vec::new(),
            },
            bounds_in_root: bounds,
            children: Vec::new(),
        }
    }

    #[test]
    fn role_mapping_uses_synthetic_ax_roles() {
        assert_eq!(role_name(AccessibilityRole::Button), "AXButton");
        assert_eq!(role_name(AccessibilityRole::SecureTextInput), "AXTextField");
        assert_eq!(role_name(AccessibilityRole::Slider), "AXSlider");
        assert_eq!(role_name(AccessibilityRole::TabList), "AXTabGroup");
        assert_eq!(role_name(AccessibilityRole::Tab), "AXRadioButton");
        assert_eq!(subrole_name(AccessibilityRole::Tab), Some("AXTabButton"));
        assert_eq!(subrole_name(AccessibilityRole::RadioButton), None);
        assert_eq!(role_name(AccessibilityRole::List), "AXList");
        assert_eq!(role_name(AccessibilityRole::ListItem), "AXGroup");
    }

    #[test]
    fn hit_testing_prefers_deepest_semantic_child_in_navigation_order() {
        let mut parent = node(
            1,
            AccessibilityRole::Group,
            Rect {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 100.0,
            },
        );
        parent.children.push(node(
            2,
            AccessibilityRole::Button,
            Rect {
                x: 10.0,
                y: 10.0,
                width: 20.0,
                height: 20.0,
            },
        ));
        let snapshot = AccessibilitySnapshot {
            roots: vec![parent],
        };
        assert_eq!(
            hit_test_snapshot(&snapshot, Point { x: 15.0, y: 15.0 }),
            Some(AccessibilityId::from_raw(2))
        );
        assert_eq!(
            hit_test_snapshot(&snapshot, Point { x: 80.0, y: 80.0 }),
            Some(AccessibilityId::from_raw(1))
        );
    }
}

impl TreeHost {
    pub(crate) fn accessibility_element_for(
        &self,
        id: AccessibilityId,
    ) -> Retained<SyntheticAccessibilityElement> {
        if let Some(element) = self.ivars().accessibility_elements.borrow().get(&id) {
            return element.clone();
        }
        let element =
            SyntheticAccessibilityElement::new(id, self.ivars().weak_self.borrow().clone());
        self.ivars()
            .accessibility_elements
            .borrow_mut()
            .insert(id, element.clone());
        element
    }

    /// The public AX object for focus held by the native view of Core owner `owner_id` (Issue
    /// #387). A native island is never a public accessibility element, so AX focus reports the
    /// owner element's synthetic node, which carries its Core identifier, role and value. If the
    /// owner has no node in the current snapshot, it reports this host, never the hidden native
    /// view. Only reads: the render-tree borrow ends before any other call.
    pub(crate) fn accessibility_focus_for_native_owner(
        &self,
        owner_id: u64,
    ) -> Retained<AnyObject> {
        let owner = self
            .ivars()
            .render_tree
            .borrow()
            .as_ref()
            .and_then(|rt| elwindui_core::focus::resolve_native_focus_target(rt, owner_id));
        let id = owner.map(|owner| owner.accessibility_id()).filter(|id| {
            let snapshot = self.ivars().accessibility_runtime.snapshot();
            find_node(&snapshot, *id).is_some()
        });
        match id {
            Some(id) => element_as_any(self.accessibility_element_for(id)),
            None => {
                let host_view: Retained<objc2_app_kit::NSView> =
                    Retained::into_super(objc2::Message::retain(self));
                let host_view: Retained<objc2_app_kit::NSResponder> =
                    Retained::into_super(host_view);
                let host_view: Retained<NSObject> = Retained::into_super(host_view);
                Retained::into_super(host_view)
            }
        }
    }

    pub(crate) fn accessibility_parent_for(
        &self,
        id: AccessibilityId,
    ) -> Option<Retained<AnyObject>> {
        let snapshot = self.ivars().accessibility_runtime.snapshot();
        if snapshot.roots.iter().any(|node| node.id == id) {
            return self.root_level_parent();
        }
        let parent = find_parent(&snapshot, id)?;
        Some(element_as_any(self.accessibility_element_for(parent)))
    }

    /// The public parent of this host's root-level nodes: for a spliced nested host, its anchor
    /// node in the owning host (or, at that host's root, that host's own root-level parent);
    /// otherwise this host view itself.
    fn root_level_parent(&self) -> Option<Retained<AnyObject>> {
        if let Some(owner) = self.nested_owner() {
            for host in live_hosts() {
                if std::ptr::eq::<TreeHost>(&*host, self) {
                    continue;
                }
                let anchor = host.ivars().accessibility_runtime.hosted_anchor(&owner);
                if let Some(anchor) = anchor {
                    return match anchor.parent {
                        Some(parent) => {
                            Some(element_as_any(host.accessibility_element_for(parent)))
                        }
                        None => host.root_level_parent(),
                    };
                }
            }
        }
        let host_view = self.ivars().weak_self.borrow().load()?;
        let host_view: Retained<objc2_app_kit::NSView> = Retained::into_super(host_view);
        let host_view: Retained<objc2_app_kit::NSResponder> = Retained::into_super(host_view);
        let host_view: Retained<NSObject> = Retained::into_super(host_view);
        Some(Retained::into_super(host_view))
    }

    /// Records (or clears) the control owning this nested host, links its tree into that
    /// control's window for focus (Issue #342), then lets the hosts that anchor the previous and
    /// the new owner re-enumerate (Issue #330).
    pub(crate) fn set_hosted_owner(&self, owner: Option<&Rc<dyn UIElementExt>>) {
        let previous = self
            .ivars()
            .hosted_owner
            .replace(owner.map(Rc::downgrade))
            .and_then(|owner| owner.upgrade());
        let tree = self.ivars().tree.borrow().clone();
        if let Some(tree) = tree {
            if let Some(previous) = &previous {
                elwindui_core::ui::unlink_hosted_content(&tree, previous);
            }
            if let Some(owner) = owner {
                elwindui_core::ui::link_hosted_content(&tree, owner);
            }
        }
        if let Some(previous) = previous {
            notify_hosts_anchoring(self, &previous);
        }
        notify_owning_hosts(self);
    }

    /// Whether the AppKit screen `point` lies in the part of this view not clipped by its
    /// ancestors (`visibleRect`, which excludes content scrolled out of an `NSClipView`).
    fn visibly_contains_screen_point(&self, point: NSPoint) -> bool {
        let Some(window) = self.window() else {
            return false;
        };
        let in_window = window.convertPointFromScreen(point);
        let local = self.convertPoint_fromView(in_window, None);
        let visible = self.visibleRect();
        local.x >= visible.origin.x
            && local.x < visible.origin.x + visible.size.width
            && local.y >= visible.origin.y
            && local.y < visible.origin.y + visible.size.height
    }

    /// The owner of this host while it is an active nested hosted tree.
    fn nested_owner(&self) -> Option<Rc<dyn UIElementExt>> {
        if !self.ivars().active.get() {
            return None;
        }
        self.hosted_owner()
    }

    /// The control owning this nested host, active or not.
    pub(crate) fn hosted_owner(&self) -> Option<Rc<dyn UIElementExt>> {
        self.ivars()
            .hosted_owner
            .borrow()
            .as_ref()
            .and_then(std::rc::Weak::upgrade)
    }

    pub(crate) fn accessibility_frame_for(&self, id: AccessibilityId) -> NSRect {
        let snapshot = self.ivars().accessibility_runtime.snapshot();
        let Some(node) = find_node(&snapshot, id) else {
            return NSRect::default();
        };
        let Some(primary_height) = NSScreen::screens(super::mtm())
            .firstObject()
            .or_else(|| NSScreen::mainScreen(super::mtm()))
            .map(|screen| screen.frame().size.height)
        else {
            return NSRect::default();
        };
        let bounds = node.bounds_in_root;
        let corners = [
            Point {
                x: bounds.x,
                y: bounds.y,
            },
            Point {
                x: bounds.x + bounds.width,
                y: bounds.y,
            },
            Point {
                x: bounds.x,
                y: bounds.y + bounds.height,
            },
            Point {
                x: bounds.x + bounds.width,
                y: bounds.y + bounds.height,
            },
        ];
        let points = corners
            .into_iter()
            .filter_map(|point| self.root_to_screen_point(point))
            .map(|point| super::core_screen_to_appkit(point, primary_height))
            .collect::<Vec<_>>();
        if points.len() != 4 {
            return NSRect::default();
        }
        let min_x = points
            .iter()
            .map(|point| point.x)
            .fold(f64::INFINITY, f64::min);
        let max_x = points
            .iter()
            .map(|point| point.x)
            .fold(f64::NEG_INFINITY, f64::max);
        let min_y = points
            .iter()
            .map(|point| point.y)
            .fold(f64::INFINITY, f64::min);
        let max_y = points
            .iter()
            .map(|point| point.y)
            .fold(f64::NEG_INFINITY, f64::max);
        NSRect::new(
            NSPoint::new(min_x, min_y),
            NSSize::new(max_x - min_x, max_y - min_y),
        )
    }
}

fn find_parent(snapshot: &AccessibilitySnapshot, id: AccessibilityId) -> Option<AccessibilityId> {
    fn visit(node: &AccessibilitySnapshotNode, id: AccessibilityId) -> Option<AccessibilityId> {
        if node.children.iter().any(|child| child.id == id) {
            return Some(node.id);
        }
        node.children.iter().find_map(|child| visit(child, id))
    }
    snapshot.roots.iter().find_map(|node| visit(node, id))
}
