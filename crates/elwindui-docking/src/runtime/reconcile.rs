//! Reconciliation boundary between the value model and stable runtime item wrappers.

use crate::core::base::{Point, Rect, Size};
use crate::core::graphics::{Color, FontWeight};
use crate::core::input::PointerEventArgs;
use crate::core::layout::{GridLength, GridTrackConstraint, VerticalAlignment, Visibility};
use crate::core::theme::BrushStyle;
use crate::core::ui::{
    Grid, GridExt, LayoutExt, ShapeExt, TextBlock, TextBlockExt, TextStyleOwner, UIElementExt,
};
#[cfg(all(not(test), any(target_os = "macos", target_os = "windows")))]
use crate::core::ui::{MenuExt, MenuItemExt};
use crate::model::{RootKind, SplitAddress};
use crate::snapshot::{SnapshotAutoHideEntry, SnapshotGroupKey, SnapshotNode, SnapshotOrientation};
use crate::{
    DockGroup, DockGroupId, DockItem, DockItemId, DockLayoutError, DockLayoutModel, DockSide,
    DockSplitPanel,
};
use elwindui_custom_controls::{
    CloseButtonPresentation, CustomTabView, CustomTabViewExt, CustomTabViewItem,
    CustomTabViewItemExt, GridSplitterResizeCompletedEventArgs, GridSplitterResizeStartedEventArgs,
    TabItemPointerEvent, TabStripPosition,
};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::rc::Weak;

use super::auto_hide::on_click;
use super::drag::{DragSession, DragSourceGeometry, ResolvedDockTarget};
#[cfg(test)]
use super::floating_window::FloatingHostFactory;
use super::floating_window::{FloatingHostId, FloatingHostRegistry, PreparedFloatingHostSync};
use super::group_view::replace_group_items;
use super::metrics::{
    CONTENT_HEADER_HEIGHT, SPLITTER_HIT_SIZE, TAB_INSERTION_MARKER_WIDTH, TITLE_BUTTON_SIZE,
};
use super::overlay::{group_target_rect, root_target_rect};
use super::split_view::SplitterSession;
use super::splitter_host::SplitterHost;
use super::surface_registry::SurfaceRegistry;
use super::surface_view::{DockSurfaceView, SurfaceRuntime};
use super::themed_brush;
use elwindui_custom_controls::{ChromeIcon, chrome_icon};

/// Stable registration-to-presentation map for one authored docking surface.
///
/// The map owns one `CustomTabViewItem` per authored `DockItem`. A layout reconciliation only
/// changes the parent tab view; it never reconstructs the page wrapper. This is the ownership
/// boundary that prevents a selected tab, floating host, and auto-hide overlay from each creating
/// a second logical page owner.
#[derive(Default)]
pub(crate) struct StableItemRegistry {
    items: BTreeMap<DockItemId, Rc<DockItem>>,
    wrappers: BTreeMap<DockItemId, Rc<CustomTabViewItem>>,
    group_positions: BTreeMap<DockGroupId, TabStripPosition>,
    group_compact_tabs: BTreeMap<DockGroupId, bool>,
    group_show_when_empty: BTreeMap<DockGroupId, bool>,
    group_extents: BTreeMap<DockGroupId, crate::DockSize>,
}

/// Inherits a split panel's cross-axis extent into a child that does not set one.
fn inherit_cross_extent(own: crate::DockSize, parent: crate::DockSize) -> crate::DockSize {
    crate::DockSize {
        width: own.width.or(parent.width),
        height: own.height.or(parent.height),
        ..own
    }
}

impl StableItemRegistry {
    pub(crate) fn from_authored(root: &dyn UIElementExt) -> Result<Self, DockLayoutError> {
        let mut registry = Self::default();
        registry.refresh_authored(root)?;
        Ok(registry)
    }

    /// Reconciles registration changes while retaining wrappers for IDs that still exist.
    pub(crate) fn refresh_authored(
        &mut self,
        root: &dyn UIElementExt,
    ) -> Result<(), DockLayoutError> {
        let mut items = BTreeMap::new();
        let mut groups = BTreeMap::new();
        let mut compact_tabs = BTreeMap::new();
        let mut show_when_empty = BTreeMap::new();
        let mut extents = BTreeMap::new();
        collect_authored(
            root,
            &mut items,
            &mut groups,
            &mut compact_tabs,
            &mut show_when_empty,
            &mut extents,
            crate::DockSize::default(),
        )?;

        let removed = self
            .items
            .keys()
            .filter(|id| !items.contains_key(*id))
            .cloned()
            .collect::<Vec<_>>();
        for id in removed {
            self.items.remove(&id);
            self.wrappers.remove(&id);
        }

        for (id, item) in items {
            let wrapper = self
                .wrappers
                .entry(id.clone())
                .or_insert_with(|| item.to_tab_item());
            // Metadata may be reactive even when the identity is not. Updating the existing
            // wrapper is safe because its ContentControl content remains the same logical slot.
            wrapper.set_header(item.title_value());
            wrapper.set_icon(item.icon_value());
            wrapper.set_closable(item.can_close_value());
            // Page replacement is deliberately not a registration-time operation. Keeping the
            // existing wrapper content untouched preserves page identity and avoids an implicit
            // unmount/remount during metadata-only authored refreshes.
            self.items.insert(id, item);
        }
        self.group_positions = groups;
        self.group_compact_tabs = compact_tabs;
        self.group_show_when_empty = show_when_empty;
        self.group_extents = extents;
        Ok(())
    }

    pub(crate) fn group_extent(&self, id: &DockGroupId) -> crate::DockSize {
        self.group_extents.get(id).copied().unwrap_or_default()
    }

    pub(crate) fn wrapper(&self, id: &DockItemId) -> Option<Rc<CustomTabViewItem>> {
        self.wrappers.get(id).cloned()
    }

    pub(crate) fn group_position(&self, id: &DockGroupId) -> TabStripPosition {
        self.group_positions
            .get(id)
            .copied()
            .unwrap_or(TabStripPosition::Top)
    }

    pub(crate) fn group_compact_tabs(&self, id: &DockGroupId) -> bool {
        self.group_compact_tabs.get(id).copied().unwrap_or(false)
    }

    pub(crate) fn group_show_when_empty(&self, id: &DockGroupId) -> bool {
        self.group_show_when_empty.get(id).copied().unwrap_or(false)
    }
}

fn collect_authored(
    node: &dyn UIElementExt,
    items: &mut BTreeMap<DockItemId, Rc<DockItem>>,
    groups: &mut BTreeMap<DockGroupId, TabStripPosition>,
    compact_tabs: &mut BTreeMap<DockGroupId, bool>,
    show_when_empty: &mut BTreeMap<DockGroupId, bool>,
    extents: &mut BTreeMap<DockGroupId, crate::DockSize>,
    inherited: crate::DockSize,
) -> Result<(), DockLayoutError> {
    if let Some(group) = node.as_any().downcast_ref::<DockGroup>() {
        let id = group.id_value();
        if id.as_ref().is_empty()
            || groups
                .insert(id.clone(), group.tab_strip_position_value())
                .is_some()
        {
            return Err(DockLayoutError::InvalidSnapshot {
                reason: format!("duplicate or empty authored DockGroupId: {id}"),
            });
        }
        compact_tabs.insert(id.clone(), group.compact_tabs_value());
        show_when_empty.insert(id.clone(), group.show_when_empty_value());
        extents.insert(
            id.clone(),
            inherit_cross_extent(group.dock_size_value().sanitized(), inherited),
        );
        for item in group.authored_children() {
            let item_id = item.id_value();
            if item_id.as_ref().is_empty() || items.insert(item_id.clone(), item).is_some() {
                return Err(DockLayoutError::InvalidSnapshot {
                    reason: format!("duplicate or empty authored DockItemId: {item_id}"),
                });
            }
        }
        return Ok(());
    }
    if let Some(panel) = node.as_any().downcast_ref::<DockSplitPanel>() {
        // Children of a split span its cross axis, so they inherit only that cross-axis size:
        // a horizontal panel's height, or a vertical panel's width.
        let panel_extent = inherit_cross_extent(panel.dock_size_value().sanitized(), inherited);
        let inherited = match panel.orientation_value() {
            crate::Orientation::Horizontal => crate::DockSize {
                height: panel_extent.height,
                ..crate::DockSize::default()
            },
            crate::Orientation::Vertical => crate::DockSize {
                width: panel_extent.width,
                ..crate::DockSize::default()
            },
        };
        for child in panel.authored_children() {
            collect_authored(
                child.as_ref(),
                items,
                groups,
                compact_tabs,
                show_when_empty,
                extents,
                inherited,
            )?;
        }
        return Ok(());
    }
    Err(DockLayoutError::InvalidSnapshot {
        reason: "authored docking root contains an unsupported element".to_owned(),
    })
}

/// The private realization tree kept by `DockingControl`.
pub(crate) enum RuntimeNode {
    Group {
        host: Rc<Grid>,
    },
    Split {
        children: Vec<RuntimeNode>,
        grid: Rc<Grid>,
        orientation: SnapshotOrientation,
    },
}

/// A fixed column that drops divided.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Column {
    /// Tells columns apart: the number of the first group a drop made in it.
    id: u64,
    extent: f32,
}

/// For two groups of one tree, in order, the orientation of the split that separates them.
type GroupRelations = BTreeMap<(SnapshotGroupKey, SnapshotGroupKey), SnapshotOrientation>;

/// Adds the relations within `node` and returns its groups in order.
fn add_group_relations(
    node: &SnapshotNode,
    relations: &mut GroupRelations,
) -> Vec<SnapshotGroupKey> {
    let SnapshotNode::Split {
        orientation,
        children,
    } = node
    else {
        let SnapshotNode::Group { group, .. } = node else {
            return Vec::new();
        };
        return vec![group.clone()];
    };
    let mut before: Vec<SnapshotGroupKey> = Vec::new();
    for child in children {
        let groups = add_group_relations(&child.node, relations);
        for first in &before {
            for second in &groups {
                relations.insert((first.clone(), second.clone()), *orientation);
            }
        }
        before.extend(groups);
    }
    before
}

/// Whether a split's children are stacked across the axis (`width` = true) instead of along it.
fn is_across(orientation: SnapshotOrientation, width: bool) -> bool {
    (orientation == SnapshotOrientation::Vertical) == width
}

