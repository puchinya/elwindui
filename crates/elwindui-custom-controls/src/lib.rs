//! Reusable templated custom controls shared by Docking and application code.

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

extern crate self as elwindui;

pub use elwindui_macros::{class, component};

pub mod core {
    pub use elwindui_core::*;
}

pub mod ui {
    pub use crate::{
        CustomGridSplitter, CustomGridSplitterExt, CustomListView, CustomListViewExt,
        CustomTabView, CustomTabViewExt, CustomTabViewItem, CustomTabViewItemExt,
    };
    pub use elwindui_core::ui::*;
}

mod chrome_icon;
mod custom_grid_splitter;
mod custom_list_view;
mod custom_tab_close_button;
mod custom_tab_content_presenter;
mod custom_tab_strip_presenter;
mod custom_tab_view;
mod custom_tab_view_item;
mod list_rows;
mod row_window;
mod support;
mod types;

pub use chrome_icon::{ChromeIcon, chrome_icon, repaint_chrome_icon};
#[doc(hidden)]
pub use custom_grid_splitter::MIN_STAR_WEIGHT;
pub use custom_grid_splitter::{CustomGridSplitter, CustomGridSplitterExt};
pub use custom_list_view::{CustomListView, CustomListViewExt};
pub(crate) use custom_tab_close_button::{CustomTabCloseButton, CustomTabCloseButtonExt};
pub(crate) use custom_tab_content_presenter::{
    CustomTabContentPresenter, CustomTabContentPresenterExt,
};
pub(crate) use custom_tab_strip_presenter::{CustomTabStripPresenter, CustomTabStripPresenterExt};
pub use custom_tab_view::{CustomTabView, CustomTabViewExt, TabItemPointerEvent};
pub use custom_tab_view_item::{CustomTabViewItem, CustomTabViewItemExt};
#[doc(hidden)]
pub use support::chrome_palette_is_dark;
pub(crate) use support::weak_self_from_visual_owner;
pub use types::{
    CloseButtonPresentation, GridResizeBehavior, GridResizeDirection, GridSplitterInputKind,
    GridSplitterResizeCompletedEventArgs, GridSplitterResizeDeltaEventArgs,
    GridSplitterResizeStartedEventArgs, ListSelectionMode, TabCloseRequested,
    TabCloseRequestedEventArgs, TabDragCompleted, TabDragCompletedEventArgs, TabDragMoved,
    TabDragMovedEventArgs, TabDragStarted, TabDragStartedEventArgs, TabStripPosition, TabWidthMode,
};
