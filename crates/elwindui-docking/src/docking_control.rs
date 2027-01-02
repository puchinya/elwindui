use crate::core::base::Point;
use crate::core::input::PointerEventArgs;
use crate::core::ui::Grid;
use crate::core::ui::{ContentControlExt, UIElementExt};
use crate::model::{DefaultDockDefinition, DockLayoutModel, Node};
use crate::model::{RootKind, SplitAddress};
use crate::runtime::DragSourceGeometry;
use crate::runtime::FloatingHostId;
use crate::runtime::metrics::{FLOATING_DEFAULT_EXTENT, FLOATING_MIN_HEIGHT, FLOATING_MIN_WIDTH};
use crate::snapshot::SnapshotGroupKey;
use crate::{DockItemId, DockLayoutError, DockPlacement};
use elwindui_custom_controls::{
    GridResizeDirection, GridSplitterResizeCompletedEventArgs, GridSplitterResizeStartedEventArgs,
    TabDragCompletedEventArgs, TabDragMovedEventArgs, TabDragStartedEventArgs,
};
#[cfg(all(target_os = "macos", not(test)))]
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet};
#[cfg(all(target_os = "macos", not(test)))]
use std::future::poll_fn;
use std::rc::{Rc, Weak};
#[cfg(all(target_os = "macos", not(test)))]
use std::task::Poll;

#[cfg(all(target_os = "macos", not(test)))]
async fn wait_for_next_ui_turn() {
    let started = Rc::new(Cell::new(false));
    let started_on_poll = Rc::clone(&started);
    poll_fn(move |context| {
        if started_on_poll.replace(true) {
            Poll::Ready(())
        } else {
            let waker = context.waker().clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(1));
                waker.wake();
            });
            Poll::Pending
        }
    })
    .await;
}

#[doc(hidden)]
/// Cached semantic theme values used to skip redundant retained-runtime refreshes.
#[derive(Clone, Debug, PartialEq)]
pub struct RuntimeThemeSignature {
    primary: crate::core::theme::BrushStyle,
    secondary: crate::core::theme::BrushStyle,
    tertiary: crate::core::theme::BrushStyle,
    foreground: crate::core::theme::BrushStyle,
    background: crate::core::theme::BrushStyle,
    window_background: crate::core::theme::BrushStyle,
    tint: crate::core::theme::BrushStyle,
    selection: crate::core::theme::BrushStyle,
    separator: crate::core::theme::BrushStyle,
    placeholder: crate::core::theme::BrushStyle,
    link: crate::core::theme::BrushStyle,
}

/// Private marker used to distinguish the visible retained runtime host from the collapsed
/// authored declaration presenter. It is exported only as a hidden macro support type.
#[elwindui::component(inherits ContentControl)]
#[doc(hidden)]
pub struct DockRuntimeHost {
    template: template_view!(|_this: Self| { ContentPresenter {} }),
}

#[elwindui::component]
impl DockRuntimeHost {}

/// Root authored declaration and runtime coordinator for one dock surface.
#[elwindui::component(inherits ContentControl)]
pub struct DockingControl {
    #[prop(default = crate::dock_layout_model::empty())]
    #[two_way]
    layout: crate::dock_layout_model,
    #[environment(primary)]
    primary_brush: crate::core::theme::BrushStyle,
    #[environment(secondary)]
    secondary_brush: crate::core::theme::BrushStyle,
    #[environment(tertiary)]
    tertiary_brush: crate::core::theme::BrushStyle,
    #[environment(foreground)]
    foreground_brush: crate::core::theme::BrushStyle,
    #[environment(background)]
    background_brush: crate::core::theme::BrushStyle,
    #[environment(window_background)]
    window_background_brush: crate::core::theme::BrushStyle,
    #[environment(tint)]
    tint_brush: crate::core::theme::BrushStyle,
    #[environment(selection)]
    selection_brush: crate::core::theme::BrushStyle,
    #[environment(separator)]
    separator_brush: crate::core::theme::BrushStyle,
    #[environment(placeholder)]
    placeholder_brush: crate::core::theme::BrushStyle,
    #[environment(link)]
    link_brush: crate::core::theme::BrushStyle,
    #[state(default = None)]
    layout_change_callback: Option<Rc<dyn Fn(DockLayoutModel)>>,
    #[state(default = None)]
    group_created_callback:
        Option<Rc<dyn Fn(&crate::DockGroupCreatedArgs) -> crate::DockGroupOptions>>,
    #[state(default = None)]
    runtime_realization: Option<Rc<RefCell<crate::runtime::RuntimeRealization>>>,
    #[state(default = None)]
    runtime_theme_signature: Option<RuntimeThemeSignature>,
    #[state(default = crate::runtime::DockSurfaceView::empty_surface())]
    runtime_surface: Rc<crate::runtime::DockSurfaceView>,
    #[state(default = crate::dock_layout_model::empty())]
    last_applied_model: crate::dock_layout_model,
    #[state(default = false)]
    applying_source: bool,
    #[state(default = None)]
    pending_source: Option<crate::dock_layout_model>,
    #[state(default = false)]
    registration_refreshing: bool,
    #[state(default = false)]
    initial_publication_done: bool,
    template: template_view!(|this: Self| {
        on_mount {
            this.capture_authored_default();
            this.follow_platform_appearance();
        }
        on_unmount {
            this.dispose_runtime();
        }
        on_update(
            layout,
            primary_brush,
            secondary_brush,
            tertiary_brush,
            foreground_brush,
            background_brush,
            window_background_brush,
            tint_brush,
            selection_brush,
            separator_brush,
            placeholder_brush,
            link_brush
        ) {
            this.handle_layout_update(layout);
            this.refresh_runtime_theme_if_changed();
        }
        Grid {
            rows: [crate::core::layout::GridLength::Star(1.0)]
            columns: [crate::core::layout::GridLength::Star(1.0)]
            ContentPresenter {
                visibility: crate::core::layout::Visibility::Collapsed
            }
            DockRuntimeHost {
                content: runtime_surface
            }
        }
    }),
}

