//! `TabView` and its per-tab content hosting.

use super::{CallbackSlot, invoke_slot, new_callback_slot};
use crate::bindings;
use crate::bindings::Microsoft::UI::Xaml::Controls::SelectionChangedEventHandler;
use crate::bindings::Microsoft::UI::Xaml::Controls::{TabView as XamlTabView, TabViewItem};
use crate::bindings::Microsoft::UI::Xaml::Input::KeyboardAcceleratorPlacementMode;
use crate::bindings::Microsoft::UI::Xaml::Media::VisualTreeHelper;
use crate::bindings::Microsoft::UI::Xaml::{
    DependencyObject, FrameworkElement, SizeChangedEventHandler, UIElement,
};
use crate::ffi::{
    AnyView, UiCallbackRegistryOwner, invoke_ui_event_callback, invoke_ui_index_event_callback,
};
use crate::host::{TreeHost, TreeHostViewport};
use elwindui_core::base::Rect;
use std::cell::RefCell;
use std::rc::Rc;
use windows::Foundation::{EventHandler, PropertyValue};
use windows::core::{HSTRING, IInspectable, Interface};

/// See docs/specs/ui_spec.md#tabs. This wraps the native `Microsoft.UI.Xaml.Controls.TabView`
/// directly, as the AppKit backend wraps `NSTabView`. Each tab's `TabViewItem.Content` is a `TreeHost` holding
/// that tab's whole widget tree — composed by the TabView peer (`native_ui::tab_view`), which owns the mapping from
/// `items_source`/static `TabViewItem`s to entries; this type only knows about "N tabs, each with a
/// title and a content host", the same division AppKit's `InnerTabView` keeps.
///
/// Native TabView is page switching only (Issue #334): the add button is hidden, every item is
/// non-closable, and tab drag/reorder is off, so no native affordance (close button, middle click,
/// `Ctrl+F4`, drag) can add, close or reorder a tab. `CustomTabView` owns those requests.
pub(crate) struct InnerTabView {
    handle: AnyView,
    xaml: XamlTabView,
    on_select: CallbackSlot<usize>,
    /// Delivers the current content viewport to the TabView peer, which owns the ordered host
    /// collection and can therefore resize only its active host. Keeping that ownership above this
    /// raw-toolkit layer is what lets close remove the matching host deterministically.
    on_content_size_changed: CallbackSlot<(f64, f64)>,
    /// Reports that XAML placed the tab headers elsewhere, which it does after Core's own layout.
    on_headers_moved: CallbackSlot<()>,
    /// Owns every TLS callback id installed by this native TabView. Several callbacks capture the
    /// XAML control strongly; releasing the final `InnerTabView` now removes those entries instead
    /// of leaving the whole control reachable from the registry.
    callback_owner: UiCallbackRegistryOwner,
}

// `TabView` lays out each item content below its tab strip, but the manually
// sized TreeHost is otherwise given the TabView's full height. Reserve the
// native strip height so a custom-drawn card keeps its lower margin and rounded
// corners inside the content presenter instead of being clipped by the window.
pub(crate) const TAB_VIEW_CONTENT_TOP_INSET: f64 = 40.0;

