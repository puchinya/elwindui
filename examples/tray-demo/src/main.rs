//! Pure tray-only system tray demo showcasing `#[elwindui::component(inherits TrayIcon)]`.
//!
//! Demonstrates:
//! - Tray-only application with zero `Window`s and `ActivationPolicy::Accessory` (hidden from
//!   the macOS Dock / app switcher and Windows taskbar).
//! - Existing `IconSource` (`SystemIcon` and custom `VectorImage`) as the tray icon, dynamically
//!   switched via reactive binding.
//! - Both declarative `menu: Menu { MenuItem { .. } }` (`Native` and `Custom` presentation) and
//!   declarative arbitrary `popup: view! { .. }` on the same `TrayIcon` (left click toggles popup,
//!   right click opens menu).
//! - Explicit clean exit via `elwindui::application::exit()`.

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::application::ActivationPolicy;
use elwindui::core::base::{AffineTransform, Point, Rect, Size};
use elwindui::core::graphics::{
    Brush, Color, FillRule, IconSource, ImageSource, PathBuilder, SystemIcon, VectorFill,
    VectorGroup, VectorImageBuilder, VectorNode, VectorPaint, VectorPaintOrder, VectorPathNode,
    VectorShapeRendering,
};
use elwindui::core::ui::popup::{ContextMenuPresentation, PopupDismissAction};
use elwindui::core::ui::{SurfaceBackdrop, TrayIconExt};
use std::rc::Rc;
use std::sync::Arc;

fn make_custom_vector_icon() -> IconSource {
    let mut path = PathBuilder::new();
    path.move_to(Point { x: 8.0, y: 1.5 });
    path.line_to(Point { x: 14.5, y: 8.0 });
    path.line_to(Point { x: 8.0, y: 14.5 });
    path.line_to(Point { x: 1.5, y: 8.0 });
    path.close();

    let node = VectorNode::Path(VectorPathNode {
        transform: AffineTransform::identity(),
        path: path.build().expect("valid diamond path"),
        fill: Some(VectorFill {
            paint: VectorPaint::Brush(Brush::Solid(Color::rgb(0, 153, 255))),
            opacity: 1.0,
            rule: FillRule::NonZero,
        }),
        stroke: None,
        paint_order: VectorPaintOrder::default(),
        rendering: VectorShapeRendering::default(),
        visibility: true,
    });
    let group = VectorGroup {
        children: Arc::from([node]),
        ..VectorGroup::default()
    };
    let vector = VectorImageBuilder::new(
        Size {
            width: 16.0,
            height: 16.0,
        },
        Rect {
            x: 0.0,
            y: 0.0,
            width: 16.0,
            height: 16.0,
        },
    )
    .expect("valid vector icon bounds")
    .root(group)
    .finish()
    .expect("valid custom vector icon");
    IconSource::Image(ImageSource::Vector(vector))
}

fn format_tooltip(icon_label: &str, counter: i32) -> String {
    format!("ElwindUI Tray ({icon_label}) — count: {counter}")
}

fn icon_for_index(index: usize) -> (IconSource, &'static str) {
    match index % 3 {
        0 => (IconSource::System(SystemIcon::Settings), "System::Settings"),
        1 => (IconSource::System(SystemIcon::Refresh), "System::Refresh"),
        _ => (make_custom_vector_icon(), "Custom Vector Diamond"),
    }
}

#[elwindui::viewmodel]
mod tray_demo_view_model {
    use super::{
        ActivationPolicy, ContextMenuPresentation, IconSource, SurfaceBackdrop, SystemIcon,
        format_tooltip, icon_for_index,
    };

    struct TrayDemoViewModel {
        #[observable(default = 0i32)]
        counter: i32,

        #[observable(default = 0usize)]
        icon_index: usize,

        #[observable(default = Some(IconSource::System(SystemIcon::Settings)))]
        tray_icon: Option<IconSource>,

        #[observable(default = String::from("System::Settings"))]
        icon_label: String,

        #[observable(default = ContextMenuPresentation::Native)]
        menu_presentation: ContextMenuPresentation,

        #[observable(default = ActivationPolicy::Accessory)]
        dock_policy: ActivationPolicy,

        #[observable(default = SurfaceBackdrop::System)]
        popup_backdrop: SurfaceBackdrop,

        #[computed(expr = format_tooltip(&icon_label, counter))]
        tooltip_text: String,