fn invalidate_visual_subtree(node: &Rc<dyn UIElementExt>) {
    node.invalidate_measure();
    for child in node.visual_children() {
        invalidate_visual_subtree(&child);
    }
}

fn visual_tree_root(node: &Rc<dyn UIElementExt>) -> Rc<dyn UIElementExt> {
    let mut root = Rc::clone(node);
    while let Some(parent) = root.visual_parent() {
        root = parent;
    }
    root
}

#[cfg_attr(test, allow(dead_code))]
#[derive(Clone, Copy)]
pub(crate) enum DockTabContextAction {
    Close,
    CloseOthers,
    CloseTabsToLeft,
    CloseTabsToRight,
    Float,
    Pin,
}

#[elwindui::component]
impl DockingControl {}

impl DockingControl {
    /// Creates a docking control with an empty layout until authored content is attached.
    pub fn new_docking() -> Rc<Self> {
        Self::new()
    }

    /// Installs the callback raised once for each committed user layout change.
    pub fn set_on_layout_change(&self, callback: Box<dyn Fn(DockLayoutModel)>) {
        self.set_layout_change_callback(Some(Rc::from(callback)));
    }

    /// Installs the hook that chooses how a group the runtime creates (by a drop, float or unpin)
    /// is presented, like WinUI.Dock's `IDockAdapter.OnCreated`. It runs once per generated
    /// group, the first time the runtime realizes it, with the Document that created it.
    /// Without a hook generated groups use [`crate::DockGroupOptions::default`].
    pub fn set_on_group_created(
        &self,
        callback: Box<dyn Fn(&crate::DockGroupCreatedArgs) -> crate::DockGroupOptions>,
    ) {
        self.set_group_created_callback(Some(Rc::from(callback)));
    }

    pub(crate) fn generated_group_options(&self, item: &DockItemId) -> crate::DockGroupOptions {
        self.group_created_callback()
            .map(|callback| callback(&crate::DockGroupCreatedArgs { item: item.clone() }))
            .unwrap_or_default()
    }

    /// Publishes the current realized layout after a containing view has finished wiring its
    /// two-way binding. The authored default can be realized while the parent is still being
    /// constructed, before that binding callback exists.
    #[doc(hidden)]
    pub fn synchronize_layout_source(&self) {
        let model = self.attach_current_default(self.layout());
        self.set_layout(model.clone());
        if let Some(callback) = self.layout_change_callback() {
            callback(model);
        }
    }

    /// Removes the user layout-change callback.
    pub fn clear_on_layout_change(&self) {
        self.set_layout_change_callback(None);
    }

    #[cfg(test)]
    pub(crate) fn realization_for_test(
        &self,
    ) -> Option<Rc<RefCell<crate::runtime::RuntimeRealization>>> {
        self.runtime_realization()
    }

    #[cfg(test)]
    pub(crate) fn install_floating_host_factory_for_test(
        &self,
        factory: crate::runtime::FloatingHostFactory,
    ) {
        if let Some(realization) = self.runtime_realization() {
            realization
                .borrow_mut()
                .set_floating_host_factory_for_test(factory);
        }
    }

    fn capture_authored_default(&self) {
        let Some(content) = self.authored_content() else {
            return;
        };
        apply_authored_templates(content.as_ref());
        let was_empty = self.layout().is_empty();
        let mut seen_items = HashSet::new();
        let mut seen_groups = HashSet::new();
        let root = authored_node(content.as_ref(), &mut seen_items, &mut seen_groups)
            .unwrap_or_else(|| {
                panic!("DockingControl content must be DockGroup or DockSplitPanel")
            });
        let model = self.layout().attach_default(
            DefaultDockDefinition::new(Some(root))
                .with_keep_empty_groups(authored_keep_empty_groups(content.as_ref())),
        );
        let realization = Rc::new(RefCell::new(
            crate::runtime::RuntimeRealization::from_authored(
                content.as_ref(),
                self.runtime_surface(),
                crate::runtime::weak_self_from_visual_owner(self),
            )
            .unwrap_or_else(|error| panic!("invalid authored docking declaration: {error}")),
        ));
        self.set_runtime_realization(Some(realization.clone()));
        let staged = realization.borrow_mut().apply_staged(&model);
        let host_sync = match staged {
            Ok(host_sync) => host_sync,
            Err(error) => {
                realization.borrow_mut().dispose();
                if self
                    .runtime_realization()
                    .is_some_and(|current| Rc::ptr_eq(&current, &realization))
                {
                    self.set_runtime_realization(None);
                }
                panic!("failed to realize authored docking declaration: {error}");
            }
        };
        self.set_runtime_theme_signature(Some(self.current_runtime_theme_signature()));
        self.bind_registration_callbacks(content.as_ref());
        self.set_last_applied_model(model.clone());
        self.set_layout(model.clone());
        if was_empty && !self.initial_publication_done() {
            self.set_initial_publication_done(true);
            if let Some(callback) = self.layout_change_callback() {
                callback(model.clone());
            }
        }
        self.finalize_staged_host_sync(Some(realization), &model, Some(host_sync));
    }

    pub(crate) fn authored_content(&self) -> Option<Rc<dyn UIElementExt>> {
        self.__content_opt()
    }