impl InnerTabView {
    pub(crate) fn new() -> Self {
        let xaml = XamlTabView::new().expect("NativeTabView::new");
        let _ = xaml.SetTabWidthMode(
            bindings::Microsoft::UI::Xaml::Controls::TabViewWidthMode::SizeToContent,
        );
        let _ = xaml.SetIsAddTabButtonVisible(false);
        let _ = xaml.SetCanDragTabs(false);
        let _ = xaml.SetCanReorderTabs(false);
        // WinUI's TabView registers its own `Ctrl+F4` close-tab accelerator. Every item is
        // non-closable, so it closes nothing, but with the default `Auto` placement it still shows
        // that accelerator as a tooltip whenever the pointer rests anywhere over the TabView --
        // i.e. over the whole tab content -- and the tooltip then lingers after a context
        // menu/popup opened there closes (Issue #304). `Hidden` hides the tooltip; descendants do
        // not inherit the mode.
        let _ = xaml.SetKeyboardAcceleratorPlacementMode(KeyboardAcceleratorPlacementMode::Hidden);

        let handle = AnyView::from(xaml.clone());
        let this = Self {
            handle,
            xaml,
            on_select: new_callback_slot(),
            on_content_size_changed: new_callback_slot(),
            on_headers_moved: new_callback_slot(),
            callback_owner: UiCallbackRegistryOwner::default(),
        };

        {
            let on_content_size_changed = this.on_content_size_changed.clone();
            let xaml_for_resize = this.xaml.clone();
            let callback_id = this.callback_owner.register_event(Rc::new(move || {
                invoke_slot(&on_content_size_changed, content_size(&xaml_for_resize));
            }));
            let _ = this
                .xaml
                .SizeChanged(&SizeChangedEventHandler::new(move |_, _| {
                    invoke_ui_event_callback(callback_id);
                    Ok(())
                }));
        }

        {
            // `LayoutUpdated` follows every layout pass of the window, so only a real move is
            // reported.
            let on_headers_moved = this.on_headers_moved.clone();
            let xaml = this.xaml.clone();
            let last: RefCell<Vec<Option<Rect>>> = RefCell::new(Vec::new());
            let callback_id = this.callback_owner.register_event(Rc::new(move || {
                let areas = header_areas(&xaml);
                if *last.borrow() != areas {
                    *last.borrow_mut() = areas;
                    invoke_slot(&on_headers_moved, ());
                }
            }));
            let _ = this.xaml.LayoutUpdated(&EventHandler::new(move |_, _| {
                invoke_ui_event_callback(callback_id);
                Ok(())
            }));
        }

        {
            let on_select = this.on_select.clone();
            let callback_id = this
                .callback_owner
                .register_index(Rc::new(move |index| invoke_slot(&on_select, index)));
            let _ = this
                .xaml
                .SelectionChanged(&SelectionChangedEventHandler::new(move |sender, _| {
                    if let Some(sender) = sender
                        .cloned()
                        .and_then(|sender| sender.cast::<XamlTabView>().ok())
                    {
                        let index = sender.SelectedIndex().unwrap_or(-1);
                        if index >= 0 {
                            invoke_ui_index_event_callback(callback_id, index as usize);
                        }
                    }
                    Ok(())
                }));
        }

        this
    }

    pub(crate) fn handle(&self) -> AnyView {
        self.handle.clone()
    }

    pub(crate) fn set_on_select(&self, callback: Option<Rc<dyn Fn(usize)>>) {
        *self.on_select.borrow_mut() = callback;
    }

    pub(crate) fn set_on_headers_moved(&self, callback: Option<Rc<dyn Fn(())>>) {
        *self.on_headers_moved.borrow_mut() = callback;
    }

    /// The header area of every tab in display order, in the control's coordinates.
    pub(crate) fn header_areas(&self) -> Vec<Option<Rect>> {
        header_areas(&self.xaml)
    }

    /// The native `SelectedIndex` (-1 when nothing is selected).
    #[cfg(test)]
    pub(crate) fn native_selected_index_for_test(&self) -> i32 {
        self.xaml.SelectedIndex().unwrap_or(-1)
    }

    /// `(IsAddTabButtonVisible, CanDragTabs, CanReorderTabs, every item's IsClosable)` (Issue #334).
    #[cfg(test)]
    pub(crate) fn affordances_for_test(&self) -> (bool, bool, bool, Vec<bool>) {
        let closable = self
            .xaml
            .TabItems()
            .ok()
            .map(|items| {
                (0..items.Size().unwrap_or(0))
                    .filter_map(|index| items.GetAt(index).ok())
                    .filter_map(|item| item.cast::<TabViewItem>().ok())
                    .map(|item| item.IsClosable().unwrap_or(true))
                    .collect()
            })
            .unwrap_or_default();
        (
            self.xaml.IsAddTabButtonVisible().unwrap_or(true),
            self.xaml.CanDragTabs().unwrap_or(true),
            self.xaml.CanReorderTabs().unwrap_or(true),
            closable,
        )
    }

    /// The native `KeyboardAcceleratorPlacementMode` (Issue #304).
    #[cfg(test)]
    pub(crate) fn keyboard_accelerator_placement_mode_for_test(
        &self,
    ) -> KeyboardAcceleratorPlacementMode {
        self.xaml
            .KeyboardAcceleratorPlacementMode()
            .expect("TabView.KeyboardAcceleratorPlacementMode")
    }

