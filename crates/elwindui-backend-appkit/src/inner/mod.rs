//! Raw per-control AppKit plumbing — every type here is `Inner`-prefixed and private to
//! this crate. `native_ui` composes these as plain fields and calls into them.
//!
//! One file per control family; see `lib.rs` for the crate's layering.

pub(crate) mod backdrop;
pub(crate) mod button;
mod check_box;
mod dropdown;
pub(crate) mod main_menu;
mod menu;
pub(crate) mod popup;
mod radio_button;
mod scroll_view;
mod slider;
mod tab_view;
mod text;
mod toggle_switch;
mod tray_icon;
mod window;

pub(crate) use button::InnerButton;
pub(crate) use check_box::InnerCheckBox;
pub(crate) use dropdown::InnerDropdown;
pub(crate) use menu::{InnerMenu, InnerMenuBar, InnerMenuBarItem, InnerMenuItem};
pub use popup::{AppKitPopupHandle, AppKitPopupHost};
pub(crate) use radio_button::InnerRadioButton;
pub(crate) use scroll_view::InnerScrollView;
pub(crate) use slider::InnerSlider;
pub(crate) use tab_view::InnerTabView;
pub(crate) use text::{InnerPasswordBox, InnerTextArea, InnerTextBox};
pub(crate) use toggle_switch::InnerToggleSwitch;
pub(crate) use tray_icon::InnerTrayIcon;
pub(crate) use window::InnerWindow;