    fn current_runtime_theme_signature(&self) -> RuntimeThemeSignature {
        RuntimeThemeSignature {
            primary: self.primary_brush(),
            secondary: self.secondary_brush(),
            tertiary: self.tertiary_brush(),
            foreground: self.foreground_brush(),
            background: self.background_brush(),
            window_background: self.window_background_brush(),
            tint: self.tint_brush(),
            selection: self.selection_brush(),
            separator: self.separator_brush(),
            placeholder: self.placeholder_brush(),
            link: self.link_brush(),
        }
    }

    /// Runs the appearance-only runtime refresh after each change of the effective platform
    /// appearance (Issue #370), separate from the Theme signature refresh. The subscription lives
    /// until this control unmounts.
    fn follow_platform_appearance(&self) {
        let weak = crate::runtime::weak_self_from_visual_owner(self);
        let subscription = std::cell::RefCell::new(Some(
            crate::core::theme::observe_platform_appearance(move || {
                // Explicitly typed (issue #239): rust-analyzer cannot infer the upgraded handle here.
                let control: Option<Rc<DockingControl>> = weak.upgrade();
                if let Some(control) = control
                    && let Some(realization) = control.runtime_realization()
                {
                    realization.borrow().refresh_appearance();
                }
            }),
        ));
        self.add_unmount_hook(Box::new(move || {
            subscription.borrow_mut().take();
        }));
    }

    fn refresh_runtime_theme_if_changed(&self) {
        self.refresh_runtime_theme_for_signature(self.current_runtime_theme_signature());
    }

    fn refresh_runtime_theme_for_signature(&self, signature: RuntimeThemeSignature) {
        let Some(realization) = self.runtime_realization() else {
            return;
        };
        if self.runtime_theme_signature().as_ref() == Some(&signature) {
            return;
        }
        self.set_runtime_theme_signature(Some(signature));
        realization.borrow().refresh_theme();
    }

    #[cfg(test)]
    pub(crate) fn refresh_runtime_theme_for_test(&self, change_primary: bool) {
        let mut signature = self.current_runtime_theme_signature();
        if change_primary {
            signature.primary = if signature.primary == crate::core::theme::BrushStyle::Primary {
                crate::core::theme::BrushStyle::Secondary
            } else {
                crate::core::theme::BrushStyle::Primary
            };
        }
        self.refresh_runtime_theme_for_signature(signature);
    }

    #[cfg(test)]
    pub(crate) fn has_runtime_theme_signature_for_test(&self) -> bool {
        self.runtime_theme_signature().is_some()
    }

    fn apply_model(
        &self,
        model: DockLayoutModel,
    ) -> Result<
        (
            Option<Rc<RefCell<crate::runtime::RuntimeRealization>>>,
            Option<crate::runtime::PreparedFloatingHostSync>,
        ),
        DockLayoutError,
    > {
        let runtime_before = self.runtime_realization();
        let host_sync = runtime_before
            .as_ref()
            .map(|realization| realization.borrow_mut().apply_staged(&model))
            .transpose()?;
        self.set_last_applied_model(model.clone());
        self.set_layout(model.clone());
        Ok((runtime_before, host_sync))
    }

    fn finalize_staged_host_sync(
        &self,
        runtime_before: Option<Rc<RefCell<crate::runtime::RuntimeRealization>>>,
        expected_model: &DockLayoutModel,
        host_sync: Option<crate::runtime::PreparedFloatingHostSync>,
    ) {
        let Some(host_sync) = host_sync else {
            return;
        };
        let runtime_is_current = runtime_before.as_ref().is_some_and(|runtime| {
            self.runtime_realization()
                .is_some_and(|current| Rc::ptr_eq(runtime, &current))
        });
        if runtime_is_current && self.last_applied_model().is_same_with_sizes(expected_model) {
            runtime_before
                .expect("runtime was present when the staged model was prepared")
                .borrow_mut()
                .commit_floating_host_sync(host_sync);
        } else {
            // A callback or generated source update may have replaced the owner/runtime before
            // the native resources were committed. They belong to the abandoned transaction.
            host_sync.abort();
        }
    }

    /// Ends the drag in progress. Every change of the layout's structure, selection or open pane
    /// calls this first, whoever made it: what the drag hid is rebuilt from the changed model.
    fn end_document_drag(&self) {
        if let Some(realization) = self.runtime_realization() {
            realization.borrow_mut().end_drag();
        }
    }

    fn commit_user_model(&self, model: DockLayoutModel) -> Result<(), DockLayoutError> {
        self.end_document_drag();
        let (runtime_before, host_sync) = self.apply_model(model.clone())?;
        if let Some(callback) = self.layout_change_callback() {
            callback(model.clone());
        }
        self.finalize_staged_host_sync(runtime_before, &model, host_sync);
        Ok(())
    }

    fn commit_user_value_only(&self, model: DockLayoutModel) {
        self.set_last_applied_model(model.clone());
        self.set_layout(model.clone());
        if let Some(callback) = self.layout_change_callback() {
            callback(model);
        }
        self.invalidate_containing_visual_subtree();
    }

    fn commit_user_selection(&self, model: DockLayoutModel) {
        self.set_last_applied_model(model.clone());
        self.set_layout(model.clone());
        if let Some(callback) = self.layout_change_callback() {
            callback(model);
        }
    }

    fn commit_source_model(&self, model: DockLayoutModel) -> Result<(), DockLayoutError> {
        let (runtime_before, host_sync) = self.apply_model(model.clone())?;
        self.finalize_staged_host_sync(runtime_before, &model, host_sync);
        Ok(())
    }

    fn dispose_runtime(&self) {
        self.set_runtime_theme_signature(None);
        if let Some(realization) = self.runtime_realization() {
            realization.borrow_mut().dispose();
        }
        self.set_runtime_realization(None);
    }