    /// Invokes the selection callback as a native `SelectionChanged` would.
    #[cfg(test)]
    pub(crate) fn emit_select_for_test(&self, index: usize) {
        invoke_slot(&self.on_select, index);
    }

    /// Installs the native-ui owner callback that receives each new content viewport size. Only
    /// that layer knows which persistent host is selected, so this replaces the old append-only
    /// `content_hosts` list and its resize-all behavior.
    pub(crate) fn set_on_content_size_changed(&self, callback: Option<Rc<dyn Fn((f64, f64))>>) {
        *self.on_content_size_changed.borrow_mut() = callback;
    }

    /// Returns the content viewport derived from the live XAML TabView bounds.
    pub(crate) fn content_size(&self) -> (f64, f64) {
        content_size(&self.xaml)
    }

    /// Applies a viewport to one host — the tab content viewport authority (Issue #261 review
    /// remediation §2.4). Suppressed hosts still store the viewport but skip the layout (see
    /// `TreeHost::set_viewport`'s own doc comment), so selection can size first and activate
    /// second without doing a wasted pass.
    pub(crate) fn resize_content_host(&self, content_host: &TreeHost, width: f64, height: f64) {
        let _ = content_host.set_viewport(TreeHostViewport {
            width: Some(width),
            height: Some(height),
        });
    }

    pub(crate) fn insert_tab(&self, index: usize, title: &str) -> TreeHost {
        let content_host = TreeHost::new();
        // A tab host must be suppressed before the TabView peer's rebuild attaches its tree;
        // otherwise `set_tree` would build a full RenderTree for every never-selected tab once.
        content_host.set_active(false);
        let item = TabViewItem::new().expect("TabViewItem::new");
        if let Ok(value) = PropertyValue::CreateString(&HSTRING::from(title)) {
            let _ = item.SetHeader(&value);
        }
        let _ = item.SetIsClosable(false);
        let _ = item.SetContent(&content_host.as_element());
        // `content_host` is a plain `Canvas`, and nothing else here ever gives it an explicit
        // `Width`/`Height` — unlike `Window.Content`, a `TabViewItem`'s own `ContentPresenter` does
        // not stretch its `Content` to fill it (same issue, and same fix, as
        // `InnerWindow::set_menu_bar`'s own doc comment describes for its menu-bar-wrapping outer
        // `Canvas`). Without this, `content_host.ActualWidth`/`ActualHeight` stay `0` forever and
        // this tab's whole widget tree never becomes visible, even though native property updates
        // (e.g. `TextArea::set_text`) keep reaching the controls inside it correctly.
        //
        // Sizing from *this* `TabViewItem`'s own `SizeChanged` (tried first) does not work: an
        // unselected tab's `ActualWidth`/`ActualHeight` apparently never gets assigned at all while
        // it isn't the visible one, so its `SizeChanged` may simply never fire — including for the
        // very first tab, before any selection change has ever happened. `TabView` itself, though,
        // reliably resizes with the window (confirmed — its own tab strip renders correctly), so
        // the TabView peer (`native_ui::tab_view`) owns this host after return. Set its initial viewport here while it
        // is still suppressed; the selected entry's later activation performs the first layout.
        let (width, height) = self.content_size();
        self.resize_content_host(&content_host, width, height);
        if let Ok(items) = self.xaml.TabItems() {
            let item: IInspectable = item.into();
            let _ = items.InsertAt(index as u32, &item);
        }
        content_host
    }

    pub(crate) fn remove_tab_at(&self, index: usize) {
        #[cfg(test)]
        crate::host::hosted_context_lifecycle_tests::record_event("tab item remove");
        if let Ok(items) = self.xaml.TabItems() {
            let _ = items.RemoveAt(index as u32);
        }
    }

    /// Moves the existing XAML tab at `from` to `to` (a keyed reorder). The same `TabViewItem`,
    /// and with it the same content host, is reinserted, so the tab's widget tree is kept.
    pub(crate) fn move_tab(&self, from: usize, to: usize) {
        if from == to {
            return;
        }
        if let Ok(items) = self.xaml.TabItems() {
            if let Ok(item) = items.GetAt(from as u32) {
                let _ = items.RemoveAt(from as u32);
                let _ = items.InsertAt(to as u32, &item);
            }
        }
    }

