//! Interactive system tray demo showcasing `#[elwindui::component(inherits TrayIcon)]`.
//!
//! Demonstrates:
//! - Existing `IconSource` (`SystemIcon` and custom `VectorImage`) as the tray icon, dynamically
//!   switched via reactive binding.
//! - Both declarative `menu: Menu { MenuItem { .. } }` (`Native` and `Custom` presentation) and
//!   declarative arbitrary `popup: view! { .. }` on the same `TrayIcon` (left click toggles popup,
//!   right click opens menu).
//! - Resident lifecycle: closing the main window keeps the application running in the tray;
//!   selecting Quit calls `elwindui::application::exit()`.

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::application::ActivationPolicy;
use elwindui::core::base::{AffineTransform, Point, Rect, Size};
use elwindui::core::graphics::{
    Brush, Color, FillRule, IconSource, ImageSource, PathBuilder, SystemIcon, VectorFill,
    VectorGroup, VectorImageBuilder, VectorNode, VectorPaint, VectorPaintOrder, VectorPathNode,
    VectorShapeRendering,
};
use elwindui::core::ui::popup::{ContextMenuPresentation, PopupDismissAction};
use elwindui::core::ui::{TrayIconExt, WindowExt};
use std::rc::{Rc, Weak};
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
        ActivationPolicy, ContextMenuPresentation, IconSource, SystemIcon, format_tooltip,
        icon_for_index,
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

        #[observable(default = ActivationPolicy::Regular)]
        dock_policy: ActivationPolicy,

        #[computed(expr = format_tooltip(&icon_label, counter))]
        tooltip_text: String,

        #[computed(expr = match menu_presentation {
            ContextMenuPresentation::Native => String::from("Menu mode: Native (click to switch)"),
            ContextMenuPresentation::Custom => String::from("Menu mode: Custom (click to switch)"),
        })]
        presentation_label: String,

        #[computed(expr = match dock_policy {
            ActivationPolicy::Regular => String::from("Dock/Taskbar: Regular (click -> Hide from Dock)"),
            ActivationPolicy::Accessory => String::from("Dock/Taskbar: Accessory (click -> Show in Dock)"),
        })]
        dock_policy_label: String,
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

#[elwindui::component(inherits Window)]
struct TrayDemoWindow {
    #[bindable]
    vm: Rc<TrayDemoViewModel>,

    #[state(default = Weak::new())]
    window_ref: Weak<TrayDemoWindow>,

    body: view! {
        title: "ElwindUI Tray Demo"
        width: 460.0
        height: 280.0

        content: VerticalLayout {
            margin: 16.0
            spacing: 10.0
            TextBlock {
                text: "System Tray Demo — Left click tray icon for DSL popup, right click for menu."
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
                    text: "Switch Tray Icon"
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
            HorizontalLayout {
                spacing: 8.0
                Button {
                    text: "Hide Window"
                    on_click: || {
                        if let Some(w) = window_ref.upgrade() {
                            w.hide();
                        }
                    }
                }
                Button {
                    text: "Close Window (Keep Tray)"
                    on_click: || {
                        if let Some(w) = window_ref.upgrade() {
                            w.close();
                        }
                    }
                }
                Button {
                    text: "Quit App"
                    on_click: vm.quit
                }
            }
        }
    },
}

#[elwindui::component]
impl TrayDemoWindow {}

fn open_or_show_window(
    vm: Rc<TrayDemoViewModel>,
    slot: &Weak<TrayDemoWindow>,
) -> Weak<TrayDemoWindow> {
    if let Some(existing) = slot.upgrade() {
        existing.show();
        return slot.clone();
    }
    let window = elwindui::new!(TrayDemoWindow(vm: vm));
    let weak = Rc::downgrade(&window);
    window.set_window_ref(weak.clone());
    window.show();
    weak
}

#[elwindui::component(inherits TrayIcon)]
struct DemoTray {
    #[bindable]
    vm: Rc<TrayDemoViewModel>,

    #[state(default = Weak::new())]
    main_window: Weak<TrayDemoWindow>,

    body: view! {
        icon: vm.tray_icon
        tooltip: vm.tooltip_text
        menu_presentation: vm.menu_presentation

        menu: Menu {
            MenuItem {
                text: "Show Main Window"
                icon: Some(IconSource::System(SystemIcon::Refresh))
                on_select: || {
                    main_window = open_or_show_window(vm.clone(), &main_window);
                }
            }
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
                    text: "ElwindUI Tray Popup (DSL)"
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
                HorizontalLayout {
                    spacing: 8.0
                    Button {
                        text: "Show Window"
                        on_click: || {
                            main_window = open_or_show_window(vm.clone(), &main_window);
                        }
                    }
                    TrayPopupDismissButton {}
                }
                Button {
                    text: "Quit App"
                    on_click: vm.quit
                }
            }
        }
    },
}

#[elwindui::component]
impl DemoTray {}

#[elwindui::main]
fn main() {
    let vm = TrayDemoViewModel::new();
    let tray = elwindui::new!(DemoTray(vm: Rc::clone(&vm)));
    tray.show();
    let weak = open_or_show_window(vm, &Weak::new());
    tray.set_main_window(weak);
}