    fn refresh_authored_registration(&self) {
        let Some(realization) = self.runtime_realization() else {
            return;
        };
        let Some(content) = self.authored_content() else {
            return;
        };
        apply_authored_templates(content.as_ref());
        let mut seen_items = HashSet::new();
        let mut seen_groups = HashSet::new();
        let root = authored_node(content.as_ref(), &mut seen_items, &mut seen_groups)
            .unwrap_or_else(|| {
                panic!("DockingControl content must be DockGroup or DockSplitPanel")
            });
        let current = self.layout();
        let model = current.attach_default(
            DefaultDockDefinition::new(Some(root))
                .with_keep_empty_groups(authored_keep_empty_groups(content.as_ref())),
        );
        let runtime_before = realization.clone();
        let host_sync = {
            let mut realization = runtime_before.borrow_mut();
            realization
                .refresh_authored(content.as_ref())
                .unwrap_or_else(|error| panic!("invalid authored docking registration: {error}"));
            realization.apply_staged(&model).unwrap_or_else(|error| {
                panic!("failed to reconcile authored docking registration: {error}")
            })
        };
        self.bind_registration_callbacks(content.as_ref());
        if !model.is_same_with_sizes(&current) {
            self.set_last_applied_model(model.clone());
            self.set_layout(model.clone());
        }
        if model != current
            && let Some(callback) = self.layout_change_callback()
        {
            callback(model.clone());
        }
        self.finalize_staged_host_sync(Some(runtime_before), &model, Some(host_sync));
    }

    fn handle_layout_update(&self, incoming: DockLayoutModel) {
        if incoming.is_same_with_sizes(&self.last_applied_model()) {
            return;
        }
        if self.applying_source() {
            self.set_pending_source(Some(incoming));
            return;
        }
        self.set_applying_source(true);
        let mut candidate = incoming;
        loop {
            if let Some(realization) = self.runtime_realization() {
                realization.borrow_mut().cancel_transient();
            }
            let normalized = self.attach_current_default(candidate);
            if let Err(error) = self.commit_source_model(normalized.clone()) {
                self.set_applying_source(false);
                panic!("failed to apply source DockLayoutModel: {error}");
            }
            let pending = self.pending_source();
            self.set_pending_source(None);
            if let Some(next) = pending {
                candidate = next;
            } else {
                break;
            }
        }
        self.set_applying_source(false);
        // A DockingControl layout update can replace several native descendants while its
        // containing view remains otherwise unchanged. In AppKit the containing layout group is
        // also responsible for repainting sibling native controls (for example, a toolbar above
        // the docking surface). Invalidate that containing subtree so those siblings get their
        // native presentation refreshed even when their measured sizes did not change.
        self.invalidate_containing_visual_subtree();
    }

    fn invalidate_containing_visual_subtree(&self) {
        if let Some(parent) = self.visual_parent() {
            let root = visual_tree_root(&parent);
            invalidate_visual_subtree(&root);
        } else {
            self.invalidate_measure();
        }
    }

    fn attach_current_default(&self, model: DockLayoutModel) -> DockLayoutModel {
        let Some(content) = self.authored_content() else {
            return model;
        };
        let mut seen_items = HashSet::new();
        let mut seen_groups = HashSet::new();
        let root = authored_node(content.as_ref(), &mut seen_items, &mut seen_groups)
            .unwrap_or_else(|| {
                panic!("DockingControl content must be DockGroup or DockSplitPanel")
            });
        model.attach_default(
            DefaultDockDefinition::new(Some(root))
                .with_keep_empty_groups(authored_keep_empty_groups(content.as_ref())),
        )
    }

    fn on_registration_changed(&self) {
        if self.registration_refreshing() {
            return;
        }
        self.set_registration_refreshing(true);
        self.refresh_authored_registration();
        self.set_registration_refreshing(false);
    }

    fn bind_registration_callbacks(&self, root: &dyn UIElementExt) {
        let weak = crate::runtime::weak_self_from_visual_owner(self);
        if let Some(group) = root.as_any().downcast_ref::<crate::DockGroup>() {
            let weak_group: Weak<crate::DockingControl> = weak.clone();
            group.bind_registration_callback(Some(Rc::new(move || {
                let owner: Option<Rc<crate::DockingControl>> = weak_group.upgrade();
                if let Some(owner) = owner {
                    owner.on_registration_changed();
                }
            })));
            for item in group.authored_children() {
                let weak_item: Weak<crate::DockingControl> = weak.clone();
                item.bind_registration_callback(Some(Rc::new(move || {
                    let owner: Option<Rc<crate::DockingControl>> = weak_item.upgrade();
                    if let Some(owner) = owner {
                        owner.on_registration_changed();
                    }
                })));
            }
        } else if let Some(panel) = root.as_any().downcast_ref::<crate::DockSplitPanel>() {
            let weak_panel: Weak<crate::DockingControl> = weak.clone();
            panel.bind_registration_callback(Some(Rc::new(move || {
                let owner: Option<Rc<crate::DockingControl>> = weak_panel.upgrade();
                if let Some(owner) = owner {
                    owner.on_registration_changed();
                }
            })));
            for child in panel.authored_children() {
                self.bind_registration_callbacks(child.as_ref());
            }
        }
    }

    pub(crate) fn handle_group_selected(&self, group: SnapshotGroupKey, index: usize) {
        let Some(item) = self
            .runtime_realization()
            .and_then(|realization| realization.borrow().group_item(&group, index))
        else {
            return;
        };
        let current = self.layout();
        let Ok(next) = current.with_item_activated(&item) else {
            return;
        };
        if next != current {
            self.end_document_drag();
            let fast_path = self.runtime_realization().is_some_and(|realization| {
                realization
                    .borrow_mut()
                    .apply_selection_fast_path(&next, &group, index, &item)
            });
            if fast_path {
                self.commit_user_selection(next);
            } else {
                let _ = self.commit_user_model(next);
            }
        }
    }