fn is_along(node: &RuntimeNode, width: bool) -> bool {
    matches!(node, RuntimeNode::Split { orientation, .. } if !is_across(*orientation, width))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RuntimePresentationOwner {
    Group(SnapshotGroupKey),
    AutoHide {
        root: RootKind,
    },
    FloatingGroup {
        root: usize,
        group: SnapshotGroupKey,
    },
    None,
}

struct FloatingRuntime {
    node: RuntimeNode,
    identity: Vec<SnapshotGroupKey>,
    surface: SurfaceRuntime,
}

impl RuntimeNode {
    fn element(&self) -> Rc<dyn UIElementExt> {
        match self {
            Self::Group { host, .. } => host.clone(),
            Self::Split { grid, .. } => grid.clone(),
        }
    }
}

#[derive(Clone)]
struct GroupRuntimeHost {
    container: Rc<Grid>,
    /// Content header of a bottom-tab group, placed inside the tab view's content frame like
    /// WinUI.Dock's `ContentOptions`, so the frame encloses it.
    content_header: Rc<Grid>,
    /// `content_header` plus its 1-pixel bottom separator, as WinUI.Dock's `ContentOptions` border
    /// (`BorderThickness="0,0,0,1"` in `DockStrokeDefaultBrush`).
    content_header_host: Rc<Grid>,
    content_header_rule: Rc<crate::core::ui::Rectangle>,
    title: Rc<TextBlock>,
    pin_button: Rc<Grid>,
    close_button: Rc<Grid>,
    header_drag_handlers_bound: Rc<Cell<bool>>,
}

impl GroupRuntimeHost {
    /// Appearance-only refresh (Issue #370): the caller has checked that the chrome follows the
    /// platform appearance. Repaints in place; children keep their identity.
    fn refresh_appearance(&self) {
        self.content_header
            .set_background(Some(super::dock_fill_brush()));
        super::support::repaint_hosted_icon(&self.pin_button, ChromeIcon::Pin);
        super::support::repaint_hosted_icon(&self.close_button, ChromeIcon::Close);
    }

    fn refresh_theme(&self) {
        self.content_header
            .set_background(Some(super::dock_fill_brush()));
        self.content_header_rule
            .set_fill(themed_brush(BrushStyle::Separator));
        self.title
            .set_foreground(themed_brush(BrushStyle::Foreground));
        // In place, so that a press on a button survives.
        super::support::repaint_hosted_icon(&self.pin_button, ChromeIcon::Pin);
        super::support::repaint_hosted_icon(&self.close_button, ChromeIcon::Close);
    }
}

struct PlannedGroup {
    view: Rc<CustomTabView>,
    host: GroupRuntimeHost,
    tabs: Vec<Rc<CustomTabViewItem>>,
    items: Vec<DockItemId>,
    selected: Option<DockItemId>,
    tab_position: TabStripPosition,
    compact_tabs: bool,
    title: String,
    visibility: Visibility,
    title_visibility: Visibility,
    pin_visibility: Visibility,
    close_visibility: Visibility,
}

struct PlannedSplit {
    grid: Rc<Grid>,
    splitters: Vec<Rc<SplitterHost>>,
    orientation: SnapshotOrientation,
    weights: Vec<f32>,
}

struct PlannedFloatingRuntime {
    bounds: crate::Rect,
    node: RuntimeNode,
    identity: Vec<SnapshotGroupKey>,
    surface: Rc<DockSurfaceView>,
}

/// A complete candidate realization. Planning only derives facts and constructs unattached
/// candidate controls; `commit_reconcile` is the sole place that changes visual ownership.
struct ReconcilePlan {
    snapshot: crate::snapshot::DockLayoutSnapshot,
    desired_owners: BTreeMap<DockItemId, RuntimePresentationOwner>,
    planned_groups: BTreeMap<SnapshotGroupKey, PlannedGroup>,
    planned_splits: BTreeMap<SplitAddress, PlannedSplit>,
    group_items: BTreeMap<SnapshotGroupKey, Vec<DockItemId>>,
    group_roots: BTreeMap<SnapshotGroupKey, RootKind>,
    group_selected: BTreeMap<SnapshotGroupKey, Option<DockItemId>>,
    auto_hide_roots: BTreeMap<DockItemId, (RootKind, DockSide)>,
    root: Option<RuntimeNode>,
    floating: Vec<PlannedFloatingRuntime>,
    surfaces: SurfaceRegistry,
    main_surface_child: Option<Rc<dyn UIElementExt>>,
    open_auto_hide: Vec<(RootKind, DockSide, DockItemId)>,
    host_sync: PreparedFloatingHostSync,
}

pub struct RuntimeRealization {
    registry: StableItemRegistry,
    groups: BTreeMap<SnapshotGroupKey, Rc<CustomTabView>>,
    group_hosts: BTreeMap<SnapshotGroupKey, GroupRuntimeHost>,
    group_items: BTreeMap<SnapshotGroupKey, Vec<DockItemId>>,
    group_roots: BTreeMap<SnapshotGroupKey, RootKind>,
    group_selected: BTreeMap<SnapshotGroupKey, Option<DockItemId>>,
    auto_hide_roots: BTreeMap<DockItemId, (RootKind, DockSide)>,
    auto_hide_extents: super::auto_hide::AutoHideExtentCache,
    owners: BTreeMap<DockItemId, RuntimePresentationOwner>,
    root: Option<RuntimeNode>,
    floating: Vec<FloatingRuntime>,
    splits_by_address: BTreeMap<SplitAddress, (Rc<Grid>, Vec<Rc<SplitterHost>>)>,
    drag: Option<DragSession>,
    splitter: Option<SplitterSession>,
    floating_hosts: FloatingHostRegistry,
    surfaces: SurfaceRegistry,
    main_surface: SurfaceRuntime,
    surface_root: Rc<Grid>,
    /// Runtime-only preferred auto-hide side per item: the side of its last root-edge drop or of
    /// the strip it was last unpinned from (`docking_spec.md`). Not persisted in snapshots.
    preferred_sides: BTreeMap<DockItemId, DockSide>,
    /// Runtime-only fixed extents after a splitter drag resized a fixed-size track, keyed by
    /// authored group and axis (`true` = width). Never persisted in snapshots.
    fixed_overrides: BTreeMap<(DockGroupId, bool), f32>,
    /// Runtime-only membership of groups in the fixed columns that drops divided, by axis (`true`
    /// = width). Every realized group made by a drop has an entry, `None` outside such a column; a
    /// declared group has one only as a member. Never persisted in snapshots.
    columns: BTreeMap<(SnapshotGroupKey, bool), Option<Column>>,
    /// How every two groups of one tree lie in the realized snapshot.
    group_relations: GroupRelations,
    /// Runtime-only presentation of generated groups, chosen once by the owner's
    /// `set_on_group_created` hook from the group's first Document. Never persisted in snapshots.
    generated_group_options: std::cell::RefCell<BTreeMap<u64, crate::DockGroupOptions>>,
    /// The dragged Document's tab header, hidden while its drag is active (the reference detaches
    /// the tab at drag start) and restored before the drag commits or cancels.
    drag_hidden_tab: Option<Rc<CustomTabViewItem>>,
    /// The source group's view, the dragged item's index in it and the dragged item, while the
    /// drag shows a neighbour instead (see `restore_drag_hidden_tab`). The model's selection is
    /// never changed by this.
    drag_shown_selection: Option<(Rc<CustomTabView>, usize, DockItemId)>,
    owner: Weak<crate::DockingControl>,
    reconciling: Rc<Cell<bool>>,
    native_bounds_syncing: Cell<bool>,
    #[cfg(test)]
    fail_after_reconcile_plan: bool,
    #[cfg(test)]
    full_reconcile_count: usize,
    #[cfg(test)]
    theme_refresh_count: Cell<usize>,
    #[cfg(test)]
    appearance_refresh_count: Cell<usize>,
}

/// Source updates use a latest-only queue while a realization is being applied.
#[cfg(test)]
pub(crate) struct LatestOnlyQueue {
    applying: bool,
    pending: Option<DockLayoutModel>,
}

#[cfg(test)]
impl LatestOnlyQueue {
    pub(crate) fn new() -> Self {
        Self {
            applying: false,
            pending: None,
        }
    }

    pub(crate) fn request(
        &mut self,
        current: &DockLayoutModel,
        next: DockLayoutModel,
    ) -> Option<DockLayoutModel> {
        if !self.applying && current == &next {
            return None;
        }
        if self.applying {
            self.pending = Some(next);
            None
        } else {
            self.applying = true;
            Some(next)
        }
    }

    pub(crate) fn finish(&mut self) -> Option<DockLayoutModel> {
        if let Some(next) = self.pending.take() {
            Some(next)
        } else {
            self.applying = false;
            None
        }
    }
}

impl RuntimeRealization {
    pub(crate) fn from_authored(
        root: &dyn UIElementExt,
        surface: Rc<DockSurfaceView>,
        owner: Weak<crate::DockingControl>,
    ) -> Result<Self, DockLayoutError> {
        let auto_hide_extents = super::auto_hide::AutoHideExtentCache::default();
        let main_surface = SurfaceRuntime::new(
            RootKind::Main,
            surface.clone(),
            &owner,
            auto_hide_extents.clone(),
        );
        let surface_root = surface.content_root();
        let mut surfaces = SurfaceRegistry::default();
        let surface_node: Rc<dyn UIElementExt> = surface.clone();
        surfaces.register(RootKind::Main, &surface_node);
        Ok(Self {
            registry: StableItemRegistry::from_authored(root)?,
            groups: BTreeMap::new(),
            group_hosts: BTreeMap::new(),
            group_items: BTreeMap::new(),
            group_roots: BTreeMap::new(),
            group_selected: BTreeMap::new(),
            auto_hide_roots: BTreeMap::new(),
            auto_hide_extents,
            owners: BTreeMap::new(),
            root: None,
            floating: Vec::new(),
            splits_by_address: BTreeMap::new(),
            drag: None,
            splitter: None,
            floating_hosts: FloatingHostRegistry::default(),
            surfaces,
            main_surface,
            surface_root,
            preferred_sides: BTreeMap::new(),
            fixed_overrides: BTreeMap::new(),
            columns: BTreeMap::new(),
            group_relations: GroupRelations::new(),
            generated_group_options: std::cell::RefCell::new(BTreeMap::new()),
            drag_hidden_tab: None,
            drag_shown_selection: None,
            owner,
            reconciling: Rc::new(Cell::new(false)),
            native_bounds_syncing: Cell::new(false),
            #[cfg(test)]
            fail_after_reconcile_plan: false,
            #[cfg(test)]
            full_reconcile_count: 0,
            #[cfg(test)]
            theme_refresh_count: Cell::new(0),
            #[cfg(test)]
            appearance_refresh_count: Cell::new(0),
        })
    }

    pub(crate) fn refresh_authored(
        &mut self,
        root: &dyn UIElementExt,
    ) -> Result<(), DockLayoutError> {
        self.registry.refresh_authored(root)?;
        // An authored registration change can invalidate the item or splitter captured by a
        // native gesture. Cancel both transient sessions before the next model reconciliation;
        // this is safer than allowing a stale wrapper to commit into the new registry.
        self.drag = None;
        self.restore_drag_hidden_tab();
        self.abandon_splitter();
        self.clear_previews();
        Ok(())
    }

    /// Ends a splitter drag before its split is rebuilt, on both sides: the splitter would
    /// otherwise go on writing the old tracks.
    fn abandon_splitter(&mut self) {
        if self.splitter.take().is_none() {
            return;
        }
        for (_, splitters) in self.splits_by_address.values() {
            for host in splitters {
                host.with_splitter(|splitter| splitter.abandon_resize());
            }
        }
    }

    pub(crate) fn cancel_transient(&mut self) {
        self.drag = None;
        self.restore_drag_hidden_tab();
        self.abandon_splitter();
        self.clear_previews();
    }

    /// Test-only convenience that exercises the complete staged protocol. Production callers
    /// must let `DockingControl` finalize the prepared native-host sync after owner publication.
    #[cfg(test)]
    pub(crate) fn reconcile_for_test(
        &mut self,
        model: &DockLayoutModel,
    ) -> Result<(), DockLayoutError> {
        let host_sync = self.apply_staged(model)?;
        self.commit_floating_host_sync(host_sync);
        Ok(())
    }

    pub(crate) fn apply_staged(
        &mut self,
        model: &DockLayoutModel,
    ) -> Result<PreparedFloatingHostSync, DockLayoutError> {
        let plan = self.prepare_reconcile(model)?;
        Ok(self.commit_reconcile(plan))
    }

    pub(crate) fn commit_floating_host_sync(&mut self, host_sync: PreparedFloatingHostSync) {
        self.native_bounds_syncing.set(true);
        self.floating_hosts.commit_sync(host_sync);
        self.native_bounds_syncing.set(false);
        for (index, runtime) in self.floating.iter().enumerate() {
            let title = runtime
                .identity
                .iter()
                .find_map(|group| self.group_selected.get(group).and_then(Clone::clone))
                .and_then(|item| self.registry.items.get(&item))
                .map(|item| item.title_value())
                .unwrap_or_else(|| "Floating".to_owned());
            self.floating_hosts.set_title(index, &title);
        }
    }

    pub(crate) fn native_bounds_syncing(&self) -> bool {
        self.native_bounds_syncing.get()
    }

    /// Appearance-only refresh after the effective platform appearance changed (Issue #370).
    /// Separate from [`Self::refresh_theme`]: does nothing when the application foreground is
    /// concrete, and never refreshes the tab views, which follow the appearance themselves.
    pub(crate) fn refresh_appearance(&self) {
        if !super::support::chrome_follows_platform_appearance() {
            return;
        }
        #[cfg(test)]
        self.appearance_refresh_count
            .set(self.appearance_refresh_count.get() + 1);
        self.main_surface.refresh_appearance();
        for floating in &self.floating {
            floating.surface.refresh_appearance();
        }
        for host in self.group_hosts.values() {
            host.refresh_appearance();
        }
    }

    pub(crate) fn refresh_theme(&self) {
        #[cfg(test)]
        self.theme_refresh_count
            .set(self.theme_refresh_count.get() + 1);

        self.main_surface.refresh_theme();
        for floating in &self.floating {
            floating.surface.refresh_theme();
        }
        for view in self.groups.values() {
            // The view keeps its own selection, which differs from the model's during a tab drag.
            view.refresh_theme();
        }
        for host in self.group_hosts.values() {
            host.refresh_theme();
        }
    }

    fn prepare_reconcile(
        &mut self,
        model: &DockLayoutModel,
    ) -> Result<ReconcilePlan, DockLayoutError> {
        let snapshot = model.snapshot();
        crate::snapshot::validate_snapshot(&snapshot)?;
        self.forget_replaced_groups(&snapshot);
        let desired_owners = desired_owners(&snapshot);
        let floating_count = snapshot.floating_roots.len();
        let mut auto_hide_roots = BTreeMap::new();
        for (side_index, entries) in snapshot.auto_hide.iter().enumerate() {
            let Some(side) = DockSide::ALL.get(side_index).copied() else {
                continue;
            };
            for entry in entries {
                auto_hide_roots.insert(
                    entry.item.clone(),
                    (auto_hide_root(entry, floating_count), side),
                );
            }
        }

        let mut groups = self.groups.clone();
        let mut group_hosts = self.group_hosts.clone();
        let mut planned_groups = BTreeMap::new();
        let mut planned_splits = BTreeMap::new();
        let mut group_items = BTreeMap::new();
        let mut group_roots = BTreeMap::new();
        let mut group_selected = BTreeMap::new();
        let mut used_groups = BTreeSet::new();
        let mut used_splits = BTreeSet::new();

        let root = snapshot
            .main_root
            .as_ref()
            .map(|node| {
                self.plan_node(
                    node,
                    &mut groups,
                    &mut group_hosts,
                    &mut planned_groups,
                    &mut planned_splits,
                    &mut group_items,
                    &mut group_roots,
                    &mut group_selected,
                    &mut used_groups,
                    &mut used_splits,
                    RootKind::Main,
                    &[],
                )
            })
            .transpose()?;

        let mut floating = Vec::with_capacity(snapshot.floating_roots.len());
        for (floating_index, floating_root) in snapshot.floating_roots.iter().enumerate() {
            let root_kind = RootKind::Floating(floating_index);
            let node = self.plan_node(
                &floating_root.root,
                &mut groups,
                &mut group_hosts,
                &mut planned_groups,
                &mut planned_splits,
                &mut group_items,
                &mut group_roots,
                &mut group_selected,
                &mut used_groups,
                &mut used_splits,
                root_kind.clone(),
                &[],
            )?;
            let identity = group_identity(&floating_root.root);
            let surface = self
                .floating
                .iter()
                .find(|runtime| runtime.identity == identity)
                .map(|runtime| runtime.surface.surface.clone())
                .unwrap_or_else(DockSurfaceView::empty_surface);
            floating.push(PlannedFloatingRuntime {
                bounds: floating_root.bounds.into(),
                node,
                identity,
                surface,
            });
        }

        groups.retain(|key, _| used_groups.contains(key));
        self.generated_group_options
            .borrow_mut()
            .retain(|id, _| used_groups.contains(&SnapshotGroupKey::Generated(*id)));
        group_hosts.retain(|key, _| used_groups.contains(key));
        planned_groups.retain(|key, _| used_groups.contains(key));
        planned_splits.retain(|key, _| used_splits.contains(key));

        let mut surfaces = SurfaceRegistry::default();
        for (index, runtime) in floating.iter().enumerate() {
            let surface_node: Rc<dyn UIElementExt> = runtime.surface.clone();
            surfaces.register(RootKind::Floating(index), &surface_node);
        }
        let main_surface_node: Rc<dyn UIElementExt> = self.main_surface.surface.clone();
        surfaces.register(RootKind::Main, &main_surface_node);

        let open_auto_hide = snapshot
            .auto_hide
            .iter()
            .enumerate()
            .flat_map(|(side_index, entries)| {
                let side = DockSide::ALL.get(side_index).copied();
                entries.iter().filter_map(move |entry| {
                    side.filter(|_| entry.open).map(|side| {
                        (
                            auto_hide_root(entry, floating_count),
                            side,
                            entry.item.clone(),
                        )
                    })
                })
            })
            .collect::<Vec<_>>();
        let floating_specs = floating
            .iter()
            .map(|runtime| (runtime.bounds, runtime.surface.clone()))
            .collect::<Vec<_>>();
        let host_sync = self
            .floating_hosts
            .prepare_sync(&floating_specs, &self.owner)?;

        #[cfg(test)]
        if self.fail_after_reconcile_plan {
            self.fail_after_reconcile_plan = false;
            host_sync.abort();
            return Err(DockLayoutError::InvalidSnapshot {
                reason: "injected late planning failure".to_owned(),
            });
        }

        Ok(ReconcilePlan {
            snapshot,
            desired_owners,
            planned_groups,
            planned_splits,
            group_items,
            group_roots,
            group_selected,
            auto_hide_roots,
            main_surface_child: root.as_ref().map(RuntimeNode::element),
            root,
            floating,
            surfaces,
            open_auto_hide,
            host_sync,
        })
    }

    fn commit_reconcile(&mut self, plan: ReconcilePlan) -> PreparedFloatingHostSync {
        let ReconcilePlan {
            snapshot,
            desired_owners,
            planned_groups,
            planned_splits,
            group_items,
            group_roots,
            group_selected,
            auto_hide_roots,
            root,
            floating: planned_floating,
            surfaces,
            main_surface_child,
            open_auto_hide,
            host_sync,
        } = plan;

        self.reconciling.set(true);
        let _reconciling_guard = ReconcilingGuard(self.reconciling.clone());
        // Update retained titles while their old trees still route invalidation to the host.
        // A detached title cannot mark its retained render group dirty; unchanged bounds would
        // then leave the old text commands visible after the tree is reattached.
        for planned in planned_groups.values() {
            planned.host.title.set_text(&planned.title);
        }
        self.abandon_splitter();
        self.detach_existing_tree();
        self.detach_before_attach(&desired_owners);
        let mut previous_floating = std::mem::take(&mut self.floating);

        for planned in planned_groups.values() {
            self.apply_planned_group(planned);
        }
        // Split track sizing resolves each child's authored group through its host, so the
        // planned hosts must be visible before the split tree is applied.
        self.group_hosts = planned_groups
            .iter()
            .map(|(key, planned)| (key.clone(), planned.host.clone()))
            .collect();

        let hosts = &self.group_hosts;
        self.columns.retain(|(key, _), _| hosts.contains_key(key));
        let floating_roots = planned_floating.iter().map(|planned| &planned.node);
        for node in root.iter().chain(floating_roots) {
            self.record_columns(node, true);
        }
        for key in self.group_hosts.keys() {
            if matches!(key, SnapshotGroupKey::Generated(_)) {
                for width in [true, false] {
                    self.columns.entry((key.clone(), width)).or_insert(None);
                }
            }
        }

        if let Some(root_node) = root.as_ref() {
            let _ = self.apply_planned_node(
                root_node,
                RootKind::Main,
                &[],
                &planned_splits,
                [false; 2],
            );
        }
        self.main_surface.auto_hide.suspend();
        self.main_surface.preview.clear();
        self.main_surface.targets.clear();
        self.main_surface.insertion_marker.clear();
        self.main_surface.reset_visual_children();
        if let Some(element) = main_surface_child {
            self.main_surface.add_main_child(element);
        }

        let mut floating = Vec::with_capacity(planned_floating.len());
        for (index, planned) in planned_floating.into_iter().enumerate() {
            let root = RootKind::Floating(index);
            let mut surface = previous_floating
                .iter()
                .position(|runtime| runtime.identity == planned.identity)
                .map(|position| previous_floating.swap_remove(position).surface)
                .unwrap_or_else(|| {
                    SurfaceRuntime::new(
                        root.clone(),
                        planned.surface.clone(),
                        &self.owner,
                        self.auto_hide_extents.clone(),
                    )
                });
            surface.set_root(root.clone());
            surface.auto_hide.suspend();
            surface.preview.clear();
            surface.targets.clear();
            surface.insertion_marker.clear();
            surface.reset_visual_children();
            let element = self.apply_planned_node(
                &planned.node,
                root.clone(),
                &[],
                &planned_splits,
                [false; 2],
            );
            surface.add_main_child(element);
            floating.push(FloatingRuntime {
                node: planned.node,
                identity: planned.identity,
                surface,
            });
        }

        let registry = &self.registry;
        let floating_count = snapshot.floating_roots.len();
        let strip_titles = |root: &RootKind| {
            snapshot
                .auto_hide
                .iter()
                .enumerate()
                .flat_map(|(side, entries)| {
                    entries.iter().filter_map(move |entry| {
                        (auto_hide_root(entry, floating_count) == *root).then(|| {
                            registry.items.get(&entry.item).map(|item| {
                                (
                                    side,
                                    entry.item.clone(),
                                    item.title_value(),
                                    item.icon_value(),
                                )
                            })
                        })?
                    })
                })
                .collect::<Vec<_>>()
        };
        self.main_surface
            .render_strips(strip_titles(&RootKind::Main).into_iter(), &self.owner);
        for (index, runtime) in floating.iter().enumerate() {
            runtime.surface.render_strips(
                strip_titles(&RootKind::Floating(index)).into_iter(),
                &self.owner,
            );
        }
        for (root, side, item) in open_auto_hide {
            let Some(authored) = self.registry.items.get(&item) else {
                continue;
            };
            let wrapper = self.registry.wrapper(&item);
            let title = authored.title_value();
            let can_pin = authored.can_pin_value();
            let can_close = authored.can_close_value();
            if let Some(surface) = match &root {
                RootKind::Main => Some(&mut self.main_surface),
                RootKind::Floating(index) => {
                    floating.get_mut(*index).map(|runtime| &mut runtime.surface)
                }
            } {
                let size = surface_extent(&surface.surface);
                surface.auto_hide.open(item.clone(), side, size);
                if surface.auto_hide.current().as_ref() == Some(&item) {
                    surface
                        .auto_hide
                        .present_open_item(wrapper, &title, can_pin, can_close);
                }
            }
        }
        self.main_surface.auto_hide.end_suspended_resize();
        for runtime in &mut floating {
            runtime.surface.auto_hide.end_suspended_resize();
        }

        self.groups = planned_groups
            .iter()
            .map(|(key, planned)| (key.clone(), planned.view.clone()))
            .collect();
        self.group_hosts = planned_groups
            .into_iter()
            .map(|(key, planned)| (key, planned.host))
            .collect();
        self.group_items = group_items;
        self.group_roots = group_roots;
        self.group_selected = group_selected;
        self.auto_hide_roots = auto_hide_roots;
        self.owners = desired_owners;
        self.root = root;
        self.floating = floating;
        self.surfaces = surfaces;
        self.splits_by_address = planned_splits
            .into_iter()
            .map(|(address, planned)| (address, (planned.grid, planned.splitters)))
            .collect();
        self.sync_active_group_chrome(snapshot.active_item.as_ref());
        #[cfg(test)]
        {
            self.full_reconcile_count = self.full_reconcile_count.saturating_add(1);
        }
        host_sync
    }

    /// Every live surface, main and floating.
    pub(crate) fn live_surfaces(&self) -> Vec<Rc<dyn UIElementExt>> {
        self.surfaces
            .entries()
            .into_iter()
            .map(|(_, surface)| surface)
            .collect()
    }

    pub(crate) fn begin_drag(
        &mut self,
        model: &DockLayoutModel,
        item: DockItemId,
        host_root_position: Point,
    ) -> Result<(), DockLayoutError> {
        let Some(authored) = self.registry.items.get(&item) else {
            return Err(DockLayoutError::UnknownItem(item));
        };
        if !authored.can_dock_value() {
            return Err(DockLayoutError::InvalidSnapshot {
                reason: "dock item does not permit docking".to_owned(),
            });
        }
        let source_root =
            self.item_root(&item)
                .ok_or_else(|| DockLayoutError::InvalidSnapshot {
                    reason: "dock item has no current runtime surface".to_owned(),
                })?;
        let source_node: Rc<dyn UIElementExt> = match self.owners.get(&item) {
            Some(RuntimePresentationOwner::AutoHide { root }) => self
                .surface_runtime(root)
                .map(|surface| surface.auto_hide.drag_source_element())
                .ok_or_else(|| DockLayoutError::InvalidSnapshot {
                    reason: "auto-hide Document has no runtime popup geometry".to_owned(),
                })?,
            _ => {
                let group = self
                    .group_items
                    .iter()
                    .find(|(_, items)| items.iter().any(|candidate| candidate == &item))
                    .map(|(group, _)| group)
                    .ok_or_else(|| DockLayoutError::InvalidSnapshot {
                        reason: "dock item has no current runtime group geometry".to_owned(),
                    })?;
                let group_view = self.groups.get(group).cloned().ok_or_else(|| {
                    DockLayoutError::InvalidSnapshot {
                        reason: "dock item runtime group is unavailable".to_owned(),
                    }
                })?;
                group_view
            }
        };
        let source_bounds_host =
            SurfaceRegistry::bounds_in_host_root(&source_node).ok_or_else(|| {
                DockLayoutError::InvalidSnapshot {
                    reason: "dock item drag source has no arranged geometry".to_owned(),
                }
            })?;
        let pointer_offset = Point {
            x: host_root_position.x - source_bounds_host.x,
            y: host_root_position.y - source_bounds_host.y,
        };
        if !pointer_offset.x.is_finite() || !pointer_offset.y.is_finite() {
            return Err(DockLayoutError::InvalidSnapshot {
                reason: "dock drag pointer offset is not finite".to_owned(),
            });
        }
        let source_geometry = DragSourceGeometry {
            source_root: source_root.clone(),
            source_bounds_host,
            pointer_offset,
        };
        let from_group = !matches!(
            self.owners.get(&item),
            Some(RuntimePresentationOwner::AutoHide { .. })
        );
        let wrapper = self.registry.wrapper(&item);
        let dragged = item.clone();
        let source_tabs = self.group_items.iter().find_map(|(group, items)| {
            let index = items.iter().position(|candidate| candidate == &item)?;
            Some((self.groups.get(group)?.clone(), index, items.len()))
        });
        self.end_drag();
        self.drag = Some(DragSession::begin(
            model,
            item,
            source_root,
            source_geometry,
        )?);
        // Like the reference, the dragged tab leaves its strip while the drag is active. This is
        // presentation only: the model and the page wrapper's ownership are unchanged.
        if from_group
            && let Some(wrapper) = wrapper
            && wrapper.visibility() == Visibility::Visible
        {
            wrapper.set_visibility(Visibility::Collapsed);
            self.drag_hidden_tab = Some(wrapper);
            // The reference shows the next Document while the selected one is dragged away.
            if let Some((view, index, count)) = source_tabs
                && count > 1
                && view.selected_index() == index
            {
                let neighbour = if index + 1 < count {
                    index + 1
                } else {
                    index - 1
                };
                view.set_selected_index(neighbour);
                self.drag_shown_selection = Some((view, index, dragged));
            }
        }
        Ok(())
    }

    fn restore_drag_hidden_tab(&mut self) {
        if let Some(wrapper) = self.drag_hidden_tab.take() {
            wrapper.set_visibility(Visibility::Visible);
        }
        if let Some((view, index, item)) = self.drag_shown_selection.take() {
            // A committed drop may already have rebuilt the group (floating the selected tab
            // commits before the drag session ends). Restore the old index only while the dragged
            // item is still at it; otherwise the reconciled selection stands, and the old index
            // could even be out of range, which shows no page at all.
            let unchanged = self.group_items.iter().any(|(group, items)| {
                self.groups
                    .get(group)
                    .is_some_and(|candidate| Rc::ptr_eq(candidate, &view))
                    && items.get(index) == Some(&item)
            });
            if unchanged {
                view.set_selected_index(index);
            }
        }
    }

    pub(crate) fn request_close(
        &mut self,
        model: &DockLayoutModel,
        item: &DockItemId,
    ) -> Result<DockLayoutModel, DockLayoutError> {
        let authored = self
            .registry
            .items
            .get(item)
            .ok_or_else(|| DockLayoutError::UnknownItem(item.clone()))?;
        if !authored.can_close_value() {
            return Err(DockLayoutError::InvalidSnapshot {
                reason: "dock item does not permit closing".to_owned(),
            });
        }
        model.with_item_closed(item)
    }

    pub(crate) fn request_pin(
        &mut self,
        model: &DockLayoutModel,
        item: &DockItemId,
        side: crate::DockSide,
    ) -> Result<DockLayoutModel, DockLayoutError> {
        let authored = self
            .registry
            .items
            .get(item)
            .ok_or_else(|| DockLayoutError::UnknownItem(item.clone()))?;
        if !authored.can_pin_value() {
            return Err(DockLayoutError::InvalidSnapshot {
                reason: "dock item does not permit pinning".to_owned(),
            });
        }
        model.with_item_moved(item, crate::DockPlacement::AutoHide { side })
    }

    pub(crate) fn preview_drag(
        &mut self,
        model: &DockLayoutModel,
        target: &ResolvedDockTarget,
        weight: f32,
    ) -> Result<(), DockLayoutError> {
        let insertion_marker = self.insertion_marker_rect(target);
        if let Some(drag) = self.drag.as_mut() {
            drag.preview(model, target, weight)?;
        } else {
            return Err(DockLayoutError::InvalidSnapshot {
                reason: "dock preview requested without an active drag".to_owned(),
            });
        }
        self.clear_previews_except(&target.root);
        let Some(surface) = self.surface_runtime_mut(&target.root) else {
            return Err(DockLayoutError::InvalidFloatingRoot {
                index: match target.root {
                    RootKind::Floating(index) => index,
                    RootKind::Main => 0,
                },
            });
        };
        surface.preview.show(target);
        surface
            .targets
            .show(Some(target.target), target.group_bounds);
        surface.insertion_marker.show(insertion_marker);
        Ok(())
    }

    pub(crate) fn clear_drag_target(&mut self) {
        self.clear_previews();
    }

    /// Keeps the hovered group's compass and the root targets visible on `root`, with `target`
    /// as the resolved cell when the pointer is over one. Without a resolved target the drop
    /// preview stays cleared.
    pub(crate) fn show_drag_targets(
        &mut self,
        root: &RootKind,
        hovered_group: Option<Rect>,
        target: Option<crate::DockTarget>,
    ) {
        self.clear_previews_except(root);
        if let Some(surface) = self.surface_runtime_mut(root) {
            if target.is_none() {
                surface.preview.clear();
                surface.insertion_marker.clear();
            }
            surface.targets.show(target, hovered_group);
        }
    }

    pub(crate) fn drag_source_geometry(&self) -> Option<DragSourceGeometry> {
        self.drag
            .as_ref()
            .map(|drag| drag.source_geometry().clone())
    }

    pub(crate) fn floating_candidate(
        &mut self,
        model: &DockLayoutModel,
        bounds: crate::Rect,
    ) -> Result<DockLayoutModel, DockLayoutError> {
        let Some(drag) = self.drag.as_mut() else {
            return Err(DockLayoutError::InvalidSnapshot {
                reason: "floating candidate requested without an active drag".to_owned(),
            });
        };
        drag.set_floating_candidate(model, bounds)
    }

    #[cfg(test)]
    pub(crate) fn prepare_floating_host(
        &mut self,
        bounds: crate::Rect,
    ) -> Result<super::floating_window::PreparedFloatingHost, DockLayoutError> {
        self.floating_hosts
            .prepare_new(DockSurfaceView::empty_surface(), bounds, &self.owner)
    }

    pub(crate) fn floating_root_index(&self, id: FloatingHostId) -> Option<usize> {
        self.floating_hosts.root_index_for_host(id)
    }

    pub(crate) fn note_native_bounds_changed(
        &mut self,
        id: FloatingHostId,
        bounds: crate::Rect,
    ) -> bool {
        self.floating_hosts.note_native_bounds_changed(id, bounds)
    }

    pub(crate) fn begin_native_floating_close(&mut self, id: FloatingHostId) -> bool {
        self.floating_hosts.begin_native_close(id)
    }

    pub(crate) fn cancel_native_floating_close(&mut self, id: FloatingHostId) {
        self.floating_hosts.cancel_native_close(id);
    }

    #[cfg(test)]
    pub(crate) fn set_floating_host_factory_for_test(&mut self, factory: FloatingHostFactory) {
        self.floating_hosts = FloatingHostRegistry::with_factory(factory);
    }

    #[cfg(test)]
    pub(crate) fn fail_after_reconcile_plan_for_test(&mut self) {
        self.fail_after_reconcile_plan = true;
    }

    #[cfg(test)]
    pub(crate) fn full_reconcile_count_for_test(&self) -> usize {
        self.full_reconcile_count
    }

    #[cfg(test)]
    pub(crate) fn appearance_refresh_count_for_test(&self) -> usize {
        self.appearance_refresh_count.get()
    }

    #[cfg(test)]
    pub(crate) fn theme_refresh_count_for_test(&self) -> usize {
        self.theme_refresh_count.get()
    }

    #[cfg(test)]
    /// Frame stroke brushes of the groups presented as active.
    pub(crate) fn visible_active_frames_for_test(
        &self,
    ) -> Vec<Option<crate::core::graphics::Brush>> {
        self.groups
            .values()
            .filter(|view| view.active_chrome())
            .map(|view| themed_brush(view.frame_stroke_style()))
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn active_group_chrome_count_for_test(&self) -> usize {
        self.groups
            .values()
            .filter(|view| view.active_chrome())
            .count()
    }
    #[cfg(test)]
    pub(crate) fn active_drag_for_test(&self) -> bool {
        self.drag.is_some()
    }

    #[cfg(test)]
    pub(crate) fn active_splitter_for_test(&self) -> bool {
        self.splitter.is_some()
    }

    #[cfg(test)]
    pub(crate) fn surface_for_test(&self, root: &RootKind) -> Option<Rc<DockSurfaceView>> {
        self.surface_runtime(root)
            .map(|runtime| runtime.surface.clone())
    }

    #[cfg(test)]
    pub(crate) fn group_for_test(&self, group: &SnapshotGroupKey) -> Option<Rc<CustomTabView>> {
        self.groups.get(group).cloned()
    }

    #[cfg(test)]
    pub(crate) fn group_content_header_for_test(
        &self,
        group: &SnapshotGroupKey,
    ) -> Option<Rc<Grid>> {
        self.group_hosts
            .get(group)
            .map(|host| host.content_header.clone())
    }

    #[cfg(test)]
    pub(crate) fn main_runtime_root_for_test(&self) -> Option<Rc<dyn UIElementExt>> {
        self.root.as_ref().map(RuntimeNode::element)
    }

    #[cfg(test)]
    pub(crate) fn owner_for_test(&self, item: &DockItemId) -> Option<RuntimePresentationOwner> {
        self.owners.get(item).cloned()
    }

    #[cfg(test)]
    pub(crate) fn surface_chrome_for_test(
        &self,
        root: &RootKind,
    ) -> Option<(Rc<dyn UIElementExt>, Rc<dyn UIElementExt>)> {
        self.surface_runtime(root)
            .map(|runtime| (runtime.auto_hide.visual(), runtime.preview.visual()))
    }

    #[cfg(test)]
    pub(crate) fn auto_hide_chrome_for_test(
        &self,
    ) -> ([Option<crate::core::graphics::Brush>; 3], Rc<Grid>) {
        self.main_surface.auto_hide.chrome_for_test()
    }

    #[cfg(test)]
    pub(crate) fn auto_hide_parts_for_test(&self, root: &RootKind) -> Option<(Rc<Grid>, Rc<Grid>)> {
        self.surface_runtime(root).map(|runtime| {
            (
                runtime.auto_hide.pane_for_test(),
                runtime.auto_hide.page_host_for_test(),
            )
        })
    }

    #[cfg(test)]
    pub(crate) fn wrapper_for_test(&self, item: &DockItemId) -> Option<Rc<CustomTabViewItem>> {
        self.registry.wrapper(item)
    }

    #[cfg(test)]
    pub(crate) fn preview_for_test(&self, root: &RootKind) -> Option<(crate::DockTarget, Rect)> {
        self.surface_runtime(root)
            .and_then(|runtime| runtime.preview.target().zip(runtime.preview.preview_rect()))
    }

    #[cfg(test)]
    pub(crate) fn insertion_marker_for_test(&self, root: &RootKind) -> Option<Rect> {
        self.surface_runtime(root)
            .and_then(|runtime| runtime.insertion_marker.marker_rect_for_test())
    }

    #[cfg(test)]
    pub(crate) fn show_preview_for_test(&mut self, target: ResolvedDockTarget) {
        let insertion_marker = self.insertion_marker_rect(&target);
        self.clear_previews();
        if let Some(surface) = self.surface_runtime_mut(&target.root) {
            surface.preview.show(&target);
            surface
                .targets
                .show(Some(target.target), target.group_bounds);
            surface.insertion_marker.show(insertion_marker);
        }
    }

    #[cfg(test)]
    pub(crate) fn floating_host_count_for_test(&self) -> usize {
        self.floating_hosts.host_count()
    }

    #[cfg(test)]
    pub(crate) fn surface_registry_count_for_test(&self) -> usize {
        self.surfaces.entries().len()
    }

    pub(crate) fn target_for_drop(
        &self,
        screen_position: Option<Point>,
        host_root_position: Point,
    ) -> Option<ResolvedDockTarget> {
        self.resolve_drop(screen_position, host_root_position)
            .and_then(|resolution| resolution.target)
    }

    /// Pointer-hover resolution for a Document drag: the surface under the pointer, the deepest
    /// hovered group (its compass is shown), and the target resolved where a target is drawn.
    pub(crate) fn resolve_drop(
        &self,
        screen_position: Option<Point>,
        host_root_position: Point,
    ) -> Option<DropResolution> {
        let source_root = self.drag.as_ref().map(DragSession::source_root)?;
        let (root, surface, surface_local_point) = if let Some(screen) = screen_position {
            self.surfaces
                .entries()
                .into_iter()
                .find_map(|(root, surface)| {
                    let host_root_point = surface.screen_to_root(screen)?;
                    let surface_local_point =
                        SurfaceRegistry::host_root_to_surface_local(&surface, host_root_point)?;
                    let bounds = SurfaceRegistry::surface_bounds(&surface)?;
                    contains(bounds, surface_local_point).then_some((
                        root,
                        surface,
                        surface_local_point,
                    ))
                })?
        } else {
            let surface = self.surfaces.surface_for_root(&source_root)?;
            let surface_local_point =
                SurfaceRegistry::host_root_to_surface_local(&surface, host_root_position)?;
            let bounds = SurfaceRegistry::surface_bounds(&surface)?;
            contains(bounds, surface_local_point).then_some((
                source_root,
                surface,
                surface_local_point,
            ))?
        };
        let surface_bounds = SurfaceRegistry::surface_bounds(&surface)?;

        let selected_root = root.clone();
        let groups: Vec<_> = self
            .groups
            .iter()
            .filter_map(|(key, group)| {
                if self.group_roots.get(key) != Some(&selected_root) {
                    return None;
                }
                let group_node: Rc<dyn UIElementExt> = group.clone();
                SurfaceRegistry::bounds_in_surface_local(&group_node, &surface)
                    .map(|bounds| (key.clone(), bounds))
            })
            .collect();
        // The compass and Center/Split previews use the whole group frame, including a bottom-tab
        // content header, so they center on the group as drawn (the WinUI.Dock reference does
        // the same). Tab-header resolution below stays in tab-view coordinates.
        let frames: Vec<_> = groups
            .iter()
            .map(|(key, bounds)| {
                let frame = self
                    .group_hosts
                    .get(key)
                    .and_then(|host| {
                        let container: Rc<dyn UIElementExt> = host.container.clone();
                        SurfaceRegistry::bounds_in_surface_local(&container, &surface)
                    })
                    .unwrap_or(*bounds);
                (key.clone(), frame)
            })
            .collect();
        let frame_of = |key: &SnapshotGroupKey, fallback: Rect| {
            frames
                .iter()
                .find(|(candidate, _)| candidate == key)
                .map(|(_, frame)| *frame)
                .unwrap_or(fallback)
        };
        // A root outer band would otherwise cover the first 40 px of the top strip (and the last
        // 40 px of the bottom strip), leaving individual Documents unable to reorder from the
        // strip that actually contains their pointer. While a Document drag is active, a point
        // in an arranged target tab strip resolves to that group before surface edge targets.
        if self.drag.is_some()
            && let Some((group, bounds, index)) = groups
                .iter()
                .filter_map(|(group, bounds)| {
                    let group_view = self.groups.get(group)?;
                    let local = Point {
                        x: surface_local_point.x - bounds.x,
                        y: surface_local_point.y - bounds.y,
                    };
                    let header = group_view.tab_insertion_boundary(0)?;
                    let strip_start = header.x;
                    (local.y >= header.y
                        && local.y <= header.y + header.height
                        && local.x >= 0.0
                        && local.x <= bounds.width)
                        .then(|| {
                            group_view
                                .tab_insertion_index_at(Point {
                                    // The group's margin beside the strip belongs to its start.
                                    x: local.x.max(strip_start),
                                    y: local.y,
                                })
                                .map(|index| (group.clone(), *bounds, index))
                        })?
                })
                .min_by(|(_, left, _), (_, right, _)| {
                    (left.width * left.height).total_cmp(&(right.width * right.height))
                })
        {
            let frame = frame_of(&group, bounds);
            return Some(DropResolution {
                root: root.clone(),
                hovered_group: Some(frame),
                target: Some(ResolvedDockTarget {
                    root,
                    target: crate::DockTarget::Center,
                    group: Some(group),
                    group_bounds: Some(frame),
                    preview_rect: group_preview(frame, crate::DockTarget::Center)?,
                    tab_insert_index: Some(index),
                }),
            });
        }
        let (hovered, target) = resolve_local_target(
            root.clone(),
            surface_bounds,
            surface_local_point,
            frames.iter().cloned(),
        );
        let target = target.map(|target| self.stay_target(&target, &frames).unwrap_or(target));
        Some(DropResolution {
            root,
            hovered_group: hovered.map(|(_, bounds)| bounds),
            target,
        })
    }

    /// The dragged item's own group, when `target` is beside a group or root that holds only that
    /// item: the drop then leaves it where it is (`DockLayoutModel::group_left_empty_by`).
    fn stay_target(
        &self,
        target: &ResolvedDockTarget,
        frames: &[(SnapshotGroupKey, Rect)],
    ) -> Option<ResolvedDockTarget> {
        if target.target == crate::DockTarget::Center {
            return None;
        }
        let item = self.drag.as_ref()?.item();
        let mut left = Vec::new();
        for (key, items) in &self.group_items {
            let beside = match &target.group {
                Some(group) => group == key,
                None => self.group_roots.get(key) == Some(&target.root),
            };
            if !beside {
                continue;
            }
            if let SnapshotGroupKey::Authored(id) = key
                && self.registry.group_show_when_empty(id)
            {
                return None;
            }
            left.extend(items.iter().map(|item| (key, item)));
        }
        let [(own, only)] = left.as_slice() else {
            return None;
        };
        let frame = frames.iter().find(|(key, _)| key == *own)?.1;
        (*only == item).then_some(())?;
        Some(ResolvedDockTarget {
            root: target.root.clone(),
            target: crate::DockTarget::Center,
            group: Some((*own).clone()),
            group_bounds: Some(frame),
            preview_rect: group_preview(frame, crate::DockTarget::Center)?,
            tab_insert_index: None,
        })
    }

    fn insertion_marker_rect(&self, target: &ResolvedDockTarget) -> Option<Rect> {
        if target.target != crate::DockTarget::Center {
            return None;
        }
        let group = target.group.as_ref()?;
        let index = target.tab_insert_index?;
        let group_view = self.groups.get(group)?;
        let surface_runtime = self.surface_runtime(&target.root)?;
        let surface: Rc<dyn UIElementExt> = surface_runtime.surface.clone();
        let group_node: Rc<dyn UIElementExt> = group_view.clone();
        let group_bounds = SurfaceRegistry::bounds_in_surface_local(&group_node, &surface)?;
        let boundary = group_view.tab_insertion_boundary(index)?;
        // An overflowing strip is clipped at its group, and so is the edge of a header beyond it.
        let last = (group_bounds.width - TAB_INSERTION_MARKER_WIDTH).max(0.0);
        Some(Rect {
            x: group_bounds.x + boundary.x.clamp(0.0, last),
            y: group_bounds.y + boundary.y,
            width: TAB_INSERTION_MARKER_WIDTH,
            height: boundary.height,
        })
    }

    /// Ends the drag and returns `model` with the drop applied.
    pub(crate) fn commit_drag(&mut self, model: &DockLayoutModel) -> Option<DockLayoutModel> {
        let result = self.drag.take().and_then(|mut drag| drag.commit(model));
        self.end_drag();
        result
    }

    pub(crate) fn end_drag(&mut self) {
        self.drag = None;
        self.restore_drag_hidden_tab();
        self.clear_previews();
    }

    #[cfg(test)]
    pub(crate) fn first_split_grid_for_test(&self) -> Option<Rc<Grid>> {
        self.splits_by_address
            .values()
            .next()
            .map(|(grid, _)| grid.clone())
    }

    pub(crate) fn begin_splitter(
        &mut self,
        address: SplitAddress,
        boundary: usize,
        grid: Rc<Grid>,
        orientation: crate::Orientation,
    ) -> bool {
        if self.splitter.is_some() {
            return false;
        }
        self.splitter = SplitterSession::begin(address, boundary, grid, orientation.into());
        self.splitter.is_some()
    }

    pub(crate) fn finish_splitter(
        &mut self,
        model: &DockLayoutModel,
        canceled: bool,
        cumulative_delta: f32,
    ) -> Option<DockLayoutModel> {
        let splitter = self.splitter.take()?;
        // A click chooses no size.
        if canceled || cumulative_delta == 0.0 {
            return None;
        }
        self.remember_fixed_tracks(splitter.address(), splitter.boundary());
        splitter.commit(model, cumulative_delta)
    }

    /// The groups contained by a runtime node.
    fn node_keys(&self, node: &RuntimeNode) -> Vec<SnapshotGroupKey> {
        match node {
            RuntimeNode::Group { host } => self
                .group_hosts
                .iter()
                .find(|(_, candidate)| Rc::ptr_eq(&candidate.container, host))
                .map(|(key, _)| key.clone())
                .into_iter()
                .collect(),
            RuntimeNode::Split { children, .. } => children
                .iter()
                .flat_map(|child| self.node_keys(child))
                .collect(),
        }
    }

    /// Fixed extent of a group along an axis (`width` = true): the size a splitter gave it or the
    /// declared one, and for a group made by a drop that of the column it divided.
    fn group_fixed_extent(&self, key: &SnapshotGroupKey, width: bool) -> Option<f32> {
        match key {
            SnapshotGroupKey::Authored(id) => {
                self.fixed_overrides.get(&(id.clone(), width)).copied().or({
                    let extent = self.registry.group_extent(id);
                    if width { extent.width } else { extent.height }
                })
            }
            SnapshotGroupKey::Generated(_) => {
                self.column_of(key, width).map(|column| column.extent)
            }
        }
    }

    fn column_of(&self, key: &SnapshotGroupKey, width: bool) -> Option<Column> {
        self.columns.get(&(key.clone(), width)).copied().flatten()
    }

    /// Whether a drop has just made every group of the node, so that none has a known size.
    fn is_new(&self, node: &RuntimeNode, width: bool) -> bool {
        self.node_keys(node).into_iter().all(|key| {
            matches!(key, SnapshotGroupKey::Generated(_))
                && !self.columns.contains_key(&(key, width))
        })
    }

    /// Fixed extent of `node` along an axis (`width` = true), following the reference. A split
    /// across the axis is a column of fixed extent when every child is fixed, at the largest child
    /// extent. A group that a drop has just made declares no size and does not count, so dividing a
    /// fixed group keeps its size. A split along the axis is fixed only as a part of such a column,
    /// see [`Self::part_extent`], or as the rest of one. Anything else is star-sized.
    fn node_fixed_extent(&self, node: &RuntimeNode, width: bool) -> Option<f32> {
        let RuntimeNode::Split {
            children,
            orientation,
            ..
        } = node
        else {
            return self.group_fixed_extent(self.node_keys(node).first()?, width);
        };
        let known: Vec<_> = children
            .iter()
            .filter(|child| !self.is_new(child, width))
            .collect();
        let mut extents: Vec<_> = known
            .iter()
            .map(|child| self.node_fixed_extent(child, width))
            .collect();
        if is_across(*orientation, width) {
            if extents.iter().any(Option::is_some) {
                for (extent, child) in extents.iter_mut().zip(&known) {
                    *extent = extent.or_else(|| self.part_extent(child, width));
                }
            }
        } else {
            // Once the other parts left, the members that remain side by side are the column.
            let mut columns = known
                .iter()
                .flat_map(|child| self.node_keys(child))
                .map(|key| self.column_of(&key, width).map(|column| column.id));
            let first = columns.next().flatten()?;
            if known.len() < 2 || !columns.all(|column| column == Some(first)) {
                return None;
            }
        }
        let extents: Option<Vec<f32>> = extents.into_iter().collect();
        extents?.into_iter().reduce(f32::max)
    }

    /// Extent of a fixed group in a column that drops divided along the column's axis.
    fn part_extent(&self, node: &RuntimeNode, width: bool) -> Option<f32> {
        let RuntimeNode::Split { children, .. } = node else {
            return None;
        };
        let declared = |key: &SnapshotGroupKey| matches!(key, SnapshotGroupKey::Authored(_));
        if self
            .node_keys(node)
            .iter()
            .filter(|key| declared(key))
            .count()
            > 1
        {
            return None;
        }
        let extents: Option<Vec<f32>> = children
            .iter()
            .filter(|child| !self.is_new(child, width))
            .map(|child| self.node_fixed_extent(child, width))
            .collect();
        extents?.into_iter().reduce(f32::max)
    }

    /// Records each fixed column that drops divided with its members, so that it keeps its extent
    /// whichever of them leave. Runs before the new tree's tracks are made.
    fn record_columns(&mut self, node: &RuntimeNode, is_root: bool) {
        let RuntimeNode::Split {
            children,
            orientation,
            ..
        } = node
        else {
            return;
        };
        for width in [true, false] {
            // The root fills its surface, so its children along the axis are not parts of a column.
            if is_root && !is_across(*orientation, width) {
                continue;
            }
            let Some(extent) = self.node_fixed_extent(node, width) else {
                continue;
            };
            let keys = self.node_keys(node);
            let made_by_drop = keys.iter().find_map(|key| match key {
                SnapshotGroupKey::Generated(id) => Some(*id),
                SnapshotGroupKey::Authored(_) => None,
            });
            let Some(made_by_drop) = made_by_drop else {
                continue;
            };
            let id = keys
                .iter()
                .find_map(|key| self.column_of(key, width))
                .map_or(made_by_drop, |column| column.id);
            for key in keys {
                self.columns
                    .insert((key, width), Some(Column { id, extent }));
            }
        }
        for child in children {
            self.record_columns(child, false);
        }
    }

    /// Declared minimum/maximum of `node` along an axis; a column uses the largest child minimum
    /// and the smallest child maximum. A divided group's limits hold for its whole column.
    fn node_extent_limits(&self, node: &RuntimeNode, width: bool) -> (Option<f32>, Option<f32>) {
        let RuntimeNode::Split {
            children,
            orientation,
            ..
        } = node
        else {
            let keys = self.node_keys(node);
            let Some(SnapshotGroupKey::Authored(id)) = keys.first() else {
                return (None, None);
            };
            let extent = self.registry.group_extent(id);
            return if width {
                (extent.min_width, extent.max_width)
            } else {
                (extent.min_height, extent.max_height)
            };
        };
        let fixed = self.node_fixed_extent(node, width).is_some();
        if !fixed && !is_across(*orientation, width) {
            return (None, None);
        }
        let limits: Vec<_> = children
            .iter()
            .filter(|child| fixed || !is_along(child, width))
            .map(|child| self.node_extent_limits(child, width))
            .collect();
        let min = limits.iter().filter_map(|(min, _)| *min).reduce(f32::max);
        let max = limits.iter().filter_map(|(_, max)| *max).reduce(f32::min);
        (min, max)
    }

    fn runtime_node_at(&self, address: &SplitAddress) -> Option<&RuntimeNode> {
        let mut node = match &address.root {
            RootKind::Main => self.root.as_ref()?,
            RootKind::Floating(index) => &self.floating.get(*index)?.node,
        };
        for index in &address.path {
            let RuntimeNode::Split { children, .. } = node else {
                return None;
            };
            node = children.get(*index)?;
        }
        Some(node)
    }

    /// After a splitter drag, keeps a fixed-size child beside it at its new pixel extent for this
    /// runtime.
    fn remember_fixed_tracks(&mut self, address: &SplitAddress, boundary: usize) {
        let Some(RuntimeNode::Split {
            children,
            grid,
            orientation,
            ..
        }) = self.runtime_node_at(address)
        else {
            return;
        };
        let width = *orientation == SnapshotOrientation::Horizontal;
        let tracks = if width {
            grid.columns.borrow().clone()
        } else {
            grid.rows.borrow().clone()
        };
        let mut remembered = Vec::new();
        for (child, track) in children.iter().zip(tracks).skip(boundary).take(2) {
            if let GridLength::Fixed(extent) = track
                && self.node_fixed_extent(child, width).is_some()
            {
                for key in self.node_keys(child) {
                    remembered.push((key, extent));
                }
            }
        }
        for (key, extent) in remembered {
            if let Some(Some(column)) = self.columns.get_mut(&(key.clone(), width)) {
                column.extent = extent;
            }
            if let SnapshotGroupKey::Authored(id) = key {
                self.fixed_overrides.insert((id, width), extent);
            }
        }
    }

    /// Forgets what was recorded for a group whose number now names another one: a layout rebuilt
    /// from an earlier value counts from there again. A group never moves among the groups that
    /// stay, so one that lies differently is new.
    fn forget_replaced_groups(&mut self, snapshot: &crate::DockLayoutSnapshot) {
        let mut relations = GroupRelations::new();
        let floating = snapshot
            .floating_roots
            .iter()
            .map(|floating| &floating.root);
        for node in snapshot.main_root.iter().chain(floating) {
            add_group_relations(node, &mut relations);
        }
        let mut present = BTreeSet::new();
        for (first, second) in relations.keys() {
            present.extend([first.clone(), second.clone()]);
        }
        let old = std::mem::take(&mut self.group_relations);
        let replaced: BTreeSet<_> = old
            .iter()
            .filter(|(pair, orientation)| relations.get(*pair) != Some(*orientation))
            .map(|(pair, _)| pair)
            .filter(|(first, second)| present.contains(first) && present.contains(second))
            .flat_map(|(first, second)| [first.clone(), second.clone()])
            .filter(|key| matches!(key, SnapshotGroupKey::Generated(_)))
            .collect();
        self.columns.retain(|(key, _), _| !replaced.contains(key));
        self.generated_group_options
            .borrow_mut()
            .retain(|id, _| !replaced.contains(&SnapshotGroupKey::Generated(*id)));
        self.group_relations = relations;
    }

    /// Whether a surface shows the item's auto-hide pane.
    pub(crate) fn shows_auto_hide(&self, item: &DockItemId) -> bool {
        std::iter::once(&self.main_surface)
            .chain(self.floating.iter().map(|runtime| &runtime.surface))
            .any(|surface| surface.auto_hide.current().as_ref() == Some(item))
    }

    pub(crate) fn dismiss_auto_hide_for_drag(&self, item: &DockItemId) {
        let Some(RuntimePresentationOwner::AutoHide { root }) = self.owners.get(item) else {
            return;
        };
        if let Some(surface) = self.surface_runtime(root) {
            surface.auto_hide.dismiss_for_drag(item);
        }
    }

    fn present_auto_hide_item(&self, surface: &SurfaceRuntime, item: &DockItemId) {
        let Some(authored) = self.registry.items.get(item) else {
            return;
        };
        surface.auto_hide.present_open_item(
            self.registry.wrapper(item),
            &authored.title_value(),
            authored.can_pin_value(),
            authored.can_close_value(),
        );
    }

    /// Shows the item's pane on the surface that holds the item now, and no other pane.
    pub(crate) fn open_auto_hide(&mut self, item: DockItemId) -> Option<DockItemId> {
        self.clear_auto_hide_presentations();
        let (root, side) = self.auto_hide_roots.get(&item)?.clone();
        let size = surface_extent(&self.surface_runtime(&root)?.surface);
        self.registry.items.get(&item)?;
        let previous = self
            .surface_runtime_mut(&root)?
            .auto_hide
            .open(item.clone(), side, size);
        self.present_auto_hide_item(self.surface_runtime(&root)?, &item);
        previous
    }

    pub(crate) fn selected_group_item(&self, group: &SnapshotGroupKey) -> Option<DockItemId> {
        self.group_selected.get(group).and_then(Clone::clone)
    }

    pub(crate) fn selected_group_index(&self, group: &SnapshotGroupKey) -> Option<usize> {
        let selected = self.selected_group_item(group)?;
        self.group_items
            .get(group)?
            .iter()
            .position(|item| item == &selected)
    }

    /// The selected index of a realized group view, if the group is realized and non-empty.
    pub(crate) fn group_selected_index(&self, group: &SnapshotGroupKey) -> Option<usize> {
        self.groups
            .get(group)
            .filter(|view| !view.children().is_empty())
            .map(|view| view.selected_index())
    }

    /// Applies the non-structural part of a live tab selection. The caller has already changed
    /// the retained `CustomTabView` selected index, so this method only accepts a selection when
    /// the model transformation preserves every item/group/root relationship.
    pub(crate) fn apply_selection_fast_path(
        &mut self,
        model: &DockLayoutModel,
        group: &SnapshotGroupKey,
        index: usize,
        item: &DockItemId,
    ) -> bool {
        if self.group_item(group, index).as_ref() != Some(item)
            || !self
                .groups
                .get(group)
                .is_some_and(|view| view.selected_index() == index)
            || !model.activation_is_selection_only(item)
        {
            return false;
        }
        let owner_matches = match self.owners.get(item) {
            Some(RuntimePresentationOwner::Group(current)) => current == group,
            Some(RuntimePresentationOwner::FloatingGroup { group: current, .. }) => {
                current == group
            }
            _ => false,
        };
        if !owner_matches {
            return false;
        }

        self.group_selected
            .insert(group.clone(), Some(item.clone()));
        // The retained bottom header belongs to the selected document just as the page does.
        // Update this group's metadata without rebuilding any group or page wrappers.
        if self
            .groups
            .get(group)
            .is_some_and(|view| view.tab_strip_position() == TabStripPosition::Bottom)
            && let Some(host) = self.group_hosts.get(group)
            && let Some(authored) = self.registry.items.get(item)
        {
            host.title.set_text(&authored.title_value());
            host.pin_button.set_visibility(if authored.can_pin_value() {
                Visibility::Visible
            } else {
                Visibility::Collapsed
            });
            host.close_button
                .set_visibility(if authored.can_close_value() {
                    Visibility::Visible
                } else {
                    Visibility::Collapsed
                });
        }
        self.sync_active_group_chrome(model.active_item().as_ref());
        for owner in self.owners.values_mut() {
            if matches!(owner, RuntimePresentationOwner::AutoHide { .. }) {
                *owner = RuntimePresentationOwner::None;
            }
        }
        self.clear_auto_hide_presentations();
        true
    }

    /// Presents activity like WinUI.Dock's `IsActive` state: the strip and frame lines of the group
    /// that holds the active item take the accent, and that item's tab alone shows its marker.
    /// Every wrapper is visited, so an item that changed or lost its group keeps no old marker.
    fn sync_active_group_chrome(&self, active: Option<&DockItemId>) {
        for (group, view) in &self.groups {
            let items = self.group_items.get(group);
            let holds = |active| items.is_some_and(|items| items.contains(active));
            view.set_active_chrome(active.is_some_and(holds));
        }
        for (item, wrapper) in &self.registry.wrappers {
            wrapper.set_active_document_marker_visible(active == Some(item));
        }
    }

    pub(crate) fn open_auto_hide_item_on(&self, root: &RootKind) -> Option<DockItemId> {
        self.surface_runtime(root)
            .and_then(|surface| surface.auto_hide.current())
    }

    pub(crate) fn can_pin(&self, item: &DockItemId) -> bool {
        self.registry
            .items
            .get(item)
            .is_some_and(|item| item.can_pin_value())
    }

    pub(crate) fn can_float(&self, item: &DockItemId) -> bool {
        self.registry
            .items
            .get(item)
            .is_some_and(|item| item.can_float_value())
    }

    pub(crate) fn dispose(&mut self) {
        self.detach_existing_tree();
        self.surface_root.children().clear();
        self.drag = None;
        self.restore_drag_hidden_tab();
        self.abandon_splitter();
        self.clear_previews();
        self.main_surface.auto_hide.close();
        self.floating_hosts.close_empty();
        self.surfaces.unregister(RootKind::Main);
        self.surfaces = SurfaceRegistry::default();
        self.groups.clear();
        self.group_hosts.clear();
        self.owners.clear();
        self.root = None;
        self.floating.clear();
        self.splits_by_address.clear();
        self.group_items.clear();
        self.group_roots.clear();
        self.group_selected.clear();
        self.auto_hide_roots.clear();
        self.auto_hide_extents.borrow_mut().clear();
        self.generated_group_options.borrow_mut().clear();
    }

    /// The presentation of generated group `id`, asking the owner's creation hook the first time
    /// the group is realized (with its first Document) and reusing that answer afterwards.
    fn generated_options(&self, id: u64, items: &[DockItemId]) -> crate::DockGroupOptions {
        if let Some(options) = self.generated_group_options.borrow().get(&id) {
            return *options;
        }
        let Some(first) = items.first() else {
            return crate::DockGroupOptions::default();
        };
        let owner: Option<Rc<crate::DockingControl>> = self.owner.upgrade();
        let options = owner
            .map(|owner| owner.generated_group_options(first))
            .unwrap_or_default();
        self.generated_group_options
            .borrow_mut()
            .insert(id, options);
        options
    }

    pub(crate) fn drag_item(&self) -> Option<DockItemId> {
        self.drag.as_ref().map(|drag| drag.item().clone())
    }

    fn plan_node(
        &self,
        node: &SnapshotNode,
        groups: &mut BTreeMap<SnapshotGroupKey, Rc<CustomTabView>>,
        group_hosts: &mut BTreeMap<SnapshotGroupKey, GroupRuntimeHost>,
        planned_groups: &mut BTreeMap<SnapshotGroupKey, PlannedGroup>,
        planned_splits: &mut BTreeMap<SplitAddress, PlannedSplit>,
        group_items: &mut BTreeMap<SnapshotGroupKey, Vec<DockItemId>>,
        group_roots: &mut BTreeMap<SnapshotGroupKey, RootKind>,
        group_selected: &mut BTreeMap<SnapshotGroupKey, Option<DockItemId>>,
        used_groups: &mut BTreeSet<SnapshotGroupKey>,
        used_splits: &mut BTreeSet<SplitAddress>,
        root_kind: RootKind,
        path: &[usize],
    ) -> Result<RuntimeNode, DockLayoutError> {
        match node {
            SnapshotNode::Group {
                group,
                items,
                selected,
            } => {
                used_groups.insert(group.clone());
                group_roots.insert(group.clone(), root_kind.clone());
                let view = if let Some(view) = groups.get(group) {
                    view.clone()
                } else {
                    let view = CustomTabView::new_view();
                    view.set_connected_chrome(true);
                    self.wire_group_callbacks(&view, group.clone());
                    groups.insert(group.clone(), view.clone());
                    view
                };
                group_items.insert(group.clone(), items.clone());
                group_selected.insert(group.clone(), selected.clone());
                let tabs = items
                    .iter()
                    .map(|id| {
                        self.registry
                            .wrapper(id)
                            .ok_or_else(|| DockLayoutError::UnknownItem(id.clone()))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let generated = match &group {
                    SnapshotGroupKey::Generated(id) => Some(self.generated_options(*id, items)),
                    SnapshotGroupKey::Authored(_) => None,
                };
                let tab_position = match &group {
                    SnapshotGroupKey::Authored(id) => self.registry.group_position(id),
                    SnapshotGroupKey::Generated(_) => {
                        generated.unwrap_or_default().tab_strip_position
                    }
                };
                let compact_tabs = match &group {
                    SnapshotGroupKey::Authored(id) => self.registry.group_compact_tabs(id),
                    SnapshotGroupKey::Generated(_) => generated.unwrap_or_default().compact_tabs,
                };
                let show_when_empty = match &group {
                    SnapshotGroupKey::Authored(id) => self.registry.group_show_when_empty(id),
                    SnapshotGroupKey::Generated(_) => false,
                };
                let visibility = if items.is_empty() && !show_when_empty {
                    Visibility::Collapsed
                } else {
                    Visibility::Visible
                };
                let selected_item = selected
                    .as_ref()
                    .and_then(|selected| self.registry.items.get(selected));
                let has_pin = selected_item.is_some_and(|item| item.can_pin_value());
                let has_bottom_header =
                    tab_position == TabStripPosition::Bottom && selected_item.is_some();
                let title_visibility = if has_bottom_header {
                    Visibility::Visible
                } else {
                    Visibility::Collapsed
                };
                let pin_visibility = if has_pin {
                    Visibility::Visible
                } else {
                    Visibility::Collapsed
                };
                let close_visibility = if selected_item.is_some_and(|item| item.can_close_value()) {
                    Visibility::Visible
                } else {
                    Visibility::Collapsed
                };
                let host = group_hosts
                    .entry(group.clone())
                    .or_insert_with(|| self.new_group_host(group))
                    .clone();
                planned_groups.insert(
                    group.clone(),
                    PlannedGroup {
                        view,
                        host: host.clone(),
                        tabs,
                        items: items.clone(),
                        selected: selected.clone(),
                        tab_position,
                        compact_tabs,
                        title: selected_item
                            .map(|item| item.title_value())
                            .unwrap_or_default(),
                        visibility,
                        title_visibility,
                        pin_visibility,
                        close_visibility,
                    },
                );
                Ok(RuntimeNode::Group {
                    host: host.container.clone(),
                })
            }
            SnapshotNode::Split {
                orientation,
                children: snapshot_children,
            } => {
                let split_address = SplitAddress {
                    root: root_kind.clone(),
                    path: path.to_vec(),
                };
                used_splits.insert(split_address.clone());
                let weights = snapshot_children
                    .iter()
                    .map(|child| child.weight)
                    .collect::<Vec<_>>();
                let children = snapshot_children
                    .iter()
                    .enumerate()
                    .map(|(index, child)| {
                        let mut child_path = path.to_vec();
                        child_path.push(index);
                        self.plan_node(
                            &child.node,
                            groups,
                            group_hosts,
                            planned_groups,
                            planned_splits,
                            group_items,
                            group_roots,
                            group_selected,
                            used_groups,
                            used_splits,
                            root_kind.clone(),
                            &child_path,
                        )
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let (grid, mut splitters) = self
                    .splits_by_address
                    .get(&split_address)
                    .cloned()
                    .unwrap_or_else(|| (Grid::new(), Vec::new()));
                while splitters.len() < children.len().saturating_sub(1) {
                    let index = splitters.len();
                    let splitter = SplitterHost::new_host();
                    self.wire_splitter(&splitter, grid.clone(), split_address.clone(), index);
                    splitters.push(splitter);
                }
                splitters.truncate(children.len().saturating_sub(1));
                planned_splits.insert(
                    split_address,
                    PlannedSplit {
                        grid: grid.clone(),
                        splitters,
                        orientation: *orientation,
                        weights,
                    },
                );
                Ok(RuntimeNode::Split {
                    children,
                    grid,
                    orientation: *orientation,
                })
            }
        }
    }

    fn new_group_host(&self, group: &SnapshotGroupKey) -> GroupRuntimeHost {
        let container = Grid::new();
        container.set_rows(vec![GridLength::Star(1.0)]);
        container.set_columns(vec![GridLength::Star(1.0)]);

        let content_header = Grid::new();
        content_header.set_rows(vec![
            GridLength::Fixed(6.0),
            GridLength::Auto,
            GridLength::Fixed(6.0),
        ]);
        // Action columns are Auto: a collapsed action takes no space, so the visible actions stay
        // packed at the trailing edge like the reference's horizontal StackPanel.
        content_header.set_columns(vec![
            GridLength::Fixed(8.0),
            GridLength::Star(1.0),
            GridLength::Fixed(8.0),
            GridLength::Auto,
            GridLength::Auto,
            GridLength::Fixed(8.0),
        ]);
        content_header.set_min_height(CONTENT_HEADER_HEIGHT);
        // WinUI.Dock's `ContentOptions` uses the dock fill (`DockFillDefaultBrush`).
        content_header.set_background(Some(super::dock_fill_brush()));
        content_header.set_visibility(Visibility::Collapsed);

        let title = TextBlock::new();
        title.set_foreground(themed_brush(BrushStyle::Foreground));
        title.set_font_weight(FontWeight(600));
        title.set_font_size(14.0);
        title.set_text_wrapping(crate::core::graphics::TextWrapping::Wrap);
        title.set_vertical_alignment(VerticalAlignment::Center);
        title.set_attached("Grid", "row", 1i32);
        title.set_attached("Grid", "column", 1i32);
        content_header.children().add(title.clone());

        let pin_button = Grid::new();
        // Keep the full button hit-testable without painting a surface over the title bar.
        pin_button.set_background(Some(Color::TRANSPARENT.into()));
        pin_button.set_width(TITLE_BUTTON_SIZE);
        pin_button.set_height(TITLE_BUTTON_SIZE);
        // Star tracks center the 16-pixel glyph in the 24-pixel button (reference padding 6).
        pin_button.set_rows(vec![GridLength::Star(1.0)]);
        pin_button.set_columns(vec![GridLength::Star(1.0)]);
        pin_button.set_vertical_alignment(VerticalAlignment::Center);
        pin_button.set_attached("Grid", "row", 1i32);
        pin_button.set_attached("Grid", "column", 3i32);
        pin_button.children().add(Self::private_icon(true));
        let weak_owner: Weak<crate::DockingControl> = self.owner.clone();
        let pin_group = group.clone();
        let target = self.selected_item_of(pin_group.clone());
        on_click(&pin_button, target, move |_| {
            let owner: Option<Rc<crate::DockingControl>> = weak_owner.upgrade();
            if let Some(owner) = owner {
                owner.handle_selected_item_pin(pin_group.clone());
            }
        });
        content_header.children().add(pin_button.clone());

        let close_button = Grid::new();
        // Keep the full button hit-testable without painting a surface over the content header.
        close_button.set_background(Some(Color::TRANSPARENT.into()));
        close_button.set_width(TITLE_BUTTON_SIZE);
        close_button.set_height(TITLE_BUTTON_SIZE);
        close_button.set_rows(vec![GridLength::Star(1.0)]);
        close_button.set_columns(vec![GridLength::Star(1.0)]);
        close_button.set_vertical_alignment(VerticalAlignment::Center);
        close_button.set_attached("Grid", "row", 1i32);
        close_button.set_attached("Grid", "column", 4i32);
        close_button.children().add(Self::private_icon(false));
        let weak_owner: Weak<crate::DockingControl> = self.owner.clone();
        let close_group = group.clone();
        let target = self.selected_item_of(close_group.clone());
        on_click(&close_button, target, move |_| {
            let owner: Option<Rc<crate::DockingControl>> = weak_owner.upgrade();
            if let Some(owner) = owner {
                owner.handle_selected_item_close(close_group.clone());
            }
        });
        content_header.children().add(close_button.clone());
        content_header.set_attached("Grid", "row", 0i32);
        content_header.set_attached("Grid", "column", 0i32);
        // WinUI.Dock activates a Document on any press inside it, even one its content handles
        // (`Document` registers `PointerPressed` with handledEventsToo). A press anywhere in the
        // group activates its selected Document; activating the active one is a no-op.
        let weak_owner: Weak<crate::DockingControl> = self.owner.clone();
        let reconciling = self.reconciling.clone();
        let pressed_group = group.clone();
        container.register_routed_handler_handled_too::<PointerEventArgs>(
            "on_pointer_pressed",
            Box::new(move |event, _| {
                if reconciling.get() || event.button != Some(crate::core::input::MouseButton::Left)
                {
                    return;
                }
                let owner: Option<Rc<crate::DockingControl>> = weak_owner.upgrade();
                if let Some(owner) = owner {
                    owner.handle_group_content_pressed(pressed_group.clone());
                }
            }),
        );

        let content_header_host = Grid::new();
        content_header_host.set_columns(vec![GridLength::Star(1.0)]);
        content_header_host.set_rows(vec![GridLength::Auto]);
        content_header_host.set_visibility(Visibility::Collapsed);
        content_header_host.children().add(content_header.clone());
        let content_header_rule = crate::core::ui::Rectangle::new();
        content_header_rule.set_height(1.0);
        content_header_rule.set_vertical_alignment(VerticalAlignment::Bottom);
        content_header_rule.set_fill(themed_brush(BrushStyle::Separator));
        content_header_rule.set_hit_test_visible(false);
        content_header_host
            .children()
            .add(content_header_rule.clone());

        GroupRuntimeHost {
            container,
            content_header,
            content_header_host,
            content_header_rule,
            title,
            pin_button,
            close_button,
            header_drag_handlers_bound: Rc::new(Cell::new(false)),
        }
    }

    fn private_icon(pin: bool) -> Rc<dyn UIElementExt> {
        chrome_icon(
            if pin {
                ChromeIcon::Pin
            } else {
                ChromeIcon::Close
            },
            themed_brush(BrushStyle::Foreground),
        )
    }

    fn apply_planned_group(&self, planned: &PlannedGroup) {
        for (id, tab) in planned.items.iter().zip(&planned.tabs) {
            let weak_owner = self.owner.clone();
            let pin_item = id.clone();
            tab.set_document_pin_action(
                self.can_pin(id),
                Rc::new(move || {
                    let owner: Option<Rc<crate::DockingControl>> = weak_owner.upgrade();
                    if let Some(owner) = owner {
                        owner.handle_tab_context_action(
                            pin_item.clone(),
                            crate::docking_control::DockTabContextAction::Pin,
                        );
                    }
                }),
            );
        }
        replace_group_items(&planned.view, planned.tabs.clone());
        planned.view.set_tab_strip_position(planned.tab_position);
        planned.view.set_tab_width_mode(if planned.compact_tabs {
            elwindui_custom_controls::TabWidthMode::Compact
        } else {
            elwindui_custom_controls::TabWidthMode::Equal
        });
        planned.view.set_close_button_presentation(
            if planned.tab_position == TabStripPosition::Top {
                CloseButtonPresentation::OnPointerOver
            } else {
                CloseButtonPresentation::Never
            },
        );
        if let Some(selected) = planned.selected.as_ref() {
            if let Some(index) = planned.items.iter().position(|item| item == selected) {
                planned.view.select_index(index);
            }
        }
        planned.host.container.children().clear();
        planned.host.container.set_visibility(planned.visibility);
        planned
            .host
            .content_header
            .set_visibility(planned.title_visibility);
        planned
            .host
            .content_header_host
            .set_visibility(planned.title_visibility);
        planned
            .host
            .pin_button
            .set_visibility(planned.pin_visibility);
        planned
            .host
            .close_button
            .set_visibility(planned.close_visibility);
        planned.view.set_attached_if_changed("Grid", "row", 0i32);
        planned.view.set_attached_if_changed("Grid", "column", 0i32);
        planned
            .view
            .set_content_header(Some(planned.host.content_header_host.clone()));
        self.bind_content_header_drag(&planned.host, &planned.view);
        planned.host.container.children().add(planned.view.clone());
        #[cfg(all(not(test), any(target_os = "macos", target_os = "windows")))]
        self.install_tab_context_menus(&planned.items);
    }

    fn bind_content_header_drag(&self, host: &GroupRuntimeHost, view: &Rc<CustomTabView>) {
        if host.header_drag_handlers_bound.replace(true) {
            return;
        }
        let weak_view: Weak<CustomTabView> = Rc::downgrade(view);
        host.content_header
            .register_routed_handler::<PointerEventArgs>(
                "on_pointer_pressed",
                Box::new(
                    move |event: &PointerEventArgs, args: &crate::core::input::RoutedEventArgs| {
                        if args.handled.get()
                            || event.button != Some(crate::core::input::MouseButton::Left)
                        {
                            return;
                        }
                        let view: Option<Rc<CustomTabView>> = weak_view.upgrade();
                        if let Some(view) = view {
                            view.forward_selected_item_pointer_event(TabItemPointerEvent::Pressed(
                                *event,
                            ));
                            args.handled.set(true);
                        }
                    },
                ),
            );

        let weak_view: Weak<CustomTabView> = Rc::downgrade(view);
        host.content_header
            .register_routed_handler::<PointerEventArgs>(
                "on_pointer_moved",
                Box::new(
                    move |event: &PointerEventArgs, args: &crate::core::input::RoutedEventArgs| {
                        if args.handled.get() {
                            return;
                        }
                        let view: Option<Rc<CustomTabView>> = weak_view.upgrade();
                        if let Some(view) = view {
                            view.forward_selected_item_pointer_event(TabItemPointerEvent::Moved(
                                *event,
                            ));
                            args.handled.set(true);
                        }
                    },
                ),
            );

        let weak_view: Weak<CustomTabView> = Rc::downgrade(view);
        host.content_header
            .register_routed_handler::<PointerEventArgs>(
                "on_pointer_released",
                Box::new(
                    move |event: &PointerEventArgs, args: &crate::core::input::RoutedEventArgs| {
                        if args.handled.get() {
                            return;
                        }
                        let view: Option<Rc<CustomTabView>> = weak_view.upgrade();
                        if let Some(view) = view {
                            view.forward_selected_item_pointer_event(
                                TabItemPointerEvent::Released(*event),
                            );
                            args.handled.set(true);
                        }
                    },
                ),
            );

        let weak_view: Weak<CustomTabView> = Rc::downgrade(view);
        host.content_header
            .register_routed_handler::<PointerEventArgs>(
                "on_pointer_canceled",
                Box::new(
                    move |event: &PointerEventArgs, args: &crate::core::input::RoutedEventArgs| {
                        if args.handled.get() {
                            return;
                        }
                        let view: Option<Rc<CustomTabView>> = weak_view.upgrade();
                        if let Some(view) = view {
                            view.forward_selected_item_pointer_event(
                                TabItemPointerEvent::Canceled(*event),
                            );
                            args.handled.set(true);
                        }
                    },
                ),
            );
    }

    #[cfg(all(not(test), any(target_os = "macos", target_os = "windows")))]
    fn install_tab_context_menus(&self, items: &[DockItemId]) {
        let closeable = items
            .iter()
            .map(|item| {
                self.registry
                    .items
                    .get(item)
                    .is_some_and(|item| item.can_close_value())
            })
            .collect::<Vec<_>>();
        for item in items {
            let Some(wrapper) = self.registry.wrapper(item) else {
                continue;
            };
            let Some(menu) = build_tab_context_menu(
                self.owner.clone(),
                item.clone(),
                self.registry
                    .items
                    .get(item)
                    .is_some_and(|item| item.can_close_value()),
                self.registry
                    .items
                    .get(item)
                    .is_some_and(|item| item.can_pin_value()),
                self.registry
                    .items
                    .get(item)
                    .is_some_and(|item| item.can_float_value()),
                items,
                &closeable,
            ) else {
                continue;
            };
            wrapper.set_context_menu(Some(menu));
        }
    }

    fn apply_planned_node(
        &self,
        node: &RuntimeNode,
        root_kind: RootKind,
        path: &[usize],
        splits: &BTreeMap<SplitAddress, PlannedSplit>,
        // Whether a fixed column holds the node, for the width and for the height.
        mut in_column: [bool; 2],
    ) -> Rc<dyn UIElementExt> {
        match node {
            RuntimeNode::Group { host } => host.clone(),
            RuntimeNode::Split { children, grid, .. } => {
                let address = SplitAddress {
                    root: root_kind.clone(),
                    path: path.to_vec(),
                };
                let planned = splits
                    .get(&address)
                    .expect("planned split must exist during commit");
                grid.children().clear();
                for (width, in_column) in [true, false].into_iter().zip(&mut in_column) {
                    *in_column |= (!path.is_empty() || is_across(planned.orientation, width))
                        && self.node_fixed_extent(node, width).is_some();
                }
                match planned.orientation {
                    SnapshotOrientation::Horizontal => {
                        grid.set_row_spacing(0.0);
                        grid.set_column_spacing(SPLITTER_HIT_SIZE);
                        grid.set_rows(vec![GridLength::Star(1.0)]);
                        let mut columns = Vec::new();
                        let mut column_constraints = Vec::new();
                        for (index, child) in children.iter().enumerate() {
                            columns.push(
                                self.node_fixed_extent(child, true)
                                    // The parts of a column share its length by weight.
                                    .filter(|_| !in_column[0])
                                    .map(GridLength::Fixed)
                                    .unwrap_or(GridLength::Star(snapshot_split_weight(
                                        planned.weights[index],
                                    ))),
                            );
                            let (authored_min, authored_max) = if in_column[0] {
                                (None, None)
                            } else {
                                self.node_extent_limits(child, true)
                            };
                            let mut child_path = path.to_vec();
                            child_path.push(index);
                            let element = self.apply_planned_node(
                                child,
                                root_kind.clone(),
                                &child_path,
                                splits,
                                in_column,
                            );
                            column_constraints.push(GridTrackConstraint {
                                min: element.min_width().or(authored_min),
                                max: element.max_width().or(authored_max),
                            });
                            element.as_ui_element().set_attached_if_changed(
                                "Grid",
                                "column",
                                index as i32,
                            );
                            grid.children().add(element);
                        }
                        grid.set_columns(columns);
                        grid.set_column_constraints(column_constraints);
                    }
                    SnapshotOrientation::Vertical => {
                        grid.set_column_spacing(0.0);
                        grid.set_row_spacing(SPLITTER_HIT_SIZE);
                        grid.set_columns(vec![GridLength::Star(1.0)]);
                        let mut rows = Vec::new();
                        let mut row_constraints = Vec::new();
                        for (index, child) in children.iter().enumerate() {
                            rows.push(
                                self.node_fixed_extent(child, false)
                                    // The parts of a column share its length by weight.
                                    .filter(|_| !in_column[1])
                                    .map(GridLength::Fixed)
                                    .unwrap_or(GridLength::Star(snapshot_split_weight(
                                        planned.weights[index],
                                    ))),
                            );
                            let (authored_min, authored_max) = if in_column[1] {
                                (None, None)
                            } else {
                                self.node_extent_limits(child, false)
                            };
                            let mut child_path = path.to_vec();
                            child_path.push(index);
                            let element = self.apply_planned_node(
                                child,
                                root_kind.clone(),
                                &child_path,
                                splits,
                                in_column,
                            );
                            row_constraints.push(GridTrackConstraint {
                                min: element.min_height().or(authored_min),
                                max: element.max_height().or(authored_max),
                            });
                            element.as_ui_element().set_attached_if_changed(
                                "Grid",
                                "row",
                                index as i32,
                            );
                            grid.children().add(element);
                        }
                        grid.set_rows(rows);
                        grid.set_row_constraints(row_constraints);
                    }
                }
                // The Grid that resolves the pane tracks also arranges the splitters, so a track
                // change always moves them in the same pass. Added after the panes to stay on top.
                for (index, splitter) in planned.splitters.iter().enumerate() {
                    splitter.configure(planned.orientation, index);
                    self.wire_splitter(splitter, grid.clone(), address.clone(), index);
                    grid.children().add(splitter.clone());
                }
                grid.clone()
            }
        }
    }

    /// Reads the group's selected item, for a handler on the group's own elements.
    fn selected_item_of(
        &self,
        group: SnapshotGroupKey,
    ) -> impl Fn() -> Option<DockItemId> + 'static {
        let weak_owner: Weak<crate::DockingControl> = self.owner.clone();
        move || {
            let owner: Option<Rc<crate::DockingControl>> = weak_owner.upgrade();
            owner?.selected_item_of(&group)
        }
    }

    fn wire_group_callbacks(&self, view: &Rc<CustomTabView>, group: SnapshotGroupKey) {
        let weak_owner: Weak<crate::DockingControl> = self.owner.clone();
        let reconciling = self.reconciling.clone();
        let selected_group = group.clone();
        view.set_on_selected_index_change(Box::new(move |index| {
            if reconciling.get() {
                return;
            }
            let owner: Option<Rc<crate::DockingControl>> = weak_owner.upgrade();
            if let Some(owner) = owner {
                owner.handle_group_selected(selected_group.clone(), index);
            }
        }));
        // Pressing the tab that is already selected changes no selection but must still activate
        // its Document, so the active marker can move to another group (WinUI.Dock activates on
        // every tab press). Activation of an already active item is a no-op.
        let weak_owner: Weak<crate::DockingControl> = self.owner.clone();
        let reconciling = self.reconciling.clone();
        let pressed_group = group.clone();
        view.set_on_tab_pressed(Some(Box::new(move |index| {
            if reconciling.get() {
                return;
            }
            let owner: Option<Rc<crate::DockingControl>> = weak_owner.upgrade();
            if let Some(owner) = owner {
                owner.handle_group_selected(pressed_group.clone(), index);
            }
        })));

        let weak_owner: Weak<crate::DockingControl> = self.owner.clone();
        let reconciling = self.reconciling.clone();
        let close_group = group.clone();
        view.set_on_close_request(Box::new(move |index| {
            if reconciling.get() {
                return;
            }
            let owner: Option<Rc<crate::DockingControl>> = weak_owner.upgrade();
            if let Some(owner) = owner {
                owner.handle_group_close(close_group.clone(), index);
            }
        }));

        let weak_owner: Weak<crate::DockingControl> = self.owner.clone();
        let reconciling = self.reconciling.clone();
        let start_group = group.clone();
        view.set_on_tab_drag_started(Box::new(move |args| {
            if reconciling.get() {
                return;
            }
            let owner: Option<Rc<crate::DockingControl>> = weak_owner.upgrade();
            if let Some(owner) = owner {
                owner.handle_tab_drag_started(start_group.clone(), args);
            }
        }));

        let weak_owner: Weak<crate::DockingControl> = self.owner.clone();
        let reconciling = self.reconciling.clone();
        let moved_group = group.clone();
        view.set_on_tab_drag_moved(Box::new(move |args| {
            if reconciling.get() {
                return;
            }
            let owner: Option<Rc<crate::DockingControl>> = weak_owner.upgrade();
            if let Some(owner) = owner {
                owner.handle_tab_drag_moved(moved_group.clone(), args);
            }
        }));

        let weak_owner: Weak<crate::DockingControl> = self.owner.clone();
        let reconciling = self.reconciling.clone();
        view.set_on_tab_drag_completed(Box::new(move |args| {
            if reconciling.get() {
                return;
            }
            let owner: Option<Rc<crate::DockingControl>> = weak_owner.upgrade();
            if let Some(owner) = owner {
                owner.handle_tab_drag_completed(group.clone(), args);
            }
        }));
    }

    fn wire_splitter(
        &self,
        host: &Rc<SplitterHost>,
        grid: Rc<Grid>,
        address: SplitAddress,
        boundary: usize,
    ) {
        let start_host: Weak<SplitterHost> = Rc::downgrade(host);
        let weak_owner: Weak<crate::DockingControl> = self.owner.clone();
        let reconciling = self.reconciling.clone();
        let start_grid: Weak<Grid> = Rc::downgrade(&grid);
        let start_address = address.clone();
        let on_started = Box::new(move |args: GridSplitterResizeStartedEventArgs| {
            if reconciling.get() {
                return;
            }
            let owner: Option<Rc<crate::DockingControl>> = weak_owner.upgrade();
            let start_grid: Option<Rc<Grid>> = start_grid.upgrade();
            if let (Some(owner), Some(start_grid)) = (owner, start_grid) {
                let started = owner.handle_splitter_started(
                    start_address.clone(),
                    boundary,
                    start_grid.clone(),
                    args,
                );
                if !started && let Some(host) = start_host.upgrade() {
                    // Another splitter is being dragged, and only one resize is stored.
                    host.with_splitter(|splitter| splitter.abandon_resize());
                }
            }
        });

        let weak_owner: Weak<crate::DockingControl> = self.owner.clone();
        let reconciling = self.reconciling.clone();
        let on_completed = Box::new(move |args: GridSplitterResizeCompletedEventArgs| {
            if reconciling.get() {
                return;
            }
            let owner: Option<Rc<crate::DockingControl>> = weak_owner.upgrade();
            if let Some(owner) = owner {
                owner.handle_splitter_completed(args);
            }
        });
        host.with_splitter(|splitter| {
            splitter.set_on_resize_started(on_started);
            splitter.set_on_resize_completed(on_completed);
        });
    }

    pub(crate) fn group_item(&self, group: &SnapshotGroupKey, index: usize) -> Option<DockItemId> {
        self.group_items
            .get(group)
            .and_then(|items| items.get(index))
            .cloned()
    }

    pub(crate) fn group_for_item(&self, item: &DockItemId) -> Option<(SnapshotGroupKey, usize)> {
        self.group_items.iter().find_map(|(group, items)| {
            items
                .iter()
                .position(|candidate| candidate == item)
                .map(|index| (group.clone(), index))
        })
    }

    pub(crate) fn group_items_for(&self, group: &SnapshotGroupKey) -> Option<Vec<DockItemId>> {
        self.group_items.get(group).cloned()
    }

    pub(crate) fn can_close(&self, item: &DockItemId) -> bool {
        self.registry
            .items
            .get(item)
            .is_some_and(|item| item.can_close_value())
    }

    pub(crate) fn all_closeable(&self, items: &[DockItemId]) -> bool {
        items.iter().all(|item| {
            self.registry
                .items
                .get(item)
                .is_some_and(|item| item.can_close_value())
        })
    }

    pub(crate) fn context_floating_bounds(&self, item: &DockItemId) -> Option<crate::Rect> {
        let (group, _) = self.group_for_item(item)?;
        self.context_group_floating_bounds(&group)
    }

    pub(crate) fn context_group_floating_bounds(
        &self,
        group: &SnapshotGroupKey,
    ) -> Option<crate::Rect> {
        let group = self.groups.get(group).cloned()?;
        let group_node: Rc<dyn UIElementExt> = group;
        let arranged = SurfaceRegistry::bounds_in_host_root(&group_node)?;
        Some(crate::Rect {
            x: 120.0,
            y: 120.0,
            width: arranged.width.max(super::metrics::FLOATING_MIN_WIDTH),
            height: arranged.height.max(super::metrics::FLOATING_MIN_HEIGHT),
        })
    }

    /// Side for pinning `item`: its runtime preferred side, otherwise the reference shape rule —
    /// a group narrower than tall picks the nearer of Left/Right, any other the nearer of
    /// Top/Bottom, measured from the group's surface-local origin.
    pub(crate) fn pin_side(&self, item: &DockItemId) -> Option<crate::DockSide> {
        if let Some(side) = self.preferred_sides.get(item) {
            return Some(*side);
        }
        let key = self
            .group_items
            .iter()
            .find(|(_, items)| items.iter().any(|candidate| candidate == item))
            .map(|(key, _)| key)?;
        let group_view = self.groups.get(key)?;
        let group_node: Rc<dyn UIElementExt> = group_view.clone();
        let root = self.group_roots.get(key)?;
        let surface = self.surfaces.surface_for_root(root)?;
        let bounds = SurfaceRegistry::surface_bounds(&surface)?;
        let group_bounds = SurfaceRegistry::bounds_in_surface_local(&group_node, &surface)?;
        if !group_bounds.x.is_finite() || !group_bounds.y.is_finite() {
            return None;
        }
        Some(if group_bounds.width < group_bounds.height {
            if group_bounds.x < bounds.width - group_bounds.x {
                crate::DockSide::Left
            } else {
                crate::DockSide::Right
            }
        } else if group_bounds.y < bounds.height - group_bounds.y {
            crate::DockSide::Top
        } else {
            crate::DockSide::Bottom
        })
    }

    pub(crate) fn set_preferred_side(&mut self, item: DockItemId, side: crate::DockSide) {
        self.preferred_sides.insert(item, side);
    }

    /// Root and side of an auto-hidden item, for docking it back to the same root edge.
    pub(crate) fn auto_hide_location(&self, item: &DockItemId) -> Option<(RootKind, DockSide)> {
        self.auto_hide_roots.get(item).cloned()
    }

    fn item_root(&self, item: &DockItemId) -> Option<RootKind> {
        match self.owners.get(item)? {
            RuntimePresentationOwner::Group(group) => self.group_roots.get(group).cloned(),
            RuntimePresentationOwner::FloatingGroup { root, .. } => Some(RootKind::Floating(*root)),
            RuntimePresentationOwner::AutoHide { root } => Some(root.clone()),
            RuntimePresentationOwner::None => None,
        }
    }

    fn surface_runtime(&self, root: &RootKind) -> Option<&SurfaceRuntime> {
        match root {
            RootKind::Main => Some(&self.main_surface),
            RootKind::Floating(index) => self.floating.get(*index).map(|runtime| &runtime.surface),
        }
    }

    fn surface_runtime_mut(&mut self, root: &RootKind) -> Option<&mut SurfaceRuntime> {
        match root {
            RootKind::Main => Some(&mut self.main_surface),
            RootKind::Floating(index) => self
                .floating
                .get_mut(*index)
                .map(|runtime| &mut runtime.surface),
        }
    }

    /// Clears transient drag visuals on every surface except `root`, whose visuals the caller
    /// updates in place (no hide/show churn while the pointer stays on one surface).
    fn clear_previews_except(&mut self, root: &RootKind) {
        if root != &RootKind::Main {
            self.main_surface.preview.clear();
            self.main_surface.targets.clear();
            self.main_surface.insertion_marker.clear();
        }
        for (index, runtime) in self.floating.iter_mut().enumerate() {
            if root == &RootKind::Floating(index) {
                continue;
            }
            runtime.surface.preview.clear();
            runtime.surface.targets.clear();
            runtime.surface.insertion_marker.clear();
        }
    }

    fn clear_previews(&mut self) {
        self.main_surface.preview.clear();
        self.main_surface.targets.clear();
        self.main_surface.insertion_marker.clear();
        for runtime in &mut self.floating {
            runtime.surface.preview.clear();
            runtime.surface.targets.clear();
            runtime.surface.insertion_marker.clear();
        }
    }

    fn clear_auto_hide_presentations(&mut self) {
        self.main_surface.auto_hide.close();
        for runtime in &mut self.floating {
            runtime.surface.auto_hide.close();
        }
    }
}

impl RuntimeRealization {
    fn detach_existing_tree(&mut self) {
        // Every surface lets go of its old content before any new parent takes it: removing an
        // element from its old parent afterwards would cut it off from the new one.
        self.main_surface.detach_main_child();
        if let Some(root) = self.root.as_ref() {
            detach_runtime_node(root);
        }
        self.main_surface.auto_hide.suspend();
        self.main_surface.preview.clear();
        self.main_surface.targets.clear();
        self.main_surface.insertion_marker.clear();
        for runtime in &mut self.floating {
            runtime.surface.auto_hide.suspend();
            runtime.surface.preview.clear();
            runtime.surface.targets.clear();
            runtime.surface.insertion_marker.clear();
            runtime.surface.detach_main_child();
            runtime.surface.surface.content_root().children().clear();
            detach_runtime_node(&runtime.node);
        }
    }

    fn detach_before_attach(&mut self, desired: &BTreeMap<DockItemId, RuntimePresentationOwner>) {
        // Clear every old tab parent before any desired parent is built. This makes the ownership
        // transition explicit and prevents CustomTabView's duplicate-parent guard from seeing a
        // wrapper in two visual collections during reconciliation.
        for (item, current) in &self.owners {
            if desired.get(item) == Some(current) {
                continue;
            }
            match current {
                RuntimePresentationOwner::Group(group)
                | RuntimePresentationOwner::FloatingGroup { group, .. } => {
                    if let Some(view) = self.groups.get(group) {
                        view.replace_children(Vec::new());
                    }
                }
                RuntimePresentationOwner::AutoHide { .. } | RuntimePresentationOwner::None => {}
            }
        }
    }
}

#[cfg(all(not(test), any(target_os = "macos", target_os = "windows")))]
fn build_tab_context_menu(
    owner: Weak<crate::DockingControl>,
    item: DockItemId,
    can_close: bool,
    can_pin: bool,
    can_float: bool,
    group_items: &[DockItemId],
    closeable: &[bool],
) -> Option<Rc<dyn MenuExt>> {
    let menu = new_docking_menu()?;
    let index = group_items
        .iter()
        .position(|candidate| candidate == &item)?;
    add_tab_context_item(
        &menu,
        "Close",
        can_close,
        owner.clone(),
        item.clone(),
        crate::docking_control::DockTabContextAction::Close,
    );
    add_tab_context_item(
        &menu,
        "Close Others",
        closeable
            .iter()
            .enumerate()
            .any(|(candidate, closeable)| candidate != index && *closeable),
        owner.clone(),
        item.clone(),
        crate::docking_control::DockTabContextAction::CloseOthers,
    );
    add_tab_context_item(
        &menu,
        "Close Tabs to Left",
        closeable[..index].iter().any(|closeable| *closeable),
        owner.clone(),
        item.clone(),
        crate::docking_control::DockTabContextAction::CloseTabsToLeft,
    );
    add_tab_context_item(
        &menu,
        "Close Tabs to Right",
        closeable[index + 1..].iter().any(|closeable| *closeable),
        owner.clone(),
        item.clone(),
        crate::docking_control::DockTabContextAction::CloseTabsToRight,
    );
    add_tab_context_item(
        &menu,
        "Float",
        can_float,
        owner.clone(),
        item.clone(),
        crate::docking_control::DockTabContextAction::Float,
    );
    add_tab_context_item(
        &menu,
        "Auto Hide / Pin",
        can_pin,
        owner,
        item,
        crate::docking_control::DockTabContextAction::Pin,
    );
    Some(menu)
}

#[cfg(all(not(test), any(target_os = "macos", target_os = "windows")))]
fn add_tab_context_item(
    menu: &Rc<dyn MenuExt>,
    text: &str,
    enabled: bool,
    owner: Weak<crate::DockingControl>,
    item: DockItemId,
    action: crate::docking_control::DockTabContextAction,
) {
    let menu_item = new_docking_menu_item();
    menu_item.set_text(text);
    menu_item.set_enabled(enabled);
    menu_item.set_on_select(Box::new(move || {
        // Explicitly typed (issue #239): rust-analyzer, unlike rustc, cannot infer `owner`'s
        // type from an inline `if let Some(owner) = owner.upgrade() { owner.method(...) }` here.
        let owner: Option<Rc<crate::DockingControl>> = owner.upgrade();
        if let Some(owner) = owner {
            owner.handle_tab_context_action(item.clone(), action);
        }
    }));
    // The menu's item list keeps the Core `MenuItem` (and so its native peer and AppKit target)
    // alive for as long as the menu exists.
    menu.items().add(menu_item);
}

#[cfg(not(test))]
fn new_docking_menu() -> Option<Rc<dyn MenuExt>> {
    Some(crate::core::ui::Menu::new() as Rc<dyn MenuExt>)
}

#[cfg(not(test))]
fn new_docking_menu_item() -> Rc<dyn MenuItemExt> {
    crate::core::ui::MenuItem::new() as Rc<dyn MenuItemExt>
}

fn detach_runtime_node(node: &RuntimeNode) {
    match node {
        RuntimeNode::Group { host } => {
            host.children().clear();
        }
        RuntimeNode::Split { children, grid, .. } => {
            for child in children {
                detach_runtime_node(child);
            }
            grid.children().clear();
        }
    }
}

fn snapshot_split_weight(weight: f32) -> f32 {
    if weight.is_finite() && weight > 0.0 {
        weight
    } else {
        1.0
    }
}

/// Result of hovering a Document drag over a surface; see `RuntimeRealization::resolve_drop`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DropResolution {
    pub(crate) root: RootKind,
    pub(crate) hovered_group: Option<Rect>,
    pub(crate) target: Option<ResolvedDockTarget>,
}

/// Arranged size of a surface for sizing its auto-hide pane, or zero while its layout is pending:
/// the surface then sizes the pane itself when it is arranged.
fn surface_extent(surface: &Rc<DockSurfaceView>) -> Size {
    Size {
        width: surface.arranged_width().unwrap_or(0.0),
        height: surface.arranged_height().unwrap_or(0.0),
    }
}

fn contains(bounds: Rect, point: Point) -> bool {
    point.x >= bounds.x
        && point.y >= bounds.y
        && point.x <= bounds.x + bounds.width
        && point.y <= bounds.y + bounds.height
}

/// Resolves a pointer already expressed in one surface's local coordinate space. Keeping this
/// separate from the screen/root conversion makes the target facts and preview geometry one
/// operation: the exact object returned here is also the object used by the drag commit path.
/// Resolves a drop only where its target is drawn: a root-edge target rect, or one of the five
/// compass cells of the deepest group under the pointer. Also returns that hovered group, which
/// keeps its compass visible while no cell is resolved.
fn resolve_local_target(
    root: RootKind,
    surface_bounds: Rect,
    surface_local_point: Point,
    groups: impl IntoIterator<Item = (SnapshotGroupKey, Rect)>,
) -> (Option<(SnapshotGroupKey, Rect)>, Option<ResolvedDockTarget>) {
    if !valid_preview_rect(surface_bounds)
        || !surface_local_point.x.is_finite()
        || !surface_local_point.y.is_finite()
        || !contains(surface_bounds, surface_local_point)
    {
        return (None, None);
    }
    let mut deepest = None;
    let mut smallest_area = f32::INFINITY;
    for (key, bounds) in groups {
        if !valid_preview_rect(bounds) || !contains(bounds, surface_local_point) {
            continue;
        }
        let area = bounds.width * bounds.height;
        if area < smallest_area {
            smallest_area = area;
            deepest = Some((key, bounds));
        }
    }

    let surface_size = Size {
        width: surface_bounds.width,
        height: surface_bounds.height,
    };
    // Floating surfaces have no root-edge targets, like the WinUI.Dock reference.
    let root_target = [
        crate::DockTarget::DockLeft,
        crate::DockTarget::DockTop,
        crate::DockTarget::DockRight,
        crate::DockTarget::DockBottom,
    ]
    .into_iter()
    .filter(|_| root == RootKind::Main)
    .find(|target| {
        root_target_rect(*target, surface_size).is_some_and(|rect| {
            contains(
                Rect {
                    x: surface_bounds.x + rect.x,
                    y: surface_bounds.y + rect.y,
                    ..rect
                },
                surface_local_point,
            )
        })
    });
    if let Some(target) = root_target {
        let resolved =
            outer_preview(surface_bounds, target).map(|preview_rect| ResolvedDockTarget {
                root,
                target,
                group: None,
                group_bounds: None,
                preview_rect,
                tab_insert_index: None,
            });
        return (deepest, resolved);
    }

    let Some((group, bounds)) = deepest.clone() else {
        return (None, None);
    };
    let target = [
        crate::DockTarget::Center,
        crate::DockTarget::SplitLeft,
        crate::DockTarget::SplitTop,
        crate::DockTarget::SplitRight,
        crate::DockTarget::SplitBottom,
    ]
    .into_iter()
    .find(|target| {
        group_target_rect(*target, bounds).is_some_and(|rect| contains(rect, surface_local_point))
    });
    let resolved = target.and_then(|target| {
        Some(ResolvedDockTarget {
            root,
            target,
            group: Some(group),
            group_bounds: Some(bounds),
            preview_rect: group_preview(bounds, target)?,
            tab_insert_index: None,
        })
    });
    (deepest, resolved)
}

#[cfg(test)]
pub(crate) fn resolve_local_target_for_test(
    root: RootKind,
    surface_bounds: Rect,
    surface_local_point: Point,
    groups: Vec<(SnapshotGroupKey, Rect)>,
) -> Option<ResolvedDockTarget> {
    resolve_local_target(root, surface_bounds, surface_local_point, groups).1
}

fn auto_hide_root(entry: &SnapshotAutoHideEntry, floating_count: usize) -> RootKind {
    entry
        .return_state
        .floating_root
        .filter(|index| *index < floating_count)
        .map(RootKind::Floating)
        .unwrap_or(RootKind::Main)
}

fn group_identity(node: &SnapshotNode) -> Vec<SnapshotGroupKey> {
    fn visit(node: &SnapshotNode, groups: &mut BTreeSet<SnapshotGroupKey>) {
        match node {
            SnapshotNode::Group { group, .. } => {
                groups.insert(group.clone());
            }
            SnapshotNode::Split { children, .. } => {
                for child in children {
                    visit(&child.node, groups);
                }
            }
        }
    }
    let mut groups = BTreeSet::new();
    visit(node, &mut groups);
    groups.into_iter().collect()
}

fn outer_preview(surface: Rect, target: crate::DockTarget) -> Option<Rect> {
    let preview = match target {
        crate::DockTarget::DockLeft => Rect {
            x: surface.x,
            y: surface.y,
            width: surface.width * 0.5,
            height: surface.height,
        },
        crate::DockTarget::DockRight => Rect {
            x: surface.x + surface.width * 0.5,
            y: surface.y,
            width: surface.width * 0.5,
            height: surface.height,
        },
        crate::DockTarget::DockTop => Rect {
            x: surface.x,
            y: surface.y,
            width: surface.width,
            height: surface.height * 0.5,
        },
        crate::DockTarget::DockBottom => Rect {
            x: surface.x,
            y: surface.y + surface.height * 0.5,
            width: surface.width,
            height: surface.height * 0.5,
        },
        _ => return None,
    };
    valid_preview_rect(preview).then_some(preview)
}

fn group_preview(group: Rect, target: crate::DockTarget) -> Option<Rect> {
    let preview = match target {
        crate::DockTarget::Center => group,
        crate::DockTarget::SplitLeft => Rect {
            x: group.x,
            y: group.y,
            width: group.width * 0.5,
            height: group.height,
        },
        crate::DockTarget::SplitRight => Rect {
            x: group.x + group.width * 0.5,
            y: group.y,
            width: group.width * 0.5,
            height: group.height,
        },
        crate::DockTarget::SplitTop => Rect {
            x: group.x,
            y: group.y,
            width: group.width,
            height: group.height * 0.5,
        },
        crate::DockTarget::SplitBottom => Rect {
            x: group.x,
            y: group.y + group.height * 0.5,
            width: group.width,
            height: group.height * 0.5,
        },
        _ => return None,
    };
    valid_preview_rect(preview).then_some(preview)
}

fn valid_preview_rect(rect: Rect) -> bool {
    rect.x.is_finite()
        && rect.y.is_finite()
        && rect.width.is_finite()
        && rect.height.is_finite()
        && rect.width >= 0.0
        && rect.height >= 0.0
}

fn desired_owners(
    snapshot: &crate::snapshot::DockLayoutSnapshot,
) -> BTreeMap<DockItemId, RuntimePresentationOwner> {
    fn visit(
        node: &SnapshotNode,
        floating_root: Option<usize>,
        out: &mut BTreeMap<DockItemId, RuntimePresentationOwner>,
    ) {
        match node {
            SnapshotNode::Group { group, items, .. } => {
                let owner = floating_root
                    .map(|root| RuntimePresentationOwner::FloatingGroup {
                        root,
                        group: group.clone(),
                    })
                    .unwrap_or_else(|| RuntimePresentationOwner::Group(group.clone()));
                for item in items {
                    out.insert(item.clone(), owner.clone());
                }
            }
            SnapshotNode::Split { children, .. } => {
                for child in children {
                    visit(&child.node, floating_root, out);
                }
            }
        }
    }
    let mut owners = BTreeMap::new();
    if let Some(root) = &snapshot.main_root {
        visit(root, None, &mut owners);
    }
    for (index, floating) in snapshot.floating_roots.iter().enumerate() {
        visit(&floating.root, Some(index), &mut owners);
    }
    for entries in &snapshot.auto_hide {
        for entry in entries {
            owners.insert(
                entry.item.clone(),
                if entry.open {
                    RuntimePresentationOwner::AutoHide {
                        root: auto_hide_root(entry, snapshot.floating_roots.len()),
                    }
                } else {
                    RuntimePresentationOwner::None
                },
            );
        }
    }
    for entry in &snapshot.closed {
        owners.insert(entry.item.clone(), RuntimePresentationOwner::None);
    }
    owners
}

struct ReconcilingGuard(Rc<Cell<bool>>);

impl Drop for ReconcilingGuard {
    fn drop(&mut self) {
        self.0.set(false);
    }
}
