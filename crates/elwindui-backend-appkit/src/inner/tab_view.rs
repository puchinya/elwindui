//! The native `NSTabView` behind `elwindui::ui::TabView` plus its per-tab content area.
//!
//! Native TabView is page switching only (Issue #334): the tabs are a real `NSTabView` with the
//! standard embedded top-tab appearance, and there is no add/close affordance. `NSTabView`
//! removes an unselected item's `view` from the window, which would detach and reattach every
//! page's `TreeHost` on each switch, so each `NSTabViewItem` carries an empty placeholder view and
//! the persistent hosts live in a separate content container laid over `NSTabView.contentRect`.
//!
//! `NSTabView` selects on its own: the first inserted item, a replacement when the selected item
//! is removed, and again on reinsertion. Those selections are vetoed through
//! `tabView:shouldSelectTabViewItem:` while a structural or programmatic change is in progress,
//! so Core's selection (including "nothing selected" for an empty or out-of-range index) is the
//! only one the native control ever shows, and only a user selection reaches the peer.

use crate::ffi::{AnyView, AppKitHandle, mtm};
use crate::host::TreeHost;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send};
use objc2_app_kit::{
    NSSegmentedControl, NSTabView, NSTabViewBorderType, NSTabViewDelegate, NSTabViewItem,
    NSTabViewType, NSView,
};
use objc2_foundation::{NSArray, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// The selection policy shared by the delegate and `InnerTabView`.
#[derive(Default)]
struct SelectionGate {
    /// Nesting depth of structural/programmatic changes. While non-zero, only `permitted` may
    /// become selected and no selection is reported.
    suppress: Cell<u32>,
    /// The one item a programmatic selection is allowed to select.
    permitted: RefCell<Option<Retained<NSTabViewItem>>>,
    /// Receives the native position of a user selection, after `NSTabView` has selected it.
    on_user_select: RefCell<Option<Rc<dyn Fn(usize)>>>,
}

impl SelectionGate {
    fn should_select(&self, item: Option<&NSTabViewItem>) -> bool {
        if self.suppress.get() == 0 {
            return true;
        }
        match (self.permitted.borrow().as_deref(), item) {
            (Some(permitted), Some(item)) => std::ptr::eq(permitted, item),
            _ => false,
        }
    }

    fn did_select(&self, tab_view: &NSTabView, item: Option<&NSTabViewItem>) {
        if self.suppress.get() != 0 {
            return;
        }
        let Some(item) = item else { return };
        let index = tab_view.indexOfTabViewItem(item);
        if index < 0 {
            return;
        }
        let callback = self.on_user_select.borrow().clone();
        if let Some(callback) = callback {
            callback(index as usize);
        }
    }
}

struct DelegateIvars {
    gate: Weak<SelectionGate>,
}

define_class!(
    #[unsafe(super(objc2_foundation::NSObject))]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = DelegateIvars]
    struct TabViewDelegate;

    unsafe impl NSObjectProtocol for TabViewDelegate {}

    unsafe impl NSTabViewDelegate for TabViewDelegate {
        #[unsafe(method(tabView:shouldSelectTabViewItem:))]
        fn should_select(&self, _tab_view: &NSTabView, item: Option<&NSTabViewItem>) -> bool {
            let gate: Option<Rc<SelectionGate>> = self.ivars().gate.upgrade();
            // A released peer accepts nothing more: the native control keeps what it shows.
            gate.is_some_and(|gate| gate.should_select(item))
        }

        #[unsafe(method(tabView:didSelectTabViewItem:))]
        fn did_select(&self, tab_view: &NSTabView, item: Option<&NSTabViewItem>) {
            // A handler may release the last owner of this delegate mid-call (Issue #313).
            let _in_flight: Retained<Self> = self.retain();
            let gate: Option<Rc<SelectionGate>> = self.ivars().gate.upgrade();
            if let Some(gate) = gate {
                gate.did_select(tab_view, item);
            }
        }
    }
);

impl TabViewDelegate {
    fn new(mtm: MainThreadMarker, gate: &Rc<SelectionGate>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(DelegateIvars {
            gate: Rc::downgrade(gate),
        });
        unsafe { msg_send![super(this), init] }
    }
}

struct RootIvars {
    tab_view: Retained<NSTabView>,
    content_container: Retained<NSView>,
}

define_class!(
    /// Holds the `NSTabView` and, above it, the content container kept on its `contentRect`.
    #[unsafe(super(NSView))]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = RootIvars]
    struct TabViewRootView;

    unsafe impl NSObjectProtocol for TabViewRootView {}

    impl TabViewRootView {
        #[unsafe(method(resizeSubviewsWithOldSize:))]
        fn resize_subviews(&self, _old_size: NSSize) {
            self.fit_children();
        }

        #[unsafe(method(layout))]
        fn layout(&self) {
            unsafe {
                let _: () = msg_send![super(self), layout];
            }
            self.fit_children();
        }
    }
);

impl TabViewRootView {
    fn new(tab_view: Retained<NSTabView>, content_container: Retained<NSView>) -> Retained<Self> {
        let this = Self::alloc(mtm()).set_ivars(RootIvars {
            tab_view,
            content_container,
        });
        let this: Retained<Self> =
            unsafe { msg_send![super(this), initWithFrame: NSRect::default()] };
        this.addSubview(&this.ivars().tab_view);
        // Above the tab view, so the page hosts take input over the native content area while the
        // tab row stays the native control's.
        this.addSubview(&this.ivars().content_container);
        this.fit_children();
        this
    }

    /// The tab view fills this view; the content container is exactly the native content area.
    fn fit_children(&self) {
        let ivars = self.ivars();
        ivars.tab_view.setFrame(self.bounds());
        let content =
            self.convertRect_fromView(ivars.tab_view.contentRect(), Some(&ivars.tab_view));
        if ivars.content_container.frame() != content {
            ivars.content_container.setFrame(content);
        }
    }
}

impl AppKitHandle for Retained<TabViewRootView> {
    fn as_nsview(&self) -> Retained<NSView> {
        Retained::into_super(self.clone())
    }
}

/// [`NSTabView`] plus the content container holding every page's persistent [`TreeHost`].
pub(crate) struct InnerTabView {
    handle: AnyView,
    root: Retained<TabViewRootView>,
    gate: Rc<SelectionGate>,
    /// The only owner of the delegate: `NSTabView.delegate` does not retain it.
    _delegate: Retained<TabViewDelegate>,
    /// The drawn header areas of a tab view of that size, once every header has one (Issue #449).
    /// Dropped by every change of the tabs or their titles.
    header_areas: RefCell<Option<(NSSize, Vec<Option<NSRect>>)>>,
}

/// Where the headers are drawn, in the tab view's own (flipped) coordinates. `NSTabView` draws them
/// with an `NSSegmentedControl`, whose segments report their place. `None` when there is no such
/// control, or it is not on a window.
fn segment_areas(tab_view: &NSTabView) -> Option<Vec<Option<NSRect>>> {
    let window = tab_view.window()?;
    // The tab view places the control, and the control its segments, in their own layout, which may
    // not have run for the latest change. The page hosts are not below the tab view.
    tab_view.layoutSubtreeIfNeeded();
    let control = tab_view
        .subviews()
        .iter()
        .find_map(|view| view.downcast::<NSSegmentedControl>().ok())?;
    let cell = control.cell()?;
    let segments: Option<Retained<NSArray<AnyObject>>> =
        unsafe { msg_send![&*cell, accessibilityChildren] };
    let segments = segments?;
    if segments.count() != tab_view.tabViewItems().count() {
        return None;
    }
    let areas = segments.iter().map(|segment| {
        let on_screen: NSRect = unsafe { msg_send![&*segment, accessibilityFrame] };
        let area = tab_view.convertRect_fromView(window.convertRectFromScreen(on_screen), None);
        (area.size.width > 0.0 && area.size.height > 0.0).then_some(area)
    });
    Some(areas.collect())
}

/// The header areas by `NSTabView`'s public hit test, for a system where [`segment_areas`] finds
/// nothing. The test is wrong for headers macOS 26 shortens to fit, so it is not the first choice.
/// It is sampled, as there is no API for the areas. The headers sit together around the middle, so
/// the search runs outwards from there and ends with the last tab. A header is wider than the
/// step; its ends are found to half a point.
fn find_header_areas(tab_view: &NSTabView) -> Vec<Option<NSRect>> {
    const STEP: f64 = 8.0;
    const PRECISION: f64 = 0.5;
    let count = tab_view.numberOfTabViewItems().max(0) as usize;
    let mut areas: Vec<Option<NSRect>> = vec![None; count];
    let width = tab_view.bounds().size.width;
    let row = tab_view.contentRect().origin.y;
    let at = |x: f64, y: f64| {
        let item = tab_view.tabViewItemAtPoint(NSPoint::new(x, y))?;
        usize::try_from(tab_view.indexOfTabViewItem(&item)).ok()
    };
    // The last position where `hit` holds, going from `inside` by `step` at a time.
    let edge = |mut inside: f64, mut step: f64, hit: &dyn Fn(f64) -> bool| {
        while hit(inside + step) {
            inside += step;
        }
        while step.abs() > PRECISION {
            step /= 2.0;
            if hit(inside + step) {
                inside += step;
            }
        }
        inside
    };
    let (middle, y) = (width / 2.0, row / 2.0);
    let samples = (0..=(middle / STEP) as usize).flat_map(|n| {
        let offset = n as f64 * STEP;
        [middle + offset, middle - offset]
    });
    for x in samples {
        if areas.iter().all(Option::is_some) {
            break;
        }
        let covered = |area: &NSRect| x >= area.origin.x && x <= area.origin.x + area.size.width;
        if areas.iter().flatten().any(covered) {
            continue;
        }
        let Some(index) = at(x, y).filter(|index| areas.get(*index) == Some(&None)) else {
            continue;
        };
        let across = |x: f64| at(x, y) == Some(index);
        let (left, right) = (edge(x, -STEP, &across), edge(x, STEP, &across));
        let down = |y: f64| at(x, y) == Some(index);
        let (top, bottom) = (edge(y, -STEP, &down), edge(y, STEP, &down));
        areas[index] = Some(NSRect::new(
            NSPoint::new(left, top),
            NSSize::new(right - left, bottom - top),
        ));
    }
    areas
}

impl InnerTabView {
    pub(crate) fn new() -> Self {
        let m = mtm();
        let tab_view = NSTabView::initWithFrame(NSTabView::alloc(m), NSRect::default());
        tab_view.setTabViewType(NSTabViewType::TopTabsBezelBorder);
        tab_view.setTabViewBorderType(NSTabViewBorderType::Bezel);
        let content_container = NSView::initWithFrame(NSView::alloc(m), NSRect::default());
        let gate = Rc::new(SelectionGate::default());
        let delegate = TabViewDelegate::new(m, &gate);
        tab_view.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        let root = TabViewRootView::new(tab_view, content_container);
        let handle = AnyView::from(root.clone());
        Self {
            handle,
            root,
            gate,
            _delegate: delegate,
            header_areas: RefCell::new(None),
        }
    }

    /// The header area of the tab at display `position`, in the control's coordinates; `None`
    /// for a header that is not shown.
    pub(crate) fn header_area(&self, position: usize) -> Option<NSRect> {
        let tab_view = self.tab_view();
        let size = tab_view.bounds().size;
        if let Some((found, areas)) = self.header_areas.borrow().as_ref() {
            if *found == size {
                return areas.get(position).copied().flatten();
            }
        }
        tab_view.window()?;
        // No borrow is held while AppKit runs its layout. Only a complete answer from the drawing
        // control is kept; anything else may be a state it has not settled yet.
        let drawn = segment_areas(tab_view);
        let complete = drawn
            .as_ref()
            .is_some_and(|areas| areas.iter().all(Option::is_some));
        let areas = drawn.unwrap_or_else(|| find_header_areas(tab_view));
        let area = areas.get(position).copied().flatten();
        if complete {
            *self.header_areas.borrow_mut() = Some((size, areas));
        }
        area
    }

    pub(crate) fn handle(&self) -> AnyView {
        self.handle.clone()
    }

    fn tab_view(&self) -> &NSTabView {
        &self.root.ivars().tab_view
    }

    /// The content container's frame, in the root view's coordinates (regression probes).
    #[cfg(all(feature = "native-peer-regression", target_os = "macos"))]
    pub(crate) fn content_frame(&self) -> (NSRect, NSRect) {
        let tab_view = self.tab_view();
        (
            self.root.ivars().content_container.frame(),
            self.root
                .convertRect_fromView(tab_view.contentRect(), Some(tab_view)),
        )
    }

    /// The native items' labels in display order and the selected native position.
    #[cfg(all(feature = "native-peer-regression", target_os = "macos"))]
    pub(crate) fn native_state(&self) -> (Vec<String>, Option<usize>) {
        let tab_view = self.tab_view();
        let labels = tab_view
            .tabViewItems()
            .iter()
            .map(|item| item.label().to_string())
            .collect();
        let selected = tab_view
            .selectedTabViewItem()
            .map(|item| tab_view.indexOfTabViewItem(&item) as usize);
        (labels, selected)
    }

    /// Whether the native control still reports selections to a delegate (regression probes).
    #[cfg(all(feature = "native-peer-regression", target_os = "macos"))]
    pub(crate) fn has_delegate(&self) -> bool {
        self.tab_view().delegate().is_some()
    }

    /// Selects the native item at `position` as the user would (regression probes): the delegate
    /// sees it as a user selection.
    #[cfg(all(feature = "native-peer-regression", target_os = "macos"))]
    pub(crate) fn user_select_for_test(&self, position: usize) {
        self.tab_view().selectTabViewItemAtIndex(position as isize);
    }

    /// The minimum size that still shows the tab row and the bezel.
    pub(crate) fn minimum_size(&self) -> NSSize {
        self.tab_view().minimumSize()
    }

    /// Installs, or with `None` removes, the user-selection callback (a native position).
    pub(crate) fn set_on_user_select(&self, callback: Option<Rc<dyn Fn(usize)>>) {
        *self.gate.on_user_select.borrow_mut() = callback;
    }

    /// Runs a structural or programmatic change with native self-selection vetoed except for
    /// `permitted`.
    fn suppressed<R>(&self, permitted: Option<&NSTabViewItem>, change: impl FnOnce() -> R) -> R {
        let previous = self
            .gate
            .permitted
            .replace(permitted.map(|item| item.retain()));
        self.gate.suppress.set(self.gate.suppress.get() + 1);
        let result = change();
        self.gate.suppress.set(self.gate.suppress.get() - 1);
        *self.gate.permitted.borrow_mut() = previous;
        self.header_areas.take();
        result
    }

    /// Inserts a native tab at `index` plus a fresh, persistent content host (initially hidden
    /// and suppressed). Native self-selection is vetoed; the peer applies Core's selection after.
    pub(crate) fn insert_tab(
        &self,
        index: usize,
        title: &str,
    ) -> (Retained<NSTabViewItem>, Retained<TreeHost>) {
        let m = mtm();
        let item = NSTabViewItem::new();
        item.setLabel(&NSString::from_str(title));
        item.setView(Some(&NSView::initWithFrame(
            NSView::alloc(m),
            NSRect::default(),
        )));
        self.suppressed(None, || {
            self.tab_view()
                .insertTabViewItem_atIndex(&item, index as isize)
        });

        let host = TreeHost::new();
        // Classic "fill the parent" autoresizing: AppKit stretches the host to the content
        // container (the native `contentRect`) on every resize.
        host.setTranslatesAutoresizingMaskIntoConstraints(true);
        host.setAutoresizingMask(
            objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable
                | objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        let container = &self.root.ivars().content_container;
        host.setFrame(container.bounds());
        host.setHidden(true);
        // Every new host starts suppressed (docs/design/runtime/layout_design.md): only
        // `set_tab_content_visible(host, true)` reactivates one, so attaching the tree of a tab
        // that is never selected does no wasted layout/render pass.
        host.set_active(false);
        container.addSubview(&host);
        self.root.fit_children();
        (item, host)
    }

    /// Moves an existing native tab to `index`. `NSTabView` has no move, so the same item is
    /// removed and reinserted with self-selection vetoed; its content host is untouched.
    pub(crate) fn move_tab(&self, item: &NSTabViewItem, index: usize) {
        self.suppressed(None, || {
            let tab_view = self.tab_view();
            tab_view.removeTabViewItem(item);
            tab_view.insertTabViewItem_atIndex(item, index as isize);
        });
    }

    /// Removes a native tab and its persistent content host together.
    pub(crate) fn remove_tab(&self, item: &NSTabViewItem, host: &TreeHost) {
        self.suppressed(None, || self.tab_view().removeTabViewItem(item));
        // Explicit, so the host's render tree, CALayers and native islands are released here.
        host.set_active(false);
        host.removeFromSuperview();
        self.root.fit_children();
    }

    pub(crate) fn set_title(&self, item: &NSTabViewItem, title: &str) {
        if item.label().to_string() != title {
            item.setLabel(&NSString::from_str(title));
            self.header_areas.take();
        }
    }

    /// Makes the native selection the item at `position`, or nothing for `None`. Programmatic: no
    /// user selection is reported.
    pub(crate) fn select(&self, position: Option<usize>) {
        let tab_view = self.tab_view();
        let current = tab_view.selectedTabViewItem();
        match position {
            Some(position) if (position as isize) < tab_view.numberOfTabViewItems() => {
                let target = tab_view.tabViewItemAtIndex(position as isize);
                if current
                    .as_deref()
                    .is_some_and(|c| std::ptr::eq(c, &*target))
                {
                    return;
                }
                self.suppressed(Some(&target), || tab_view.selectTabViewItem(Some(&target)));
            }
            _ => {
                // `selectTabViewItem(nil)` is ignored; reinserting the selected item with
                // self-selection vetoed leaves the native control with no selection.
                if let Some(current) = current {
                    let index = tab_view.indexOfTabViewItem(&current);
                    self.suppressed(None, || {
                        tab_view.removeTabViewItem(&current);
                        tab_view.insertTabViewItem_atIndex(&current, index);
                    });
                }
            }
        }
    }

    /// Shows or hides a tab's content host. Activating before unhiding (and hiding before
    /// deactivating) never presents a suppressed host's empty frame.
    pub(crate) fn set_tab_content_visible(&self, host: &TreeHost, visible: bool) {
        if visible {
            host.set_active(true);
            host.setHidden(false);
        } else {
            host.setHidden(true);
            host.set_active(false);
        }
    }

    /// Detaches the delegate and the user-selection callback. Idempotent.
    pub(crate) fn dispose(&self) {
        self.tab_view().setDelegate(None);
        *self.gate.on_user_select.borrow_mut() = None;
    }
}

impl Drop for InnerTabView {
    fn drop(&mut self) {
        // The native view may outlive this peer in a superview; it must not keep calling a
        // delegate whose owner is gone.
        self.dispose();
    }
}