    /// A press inside a group (tab strip, content header or page, even when handled there)
    /// activates the group's selected Document, as WinUI.Dock does.
    pub(crate) fn handle_group_content_pressed(&self, group: SnapshotGroupKey) {
        let Some(index) = self
            .runtime_realization()
            .and_then(|realization| realization.borrow().group_selected_index(&group))
        else {
            return;
        };
        self.handle_group_selected(group, index);
    }

    pub(crate) fn handle_group_close(&self, group: SnapshotGroupKey, index: usize) {
        let Some(item) = self
            .runtime_realization()
            .and_then(|realization| realization.borrow().group_item(&group, index))
        else {
            return;
        };
        let next = if let Some(realization) = self.runtime_realization() {
            realization
                .borrow_mut()
                .request_close(&self.layout(), &item)
                .ok()
        } else {
            self.layout().with_item_closed(&item).ok()
        };
        if let Some(next) = next
            && next != self.layout()
        {
            let _ = self.commit_user_model(next);
        }
    }

    pub(crate) fn handle_selected_item_close(&self, group: SnapshotGroupKey) {
        let Some(index) = self
            .runtime_realization()
            .and_then(|realization| realization.borrow().selected_group_index(&group))
        else {
            return;
        };
        self.handle_group_close(group, index);
    }

    pub(crate) fn handle_tab_context_action(&self, item: DockItemId, action: DockTabContextAction) {
        let Some(realization) = self.runtime_realization() else {
            return;
        };
        let Some((group, index)) = realization.borrow().group_for_item(&item) else {
            return;
        };
        let items = realization
            .borrow()
            .group_items_for(&group)
            .unwrap_or_default();
        match action {
            DockTabContextAction::Close => {
                if realization.borrow().can_close(&item) {
                    self.close_context_items(vec![item]);
                }
            }
            DockTabContextAction::CloseOthers => {
                let targets = items
                    .into_iter()
                    .enumerate()
                    .filter(|(candidate, _)| *candidate != index)
                    .map(|(_, item)| item)
                    .collect();
                self.close_context_items(targets);
            }
            DockTabContextAction::CloseTabsToLeft => {
                self.close_context_items(items.into_iter().take(index).collect());
            }
            DockTabContextAction::CloseTabsToRight => {
                self.close_context_items(items.into_iter().skip(index + 1).collect());
            }
            DockTabContextAction::Float => {
                if !realization.borrow().can_float(&item) {
                    return;
                }
                self.flush_pending_layout();
                let Some(bounds) = realization.borrow().context_floating_bounds(&item) else {
                    return;
                };
                let model = self.layout();
                let Ok(next) = model.with_item_moved(&item, DockPlacement::Floating { bounds })
                else {
                    return;
                };
                if next != model {
                    let _ = self.commit_user_model(next);
                }
            }
            DockTabContextAction::Pin => self.commit_pin_gesture(item),
        }
    }

    fn close_context_items(&self, items: Vec<DockItemId>) {
        let Some(realization) = self.runtime_realization() else {
            return;
        };
        let closeable = items
            .into_iter()
            .filter(|item| realization.borrow().can_close(item))
            .collect::<Vec<_>>();
        if closeable.is_empty() {
            return;
        }
        let mut next = self.layout();
        for item in closeable {
            let Ok(updated) = next.with_item_closed(&item) else {
                return;
            };
            next = updated;
        }
        if next != self.layout() {
            let _ = self.commit_user_model(next);
        }
    }

    pub(crate) fn handle_auto_hide_open(&self, item: DockItemId) {
        let current = self.layout();
        let Ok(next) = current.with_item_activated(&item) else {
            return;
        };
        self.end_document_drag();
        if next != current {
            let _ = self.commit_user_model(next);
        }
        // Also shows the pane when the model already had the item open and nothing was committed.
        // The application may have put another layout in place during the commit.
        if self.layout().is_auto_hide_open(&item)
            && let Some(realization) = self.runtime_realization()
        {
            realization.borrow_mut().open_auto_hide(item);
        }
    }

    pub(crate) fn handle_auto_hide_dismissed(&self, item: DockItemId) {
        let current = self.layout();
        let next = current.with_auto_hide_dismissed(&item);
        if next != current {
            let _ = self.commit_user_model(next);
        }
    }

    pub(crate) fn handle_selected_item_pin(&self, group: SnapshotGroupKey) {
        if let Some(item) = self.selected_item_of(&group) {
            self.commit_pin_gesture(item);
        }
    }

    pub(crate) fn selected_item_of(&self, group: &SnapshotGroupKey) -> Option<DockItemId> {
        let realization = self.runtime_realization()?;
        realization.borrow().selected_group_item(group)
    }

    pub(crate) fn handle_tab_drag_started(
        &self,
        group: SnapshotGroupKey,
        args: TabDragStartedEventArgs,
    ) {
        let Some(item) = self
            .runtime_realization()
            .and_then(|realization| realization.borrow().group_item(&group, args.index))
        else {
            return;
        };
        self.handle_document_drag_started(item, args.position);
    }

    pub(crate) fn handle_tab_drag_moved(
        &self,
        group: SnapshotGroupKey,
        args: TabDragMovedEventArgs,
    ) {
        self.update_document_drag_target(args.screen_position, args.position);
        let _ = group;
    }

