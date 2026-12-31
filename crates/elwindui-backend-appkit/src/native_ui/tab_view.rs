//! The AppKit peer behind `elwindui::ui::TabView` (a Core-owned Component, Issue #313).
//!
//! The tabs are a standard `NSTabView` (`crate::inner::InnerTabView`, Issue #334): page switching
//! only, with the OS appearance and no add/close affordance. Each displayed tab owns a native
//! `NSTabViewItem` and a persistent content host; selecting a tab shows its host and hides the
//! previous one without touching either one's content. Core owns the item list, the selected
//! index and the selection policy; this peer owns the native items, the hosts and which host is
//! visible. Native self-selection during structural and programmatic changes is vetoed, so only a
//! user selection is reported. Reorder, content-host retention and removal are verified on macOS
//! by the `native_peer_runtime` example.

use super::control::HandlePeer;
use crate::host::TreeHost;
use crate::inner::InnerTabView;
use elwindui_core::base::{Rect, Size};
use elwindui_core::graphics::{Brush, CascadedTextStyle};
use elwindui_core::ui::native::{NativePeer, TabViewPeer};
use elwindui_core::ui::{TabViewItemExt, UIElementExt};
use objc2::rc::Retained;
use objc2_app_kit::NSTabViewItem;
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

type Slot<T> = RefCell<Option<Rc<dyn Fn(T)>>>;

/// Calls the slot's callback without holding the slot borrowed during the call.
fn invoke<T>(slot: &Slot<T>, value: T) {
    let callback = slot.borrow().clone();
    if let Some(callback) = callback {
        callback(value);
    }
}

/// [`TabViewPeer`] over the native tab view and its content container.
pub(crate) struct AppKitTabViewPeer {
    base: HandlePeer,
    state: Rc<TabViewState>,
}

struct TabViewState {
    inner: InnerTabView,
    /// The latest item list Core pushed.
    items: RefCell<Vec<Rc<dyn TabViewItemExt>>>,
    generation: Cell<u64>,
    rebuilding: Cell<bool>,
    /// Pointer identities of the displayed tabs, in display order, parallel to `tabs`.
    displayed: RefCell<Vec<usize>>,
    /// The native item and persistent content host of each displayed tab, in display order.
    tabs: RefCell<Vec<(Retained<NSTabViewItem>, Retained<TreeHost>)>>,
    /// The key whose host is currently visible.
    visible: Cell<Option<usize>>,
    selected_index: Cell<usize>,
    /// The Core `TabView` the page hosts are nested hosted trees of (Issue #330). Weak only.
    owner: RefCell<Option<Weak<dyn UIElementExt>>>,
    on_select: Slot<usize>,
}

fn item_key(item: &Rc<dyn TabViewItemExt>) -> usize {
    Rc::as_ptr(item) as *const () as usize
}

impl AppKitTabViewPeer {
    pub(crate) fn new() -> Self {
        let inner = InnerTabView::new();
        let base = HandlePeer::new(inner.handle());
        let state = Rc::new(TabViewState {
            inner,
            items: RefCell::new(Vec::new()),
            generation: Cell::new(0),
            rebuilding: Cell::new(false),
            displayed: RefCell::new(Vec::new()),
            tabs: RefCell::new(Vec::new()),
            visible: Cell::new(None),
            selected_index: Cell::new(0),
            owner: RefCell::new(None),
            on_select: RefCell::new(None),
        });
        let weak = Rc::downgrade(&state);
        state
            .inner
            .set_on_user_select(Some(Rc::new(move |position: usize| {
                let state: Option<Rc<TabViewState>> = weak.upgrade();
                if let Some(state) = state {
                    state.user_select(position);
                }
            })));
        Self { base, state }
    }
}

impl TabViewState {
    fn index_of(&self, key: usize) -> Option<usize> {
        self.items
            .borrow()
            .iter()
            .position(|item| item_key(item) == key)
    }

    /// A user selection of the native tab at display `position`: Core stores it, has this peer
    /// show its page through `set_selected_index`, then notifies.
    /// Native selections raised by this peer's own changes never get here (they are vetoed).
    fn user_select(&self, position: usize) {
        if self.rebuilding.get() {
            return;
        }
        let key = self.displayed.borrow().get(position).copied();
        let Some(index) = key.and_then(|key| self.index_of(key)) else {
            return;
        };
        invoke(&self.on_select, index);
    }