        #[computed(expr = match menu_presentation {
            ContextMenuPresentation::Native => String::from("Menu mode: Native (click to switch)"),
            ContextMenuPresentation::Custom => String::from("Menu mode: Custom (click to switch)"),
        })]
        presentation_label: String,

        #[computed(expr = match dock_policy {
            ActivationPolicy::Regular => String::from("Dock: Regular (click -> Hide from Dock)"),
            ActivationPolicy::Accessory => String::from("Dock: Accessory / Hidden (click -> Show)"),
        })]
        dock_policy_label: String,

        #[computed(expr = match popup_backdrop {
            SurfaceBackdrop::System => String::from("Backdrop: System (click to cycle)"),
            SurfaceBackdrop::Glass => String::from("Backdrop: Glass (click to cycle)"),
            SurfaceBackdrop::Translucent => String::from("Backdrop: Translucent (click to cycle)"),
            SurfaceBackdrop::Solid => String::from("Backdrop: Solid (click to cycle)"),
            SurfaceBackdrop::Transparent => String::from("Backdrop: Transparent (click to cycle)"),
        })]
        backdrop_label: String,
    }

    impl TrayDemoViewModel {
        fn increment(&self) {
            counter = counter + 1;
        }

        fn cycle_icon(&self) {
            let next = (icon_index + 1) % 3;
            let (icon, label) = icon_for_index(next);
            icon_index = next;
            tray_icon = Some(icon);
            icon_label = label.to_string();
        }

        fn toggle_menu_presentation(&self) {
            menu_presentation = match menu_presentation {
                ContextMenuPresentation::Native => ContextMenuPresentation::Custom,
                ContextMenuPresentation::Custom => ContextMenuPresentation::Native,
            };
        }

        fn toggle_dock_policy(&self) {
            let next = match dock_policy {
                ActivationPolicy::Regular => ActivationPolicy::Accessory,
                ActivationPolicy::Accessory => ActivationPolicy::Regular,
            };
            dock_policy = next;
            elwindui::application::set_activation_policy(next);
        }

        fn cycle_backdrop(&self) {
            popup_backdrop = match popup_backdrop {
                SurfaceBackdrop::System => SurfaceBackdrop::Glass,
                SurfaceBackdrop::Glass => SurfaceBackdrop::Translucent,
                SurfaceBackdrop::Translucent => SurfaceBackdrop::Solid,
                SurfaceBackdrop::Solid => SurfaceBackdrop::Transparent,
                SurfaceBackdrop::Transparent => SurfaceBackdrop::System,
            };
        }

        fn quit(&self) {
            elwindui::application::exit();
        }
    }
}

#[elwindui::component(inherits VerticalLayout)]
struct TrayPopupDismissButton {
    #[environment(popup_dismiss)]
    popup_dismiss: Option<PopupDismissAction>,

    body: view! {
        Button {
            text: "Close Popup"
            on_click: || {
                if let Some(action) = popup_dismiss {
                    action.dismiss();
                }
            }
        }
    },
}

#[elwindui::component]
impl TrayPopupDismissButton {}

#[elwindui::component(inherits TrayIcon)]
struct DemoTray {
    #[bindable]
    vm: Rc<TrayDemoViewModel>,

    body: view! {
        icon: vm.tray_icon
        tooltip: vm.tooltip_text
        menu_presentation: vm.menu_presentation
        popup_backdrop: vm.popup_backdrop

        menu: Menu {
            MenuItem {
                text: "Increment Counter (+1)"
                icon: Some(IconSource::System(SystemIcon::Add))
                on_select: vm.increment
            }
            MenuItem {
                text: "Switch Tray Icon"
                icon: Some(IconSource::System(SystemIcon::Settings))
                on_select: vm.cycle_icon
            }
            MenuItem {
                text: "Toggle Menu Presentation"
                icon: Some(IconSource::System(SystemIcon::Refresh))
                on_select: vm.toggle_menu_presentation
            }
            MenuItem {
                text: "Toggle Dock Visibility"
                icon: Some(IconSource::System(SystemIcon::Edit))
                on_select: vm.toggle_dock_policy
            }
            MenuItem {
                text: "Quit"
                icon: Some(IconSource::System(SystemIcon::Delete))
                on_select: vm.quit
            }
        }

        popup: view! {
            VerticalLayout {
                margin: 12.0
                spacing: 8.0
                TextBlock {
                    text: "ElwindUI Tray-Only Popup (DSL)"
                }
                TextBlock {
                    text: vm.tooltip_text
                }
                HorizontalLayout {
                    spacing: 8.0
                    Button {
                        text: "+1 Counter"
                        on_click: vm.increment
                    }
                    Button {
                        text: "Switch Icon"
                        on_click: vm.cycle_icon
                    }
                }
                Button {
                    text: vm.presentation_label
                    on_click: vm.toggle_menu_presentation
                }
                Button {
                    text: vm.dock_policy_label
                    on_click: vm.toggle_dock_policy
                }
                Button {
                    text: vm.backdrop_label
                    on_click: vm.cycle_backdrop
                }
                HorizontalLayout {
                    spacing: 8.0
                    TrayPopupDismissButton {}
                    Button {
                        text: "Quit App"
                        on_click: vm.quit
                    }
                }
            }
        }
    },
}

#[elwindui::component]
impl DemoTray {}

#[elwindui::main]
fn main() {
    elwindui::application::set_activation_policy(ActivationPolicy::Accessory);
    let vm = TrayDemoViewModel::new();
    let tray = elwindui::new!(DemoTray(vm: vm));
    tray.show();
}