    pub(crate) fn handle_tab_drag_completed(
        &self,
        _group: SnapshotGroupKey,
        args: TabDragCompletedEventArgs,
    ) {
        self.complete_document_drag(args.position, args.screen_position, args.canceled);
    }

    pub(crate) fn handle_auto_hide_drag_started(&self, item: DockItemId, event: PointerEventArgs) {
        self.flush_pending_layout();
        let Some(realization) = self.runtime_realization() else {
            return;
        };
        let mut realization = realization.borrow_mut();
        if realization
            .begin_drag(&self.layout(), item.clone(), event.position)
            .is_ok()
        {
            realization.dismiss_auto_hide_for_drag(&item);
        }
    }

    pub(crate) fn handle_auto_hide_drag_moved(&self, _item: DockItemId, event: PointerEventArgs) {
        self.update_document_drag_target(event.screen_position, event.position);
    }

    pub(crate) fn handle_auto_hide_drag_completed(
        &self,
        item: DockItemId,
        event: PointerEventArgs,
        canceled: bool,
    ) {
        self.complete_document_drag(event.position, event.screen_position, canceled);
        // The pane closed when the drag began. If the drag moved nothing, it stays closed, and the
        // model follows. The pane is still shown when no drag began, because the item may not be
        // docked, or when the application took the drop back.
        let shown = self
            .runtime_realization()
            .is_some_and(|realization| realization.borrow().shows_auto_hide(&item));
        if !shown && self.layout().is_auto_hide_open(&item) {
            self.handle_auto_hide_dismissed(item);
        }
    }

    /// Runs the layout that is still pending on any surface. An input event may arrive before the
    /// layout that the last change asked for, so every gesture that reads arranged geometry calls
    /// this first.
    fn flush_pending_layout(&self) {
        let surfaces: Vec<Rc<dyn UIElementExt>> = self
            .runtime_realization()
            .map(|realization| realization.borrow().live_surfaces())
            .unwrap_or_default();
        for surface in surfaces {
            surface.flush_interactive_relayout();
        }
    }

    fn handle_document_drag_started(&self, item: DockItemId, position: Point) {
        self.flush_pending_layout();
        if let Some(realization) = self.runtime_realization() {
            let result = realization
                .borrow_mut()
                .begin_drag(&self.layout(), item, position);
            if std::env::var_os("ELWINDUI_PERF_TRACE").is_some() {
                eprintln!("[docking] drag_begin={result:?}");
            }
        }
    }

    fn update_document_drag_target(&self, screen_position: Option<Point>, position: Point) {
        self.flush_pending_layout();
        if let Some(realization) = self.runtime_realization() {
            let mut realization = realization.borrow_mut();
            let resolution = realization.resolve_drop(screen_position, position);
            if std::env::var_os("ELWINDUI_PERF_TRACE").is_some() {
                eprintln!(
                    "[docking] drag_move position={position:?} screen={screen_position:?} hovered={:?} target={:?}",
                    resolution.as_ref().and_then(|r| r.hovered_group),
                    resolution
                        .as_ref()
                        .and_then(|r| r.target.as_ref())
                        .map(|t| t.target)
                );
            }
            let Some(resolution) = resolution else {
                realization.clear_drag_target();
                return;
            };
            if let Some(target) = &resolution.target {
                let _ = realization.preview_drag(&self.layout(), target, 1.0);
            }
            realization.show_drag_targets(
                &resolution.root,
                resolution.hovered_group,
                resolution.target.as_ref().map(|target| target.target),
            );
        }
    }

    fn complete_document_drag(
        &self,
        position: Point,
        screen_position: Option<Point>,
        canceled: bool,
    ) {
        let Some(realization) = self.runtime_realization() else {
            return;
        };
        if canceled {
            realization.borrow_mut().end_drag();
            return;
        }
        self.flush_pending_layout();
        let target = realization
            .borrow()
            .target_for_drop(screen_position, position);
        if let Some(target) = target {
            let next = {
                let mut current = realization.borrow_mut();
                let _ = current.preview_drag(&self.layout(), &target, 1.0);
                let root_side = match target.target {
                    crate::DockTarget::DockLeft => Some(crate::DockSide::Left),
                    crate::DockTarget::DockTop => Some(crate::DockSide::Top),
                    crate::DockTarget::DockRight => Some(crate::DockSide::Right),
                    crate::DockTarget::DockBottom => Some(crate::DockSide::Bottom),
                    _ => None,
                };
                if let (Some(side), Some(item)) = (root_side, current.drag_item()) {
                    current.set_preferred_side(item, side);
                }
                current.commit_drag(&self.layout())
            };
            if let Some(next) = next
                && next != self.layout()
            {
                let _ = self.commit_user_model(next);
            }
            return;
        }
        let Some(screen) = screen_position else {
            realization.borrow_mut().end_drag();
            return;
        };
        let item = realization.borrow().drag_item();
        let geometry = realization.borrow().drag_source_geometry();
        let (Some(item), Some(geometry)) = (item, geometry) else {
            realization.borrow_mut().end_drag();
            return;
        };
        let Some(bounds) = floating_bounds(&geometry, screen) else {
            realization.borrow_mut().end_drag();
            return;
        };
        if !realization.borrow().can_float(&item) {
            realization.borrow_mut().end_drag();
            return;
        }
        let next = {
            let mut current = realization.borrow_mut();
            let Ok(next) = current.floating_candidate(&self.layout(), bounds) else {
                current.end_drag();
                return;
            };
            next
        };
        let result = self.commit_user_model(next);
        if std::env::var_os("ELWINDUI_PERF_TRACE").is_some() {
            eprintln!("[docking] floating_commit={result:?}");
        }
        realization.borrow_mut().end_drag();
    }