    fn rebuild(self: &Rc<Self>) {
        if self.rebuilding.replace(true) {
            return;
        }
        loop {
            let generation = self.generation.get();
            self.rebuild_once();
            if self.generation.get() == generation {
                break;
            }
        }
        self.rebuilding.set(false);
        self.sync_selection();
    }

    fn rebuild_once(self: &Rc<Self>) {
        let items = self.items.borrow().clone();
        let new_keys: Vec<usize> = items.iter().map(item_key).collect();
        // Bind the length first: a borrow in the range expression would live for the whole loop.
        let displayed_len = self.displayed.borrow().len();
        for i in (0..displayed_len).rev() {
            let key = self.displayed.borrow()[i];
            if !new_keys.contains(&key) {
                let (item, host) = self.tabs.borrow_mut().remove(i);
                self.displayed.borrow_mut().remove(i);
                host.set_hosted_owner(None);
                self.inner.remove_tab(&item, &host);
                if self.visible.get() == Some(key) {
                    self.visible.set(None);
                }
            }
        }
        for (target_index, (key, entry)) in new_keys.iter().zip(items.iter()).enumerate() {
            if self.displayed.borrow().contains(key) {
                continue;
            }
            let key = *key;
            let item = entry.as_ui_element();
            let insert_at = target_index.min(self.displayed.borrow().len());
            let (native_item, host) = self.inner.insert_tab(insert_at, &item.header());
            self.tabs
                .borrow_mut()
                .insert(insert_at, (native_item, host.clone()));
            self.displayed.borrow_mut().insert(insert_at, key);
            if let Some(content) = item.content() {
                host.set_tree(content);
            }
            let owner = self.owner.borrow().as_ref().and_then(Weak::upgrade);
            host.set_hosted_owner(owner.as_ref());
        }
        // Keyed reorder: move each kept tab (with its host) to its pushed position, so the native
        // order, `selected_index` and the visible host agree with Core's list.
        for (target_index, key) in new_keys.iter().enumerate() {
            let position = self.displayed.borrow().iter().position(|k| k == key);
            if let Some(position) = position.filter(|position| *position != target_index) {
                let entry = self.tabs.borrow_mut().remove(position);
                self.inner.move_tab(&entry.0, target_index);
                self.tabs.borrow_mut().insert(target_index, entry);
                let moved = self.displayed.borrow_mut().remove(position);
                self.displayed.borrow_mut().insert(target_index, moved);
            }
        }
        for (key, entry) in new_keys.iter().zip(items.iter()) {
            let position = self.displayed.borrow().iter().position(|k| k == key);
            if let Some(position) = position {
                let native_item = self.tabs.borrow()[position].0.clone();
                self.inner
                    .set_title(&native_item, &entry.as_ui_element().header());
            }
        }
    }

    /// Selects the matching native tab (or none, for an out-of-range index) and shows only its
    /// content host.
    fn sync_selection(&self) {
        if self.rebuilding.get() {
            return;
        }
        let selected_key = self
            .items
            .borrow()
            .get(self.selected_index.get())
            .map(item_key);
        let displayed = self.displayed.borrow().clone();
        let selected_position =
            selected_key.and_then(|key| displayed.iter().position(|k| *k == key));
        self.inner.select(selected_position);
        if self.visible.get() == selected_key {
            return;
        }
        let tabs = self.tabs.borrow().clone();
        // Recorded first: hiding a page that holds focus runs focus handlers, and one that changes
        // the selection again must see the page it replaces.
        let old = self.visible.replace(selected_position.and(selected_key));
        if let Some(position) = old.and_then(|old| displayed.iter().position(|k| *k == old)) {
            self.inner.set_tab_content_visible(&tabs[position].1, false);
        }
        if self.visible.get() != selected_position.and(selected_key) {
            return;
        }
        if let Some(position) = selected_position {
            self.inner.set_tab_content_visible(&tabs[position].1, true);
        }
    }

    fn displayed_position(&self, index: usize) -> Option<usize> {
        let key = self.items.borrow().get(index).map(item_key)?;
        self.displayed.borrow().iter().position(|k| *k == key)
    }
}