    /// The header text of every native tab, in display order.
    #[cfg(test)]
    pub(crate) fn tab_titles_for_test(&self) -> Vec<String> {
        let Ok(items) = self.xaml.TabItems() else {
            return Vec::new();
        };
        (0..items.Size().unwrap_or(0))
            .filter_map(|index| items.GetAt(index).ok())
            .filter_map(|item| item.cast::<TabViewItem>().ok())
            .filter_map(|item| item.Header().ok())
            .filter_map(|header| header.cast::<windows::Foundation::IPropertyValue>().ok())
            .filter_map(|value| value.GetString().ok())
            .map(|title| title.to_string())
            .collect()
    }

    pub(crate) fn set_tab_title(&self, index: usize, title: &str) {
        if let Ok(items) = self.xaml.TabItems() {
            if let Ok(item) = items.GetAt(index as u32) {
                if let Ok(item) = item.cast::<TabViewItem>() {
                    if let Ok(value) = PropertyValue::CreateString(&HSTRING::from(title)) {
                        let _ = item.SetHeader(&value);
                    }
                }
            }
        }
    }

    pub(crate) fn set_selected_index(&self, index: usize) {
        let _ = self.xaml.SetSelectedIndex(index as i32);
    }
}

/// The bounds of `element` in `root`'s coordinates; `None` for an empty one.
fn area_in(element: &UIElement, root: &UIElement) -> Option<Rect> {
    let sized = element.cast::<FrameworkElement>().ok()?;
    let (width, height) = (sized.ActualWidth().ok()?, sized.ActualHeight().ok()?);
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    let area = element
        .TransformToVisual(root)
        .and_then(|transform| {
            transform.TransformBounds(windows::Foundation::Rect {
                X: 0.0,
                Y: 0.0,
                Width: width as f32,
                Height: height as f32,
            })
        })
        .ok()?;
    Some(Rect {
        x: area.X,
        y: area.Y,
        width: area.Width,
        height: area.Height,
    })
}

/// A `TabViewItem` is its own container in the tab strip: its element is the header. The strip
/// scrolls when the headers do not fit, so only the part inside its viewport counts; a header
/// scrolled out of it has no area.
fn header_areas(xaml: &XamlTabView) -> Vec<Option<Rect>> {
    let (Ok(root), Ok(items)) = (xaml.cast::<UIElement>(), xaml.TabItems()) else {
        return Vec::new();
    };
    // The headers share their ancestors, so the first placed one finds the viewport for all.
    let mut viewport = None;
    (0..items.Size().unwrap_or(0))
        .map(|position| {
            let header = items.GetAt(position).ok()?.cast::<UIElement>().ok()?;
            let area = area_in(&header, &root)?;
            let viewport = *viewport.get_or_insert_with(|| strip_viewport(&header, &root));
            area.intersect(viewport?)
        })
        .collect()
}

/// The part of `root` in which `header` can be seen: inside every `ScrollContentPresenter` around
/// it.
fn strip_viewport(header: &UIElement, root: &UIElement) -> Option<Rect> {
    let end = root.cast::<DependencyObject>().ok()?;
    let mut viewport = area_in(root, root)?;
    let mut node = header.cast::<DependencyObject>().ok()?;
    while let Ok(parent) = VisualTreeHelper::GetParent(&node) {
        if parent == end {
            break;
        }
        let class = parent
            .cast::<IInspectable>()
            .and_then(|parent| parent.GetRuntimeClassName())
            .unwrap_or_default();
        if class == "Microsoft.UI.Xaml.Controls.ScrollContentPresenter" {
            let presenter = parent.cast::<UIElement>().ok()?;
            viewport = viewport.intersect(area_in(&presenter, root)?)?;
        }
        node = parent;
    }
    Some(viewport)
}

fn content_size(xaml: &XamlTabView) -> (f64, f64) {
    let width = xaml.ActualWidth().unwrap_or(0.0);
    let height = (xaml.ActualHeight().unwrap_or(0.0) - TAB_VIEW_CONTENT_TOP_INSET).max(0.0);
    (width, height)
}