    pub(crate) fn handle_auto_hide_close(&self, item: DockItemId) {
        let Some(realization) = self.runtime_realization() else {
            return;
        };
        let next = realization
            .borrow_mut()
            .request_close(&self.layout(), &item)
            .ok();
        if let Some(next) = next
            && next != self.layout()
        {
            let _ = self.commit_user_model(next);
        }
    }

    pub(crate) fn handle_splitter_started(
        &self,
        address: SplitAddress,
        boundary: usize,
        grid: Rc<Grid>,
        args: GridSplitterResizeStartedEventArgs,
    ) -> bool {
        let orientation = match args.direction {
            GridResizeDirection::Columns => crate::Orientation::Horizontal,
            GridResizeDirection::Rows => crate::Orientation::Vertical,
            GridResizeDirection::Auto => return false,
        };
        self.runtime_realization().is_some_and(|realization| {
            realization
                .borrow_mut()
                .begin_splitter(address, boundary, grid, orientation)
        })
    }

    pub(crate) fn handle_splitter_completed(&self, args: GridSplitterResizeCompletedEventArgs) {
        let Some(realization) = self.runtime_realization() else {
            return;
        };
        let next = realization.borrow_mut().finish_splitter(
            &self.layout(),
            args.canceled,
            args.cumulative_delta,
        );
        if args.canceled {
            return;
        }
        if let Some(next) = next
            && next != self.layout()
        {
            self.commit_user_value_only(next);
        }
    }

    pub(crate) fn handle_floating_close_host(&self, host_id: FloatingHostId) -> bool {
        let Some(realization) = self.runtime_realization() else {
            return false;
        };
        let Some(index) = realization.borrow().floating_root_index(host_id) else {
            return false;
        };
        let current = self.layout();
        let items = current.floating_item_ids(index);
        if items.is_empty() || !realization.borrow().all_closeable(&items) {
            return true;
        }
        if !realization
            .borrow_mut()
            .begin_native_floating_close(host_id)
        {
            return true;
        }

        let mut next = current.clone();
        for item in &items {
            let Ok(updated) = next.with_item_closed(item) else {
                realization
                    .borrow_mut()
                    .cancel_native_floating_close(host_id);
                return true;
            };
            next = updated;
        }
        let Ok(next_without_empty_host) = next.without_empty_floating_root(index) else {
            realization
                .borrow_mut()
                .cancel_native_floating_close(host_id);
            return true;
        };
        next = next_without_empty_host;
        if next == current {
            realization
                .borrow_mut()
                .cancel_native_floating_close(host_id);
            return false;
        }

        #[cfg(all(target_os = "macos", not(test)))]
        {
            let weak_owner = crate::runtime::weak_self_from_visual_owner(self);
            elwindui::core::task::spawn_local(async move {
                // AppKit's close delegate calls this handler before the native window starts its
                // close transaction. Let that callback return first; otherwise the main host can
                // reconcile its sibling native islands while AppKit still owns the closing host.
                wait_for_next_ui_turn().await;
                let Some(owner) = weak_owner.upgrade() else {
                    return;
                };
                if owner.layout() != current {
                    owner.runtime_realization().map(|realization| {
                        realization
                            .borrow_mut()
                            .cancel_native_floating_close(host_id)
                    });
                    return;
                }
                match owner.commit_user_model(next) {
                    Ok(())
                        if owner.runtime_realization().is_some_and(|realization| {
                            realization.borrow().floating_root_index(host_id).is_none()
                        }) => {}
                    Ok(()) | Err(_) => {
                        if let Some(realization) = owner.runtime_realization() {
                            realization
                                .borrow_mut()
                                .cancel_native_floating_close(host_id);
                        }
                    }
                }
            });
            false
        }

        #[cfg(any(not(target_os = "macos"), test))]
        match self.commit_user_model(next) {
            Ok(()) if realization.borrow().floating_root_index(host_id).is_none() => false,
            Ok(()) | Err(_) => {
                realization
                    .borrow_mut()
                    .cancel_native_floating_close(host_id);
                true
            }
        }
    }

    pub(crate) fn handle_floating_bounds_changed(
        &self,
        host_id: FloatingHostId,
        bounds: crate::Rect,
    ) {
        let Some(realization) = self.runtime_realization() else {
            return;
        };
        let index = {
            // AppKit may synchronously report the bounds while a native host sync still holds
            // the realization mutably. That callback is part of the sync transaction and must not
            // recursively borrow the same RefCell.
            let Ok(realization) = realization.try_borrow() else {
                return;
            };
            if realization.native_bounds_syncing() {
                return;
            }
            realization.floating_root_index(host_id)
        };
        let Some(index) = index else {
            return;
        };
        if !realization
            .borrow_mut()
            .note_native_bounds_changed(host_id, bounds)
        {
            return;
        }
        let model = self.layout();
        let Ok(next) = model.with_floating_bounds(index, bounds) else {
            return;
        };
        if next != model {
            let _ = self.commit_user_model(next);
        }
    }

    pub(crate) fn handle_pin_gesture(&self, root: RootKind) {
        let model = self.layout();
        let item = self
            .runtime_realization()
            .and_then(|realization| realization.borrow().open_auto_hide_item_on(&root))
            .or_else(|| model.selected_item_id());
        let Some(item) = item else {
            return;
        };
        self.commit_pin_gesture(item);
    }