impl NativePeer for AppKitTabViewPeer {
    fn handle(&self) -> &dyn Any {
        self.base.handle()
    }
    /// The native minimum: the tab row and bezel. The page area takes whatever is arranged.
    fn measure(&self, _available: Size) -> Size {
        let minimum = self.state.inner.minimum_size();
        Size {
            width: minimum.width as f32,
            height: minimum.height as f32,
        }
    }
    fn apply_background(&self, background: Option<&Brush>) -> bool {
        self.base.apply_background(background)
    }
    fn set_tooltip(&self, tooltip: Option<&str>) {
        self.base.set_tooltip(tooltip);
    }
    fn supports_text_style(&self) -> bool {
        self.base.supports_text_style()
    }
    fn apply_text_style(&self, style: &CascadedTextStyle) -> bool {
        self.base.apply_text_style(style)
    }
    fn dispose(&self) {
        *self.state.on_select.borrow_mut() = None;
        self.state.inner.dispose();
    }
}

#[cfg(all(feature = "native-peer-regression", target_os = "macos"))]
impl AppKitTabViewPeer {
    /// `(label, content host identity, host visible)` per native tab in display order, plus the
    /// selected native position. Only the `native_peer_runtime` regression reads it.
    pub(crate) fn regression_snapshot(&self) -> (Vec<(String, usize, bool)>, Option<usize>) {
        let (labels, selected) = self.state.inner.native_state();
        let tabs = self.state.tabs.borrow();
        let rows = labels
            .into_iter()
            .zip(tabs.iter())
            .map(|(label, (_, host))| (label, Retained::as_ptr(host) as usize, !host.isHidden()))
            .collect();
        (rows, selected)
    }

    /// `(content container frame, native content rect)` in the root view's coordinates.
    pub(crate) fn regression_content_frames(
        &self,
    ) -> (objc2_foundation::NSRect, objc2_foundation::NSRect) {
        self.state.inner.content_frame()
    }

    /// Whether the native tab view still has its delegate.
    pub(crate) fn regression_has_delegate(&self) -> bool {
        self.state.inner.has_delegate()
    }

    /// Selects a native tab as a user click would.
    pub(crate) fn regression_user_select(&self, position: usize) {
        self.state.inner.user_select_for_test(position);
    }
}

impl TabViewPeer for AppKitTabViewPeer {
    fn set_items(&self, items: &[Rc<dyn TabViewItemExt>], owner: Option<Rc<dyn UIElementExt>>) {
        // The AppKit content hosts have no logical-parent link yet (unchanged by #313), but each
        // page host is spliced into the accessibility tree at the owner's position (Issue #330).
        *self.state.owner.borrow_mut() = owner.as_ref().map(Rc::downgrade);
        let hosts: Vec<Retained<TreeHost>> = self
            .state
            .tabs
            .borrow()
            .iter()
            .map(|(_, host)| host.clone())
            .collect();
        for host in hosts {
            host.set_hosted_owner(owner.as_ref());
        }
        *self.state.items.borrow_mut() = items.to_vec();
        self.state.generation.set(self.state.generation.get() + 1);
        self.state.rebuild();
    }
    fn set_selected_index(&self, index: usize) {
        self.state.selected_index.set(index);
        self.state.sync_selection();
    }
    fn set_tab_header(&self, index: usize, header: &str) {
        if let Some(position) = self.state.displayed_position(index) {
            let native_item = self.state.tabs.borrow()[position].0.clone();
            self.state.inner.set_title(&native_item, header);
        }
    }
    fn tab_header_bounds(&self) -> Vec<Option<Rect>> {
        let areas = self.state.inner.header_areas();
        let count = self.state.items.borrow().len();
        (0..count)
            .map(|index| {
                let position = self.state.displayed_position(index)?;
                let area = areas.get(position).copied().flatten()?;
                Some(Rect {
                    x: area.origin.x as f32,
                    y: area.origin.y as f32,
                    width: area.size.width as f32,
                    height: area.size.height as f32,
                })
            })
            .collect()
    }
    fn set_on_select(&self, callback: Option<Box<dyn Fn(usize)>>) {
        *self.state.on_select.borrow_mut() = callback.map(Rc::from);
    }
    /// The AppKit content hosts have no hosted-content retirement yet (unchanged by #313).
    fn unmount_content(&self) {}
    fn as_any(&self) -> &dyn Any {
        self
    }
}
