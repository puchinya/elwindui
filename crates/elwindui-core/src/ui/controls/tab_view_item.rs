//! `elwindui::ui::TabViewItem` — one tab of a `TabView`.

use super::*;

/// `elwindui::ui::TabViewItem`, one tab of a [`TabView`]: a header and the tab's content subtree.
/// Native tabs have no close affordance (Issue #334). Declared once here as a Core-owned
/// Component (Issue #313, `native_peer_design.md` §7c).
///
/// No `inherits`: like `Window`, a `TabViewItem` is never itself embedded as a `UIElement` node.
/// The owning `TabView`'s peer hosts the content in that tab's nested content host. A header
/// change on an item that is already displayed is forwarded to the owning `TabView`.
#[elwindui_macros::component(sealed)]
#[prop(header: String)]
#[content(content)]
#[prop(content: std::rc::Rc<dyn crate::ui::UIElementExt>)]
pub struct TabViewItem {
    header: RefCell<String>,
    content: RefCell<Option<Rc<dyn UIElementExt>>>,
    /// Installed by the owning `TabView`; captures only a `Weak` to it.
    on_changed: RefCell<Option<Rc<dyn Fn()>>>,
    /// The `TabView` this tab belongs to (Issue #323 single-parent lease).
    owner: crate::ui::collections::ParentLease<dyn UIElementExt>,
    /// Identity of this tab in the semantic tree, where the owning `TabView` exposes it.
    accessibility_id: crate::accessibility::AccessibilityId,
}

#[elwindui_macros::component]
impl TabViewItem {
    fn set_header(&self, header: &str) {
        let this = self.as_ui_element();
        if *this.header.borrow() == header {
            return;
        }
        *this.header.borrow_mut() = header.to_string();
        this.notify_changed();
    }

    fn set_content(&self, content: Rc<dyn UIElementExt>) {
        *self.as_ui_element().content.borrow_mut() = Some(content);
    }

    fn construct() -> Self {
        Self {
            header: RefCell::new(String::new()),
            content: RefCell::new(None),
            on_changed: RefCell::new(None),
            owner: crate::ui::collections::ParentLease::new(),
            accessibility_id: crate::accessibility::AccessibilityId::new(),
        }
    }
}

impl TabViewItem {
    /// The tab header.
    pub fn header(&self) -> String {
        self.header.borrow().clone()
    }

    /// The tab's content subtree, if any.
    pub fn content(&self) -> Option<Rc<dyn UIElementExt>> {
        self.content.borrow().clone()
    }

    /// The single-parent lease the owning `TabView` checks, claims and releases.
    pub(crate) fn tab_view_lease(&self) -> &crate::ui::collections::ParentLease<dyn UIElementExt> {
        &self.owner
    }

    pub(crate) fn accessibility_id(&self) -> crate::accessibility::AccessibilityId {
        self.accessibility_id
    }

    pub(crate) fn set_change_listener(&self, listener: Option<Rc<dyn Fn()>>) {
        *self.on_changed.borrow_mut() = listener;
    }

    fn notify_changed(&self) {
        let listener = self.on_changed.borrow().clone();
        if let Some(listener) = listener {
            listener();
        }
    }
}