    fn commit_pin_gesture(&self, item: DockItemId) {
        self.flush_pending_layout();
        let model = self.layout();
        let Some(realization) = self.runtime_realization() else {
            return;
        };
        if !realization.borrow().can_pin(&item) {
            return;
        }
        let next = if model.is_item_auto_hidden(&item) {
            // Unpinning docks the item to the root edge of its strip's side and activates it,
            // remembering that side for the next pin (`docking_spec.md`).
            let Some((root, side)) = realization.borrow().auto_hide_location(&item) else {
                return;
            };
            realization
                .borrow_mut()
                .set_preferred_side(item.clone(), side);
            model
                .with_item_moved_internal(
                    &item,
                    crate::model::InternalDockPlacement::RootEdge {
                        root,
                        side,
                        weight: 1.0,
                    },
                )
                .and_then(|moved| moved.with_item_activated(&item))
        } else {
            let Some(side) = realization.borrow().pin_side(&item) else {
                return;
            };
            realization.borrow_mut().request_pin(&model, &item, side)
        };
        if let Ok(next) = next
            && next != model
        {
            let _ = self.commit_user_model(next);
        }
    }
}

fn floating_bounds(source: &DragSourceGeometry, screen_position: Point) -> Option<crate::Rect> {
    if !source.source_bounds_host.x.is_finite()
        || !source.source_bounds_host.y.is_finite()
        || !source.source_bounds_host.width.is_finite()
        || !source.source_bounds_host.height.is_finite()
        || source.source_bounds_host.width < 0.0
        || source.source_bounds_host.height < 0.0
        || !source.pointer_offset.x.is_finite()
        || !source.pointer_offset.y.is_finite()
        || !screen_position.x.is_finite()
        || !screen_position.y.is_finite()
    {
        return None;
    }
    let width = FLOATING_DEFAULT_EXTENT.max(FLOATING_MIN_WIDTH);
    let height = FLOATING_DEFAULT_EXTENT.max(FLOATING_MIN_HEIGHT);
    // Keep the grabbed point inside the new window even when the source group was larger.
    let offset_x = source.pointer_offset.x.clamp(0.0, width);
    let offset_y = source.pointer_offset.y.clamp(0.0, height);
    let bounds = crate::Rect {
        x: screen_position.x - offset_x,
        y: screen_position.y - offset_y,
        width,
        height,
    };
    (bounds.x.is_finite()
        && bounds.y.is_finite()
        && bounds.width.is_finite()
        && bounds.height.is_finite()
        && bounds.width >= FLOATING_MIN_WIDTH
        && bounds.height >= FLOATING_MIN_HEIGHT)
        .then_some(bounds)
}

#[cfg(test)]
pub(crate) fn floating_bounds_for_test(
    source: &DragSourceGeometry,
    screen_position: Point,
) -> Option<crate::Rect> {
    floating_bounds(source, screen_position)
}

fn authored_node(
    element: &dyn UIElementExt,
    seen_items: &mut HashSet<DockItemId>,
    seen_groups: &mut HashSet<crate::DockGroupId>,
) -> Option<Node> {
    if let Some(group) = element.as_any().downcast_ref::<crate::DockGroup>() {
        let id = group.id_value();
        assert!(!id.as_ref().is_empty(), "DockGroupId must not be empty");
        assert!(
            seen_groups.insert(id.clone()),
            "duplicate DockGroupId: {id}"
        );
        let children = group.authored_children();
        let items = children
            .iter()
            .map(|item| {
                let id = item.id_value();
                assert!(!id.as_ref().is_empty(), "DockItemId must not be empty");
                assert!(seen_items.insert(id.clone()), "duplicate DockItemId: {id}");
                id
            })
            .collect::<Vec<_>>();
        let selected = items.first().cloned();
        return Some(Node::Group {
            group: crate::model::InternalDockGroupKey::Authored(id),
            items,
            selected,
            size: Default::default(),
        });
    }
    if let Some(split) = element.as_any().downcast_ref::<crate::DockSplitPanel>() {
        let mut children = Vec::new();
        for child in split.authored_children() {
            let weight = if let Some(group) = child.as_any().downcast_ref::<crate::DockGroup>() {
                group.weight_value()
            } else if let Some(nested) = child.as_any().downcast_ref::<crate::DockSplitPanel>() {
                nested.weight_value()
            } else {
                panic!("DockSplitPanel children must be DockGroup or DockSplitPanel");
            };
            assert!(
                weight.is_finite() && weight > 0.0,
                "Dock declaration weight must be finite and positive"
            );
            let node = authored_node(child.as_ref(), seen_items, seen_groups)
                .unwrap_or_else(|| panic!("invalid DockSplitPanel child"));
            children.push(crate::model::WeightedNode { weight, node });
        }
        assert!(
            !children.is_empty(),
            "DockSplitPanel must have at least one child"
        );
        return Some(Node::Split {
            orientation: split.orientation_value(),
            children,
            size: Default::default(),
        });
    }
    None
}

fn authored_keep_empty_groups(element: &dyn UIElementExt) -> BTreeSet<crate::DockGroupId> {
    fn collect(element: &dyn UIElementExt, groups: &mut BTreeSet<crate::DockGroupId>) {
        if let Some(group) = element.as_any().downcast_ref::<crate::DockGroup>() {
            if group.show_when_empty_value() {
                groups.insert(group.id_value());
            }
        } else if let Some(split) = element.as_any().downcast_ref::<crate::DockSplitPanel>() {
            for child in split.authored_children() {
                collect(child.as_ref(), groups);
            }
        }
    }
    let mut groups = BTreeSet::new();
    collect(element, &mut groups);
    groups
}

fn apply_authored_templates(element: &dyn UIElementExt) {
    element.apply_template();
    if let Some(group) = element.as_any().downcast_ref::<crate::DockGroup>() {
        for item in group.authored_children() {
            item.apply_template();
        }
    } else if let Some(panel) = element.as_any().downcast_ref::<crate::DockSplitPanel>() {
        for child in panel.authored_children() {
            apply_authored_templates(child.as_ref());
        }
    }
}
