use super::core;
use super::core::base::Point;
use super::core::graphics::Brush;
use super::core::input::{MouseButton, PointerEventArgs};
use super::core::layout::Visibility;
use super::core::theme::BrushStyle;
use super::core::ui::{ControlExt, Grid, LayoutExt, UIElementExt};
use super::weak_self_from_visual_owner;
use super::{ChromeIcon, chrome_icon};
#[cfg(test)]
use std::cell::RefCell;
#[cfg(test)]
use std::collections::HashMap;
use std::rc::Rc;

#[cfg(test)]
thread_local! {
    static GLYPH_REBUILD_COUNTS: RefCell<HashMap<usize, usize>> = RefCell::new(HashMap::new());
}

/// Private close-slot control used by [`CustomTabViewItem`]'s authored header template.
#[elwindui::component(inherits Control)]
pub(crate) struct CustomTabCloseButton {
    #[environment(foreground)]
    palette_foreground: BrushStyle,
    #[state(default = false)]
    palette_dark: bool,
    #[prop(default = true)]
    slot_visible: bool,
    #[prop(default = false)]
    glyph_visible: bool,
    #[prop(default = false)]
    connected_chrome: bool,
    #[prop(default = ChromeIcon::Close)]
    glyph_kind: ChromeIcon,
    #[computed(expr = if connected_chrome { 24.0 } else { 32.0 })]
    slot_width: f32,
    #[computed(expr = 24.0)]
    slot_height: f32,
    #[state(default = None)]
    close_callback: Option<Rc<dyn Fn()>>,
    #[state(default = false)]
    pressed: bool,
    #[state(default = false)]
    pointer_over: bool,
    #[computed(expr = super::support::native_tab_action(pressed, pointer_over, palette_dark))]
    action_background: BrushStyle,
    #[state(default = false)]
    handlers_bound: bool,
    // A disabled action (WinUI `IsEnabled(false)`) ignores pointer input and Activate, reports
    // `disabled` to accessibility, and is drawn dimmed.
    #[state(default = true)]
    action_enabled: bool,
    #[state(default = None)]
    last_glyph_signature: Option<(bool, ChromeIcon, Option<Brush>)>,
    #[computed(expr = if slot_visible { Visibility::Visible } else { Visibility::Collapsed })]
    slot_visibility: Visibility,
    template: template_view!(|this: Self| {
        on_mount {
            this.sync_palette();
            this.bind_pointer_handlers();
            this.sync_glyph_paint();
        }
        on_update(glyph_visible, palette_foreground, palette_dark) {
            this.sync_palette();
            this.sync_glyph_paint();
        }
        Grid {
            rows: [core::layout::GridLength::Star(1.0)]
            columns: [core::layout::GridLength::Star(1.0)]
            width: slot_width
            height: slot_height
            vertical_alignment: core::layout::VerticalAlignment::Center
            visibility: slot_visibility
            Rectangle {
                fill: action_background
                corner_radius: 4.0
                hit_test_visible: false
            }
            Grid {
                rows: [core::layout::GridLength::Star(1.0)]
                columns: [core::layout::GridLength::Star(1.0)]
            }
        }
    }),
}

impl CustomTabCloseButton {
    fn sync_palette(&self) {
        let dark = super::support::native_tab_dark(self.palette_foreground());
        if self.palette_dark() != dark {
            self.set_palette_dark(dark);
        }
    }

    /// Appearance-only refresh (Issue #370): with a platform-default palette foreground, re-selects
    /// the palette and recolors the glyph in place. Returns whether this button follows the
    /// platform appearance; a concrete foreground does nothing.
    pub(crate) fn refresh_appearance(&self) -> bool {
        if !super::support::follows_platform_appearance(self.palette_foreground()) {
            return false;
        }
        self.sync_palette();
        self.sync_glyph_paint();
        true
    }

    /// Re-evaluates the palette (the platform appearance may have changed while the foreground
    /// stayed the platform default) and repaints the glyph with it. Explicit theme refresh only.
    pub(crate) fn refresh_palette(&self) {
        self.sync_palette();
        self.sync_glyph_paint();
    }

    /// The glyph brush last painted, if a glyph is shown.
    #[cfg(test)]
    pub(crate) fn painted_glyph_brush_for_test(&self) -> Option<Brush> {
        self.last_glyph_signature()
            .and_then(|signature| signature.2)
    }
}

#[elwindui::component]
impl CustomTabCloseButton {
    #[overrides]
    fn hit_test_content(&self) -> bool {
        self.slot_visible()
    }

    #[overrides]
    fn on_apply_template(&self) {
        self.set_height(24.0);
        self.set_vertical_alignment(core::layout::VerticalAlignment::Center);
        self.bind_pointer_handlers();
        self.sync_glyph_paint();
    }
}

impl CustomTabCloseButton {
    pub(crate) fn sync_glyph_paint(&self) {
        // A concrete glyph color that matches the tab palette, never the text backend's fixed
        // default, which the platform's dynamic text color does not follow (Issue #347).
        let foreground = self
            .glyph_visible()
            .then(|| super::support::chrome_glyph_brush(self.palette_dark()));
        let Some(slot_node) = core::visual_tree::find_all::<Grid>(self).into_iter().nth(1) else {
            return;
        };
        let Some(slot) = slot_node.as_any().downcast_ref::<Grid>() else {
            return;
        };
        let signature = (self.glyph_visible(), self.glyph_kind(), foreground.clone());
        let structure_matches = if signature.0 {
            slot.children().len() == 1
        } else {
            slot.children().len() == 0
        };
        if self.last_glyph_signature() == Some(signature.clone()) && structure_matches {
            return;
        }
        // Only the color changed (a palette or appearance change): repaint the retained glyph in
        // place, keeping its identity, instead of replacing it (Issue #370).
        let recolor_only = signature.0
            && structure_matches
            && self
                .last_glyph_signature()
                .is_some_and(|(visible, kind, _)| visible && kind == signature.1);
        if recolor_only
            && let Some(glyph) = slot.children().to_vec().into_iter().next()
            && super::repaint_chrome_icon(&glyph, self.glyph_kind(), foreground.clone())
        {
            self.set_last_glyph_signature(Some(signature));
            return;
        }
        slot.children().clear();
        if self.glyph_visible() {
            let glyph = chrome_icon(self.glyph_kind(), foreground);
            glyph.set_hit_test_visible(false);
            slot.children().add(glyph);
        }
        self.set_last_glyph_signature(Some(signature));
        #[cfg(test)]
        {
            let key = self as *const Self as usize;
            GLYPH_REBUILD_COUNTS.with(|counts| {
                *counts.borrow_mut().entry(key).or_default() += 1;
            });
        }
    }

    #[cfg(test)]
    pub(crate) fn glyph_rebuild_count_for_test(&self) -> usize {
        let key = self as *const Self as usize;
        GLYPH_REBUILD_COUNTS.with(|counts| counts.borrow().get(&key).copied().unwrap_or(0))
    }

    /// The click callback currently installed (also run by an accessibility Activate).
    pub(crate) fn current_close_callback(&self) -> Option<Rc<dyn Fn()>> {
        self.close_callback()
    }

    pub(crate) fn set_on_close(&self, callback: Option<Rc<dyn Fn()>>) {
        self.set_close_callback(callback);
    }

    /// Whether the action can run (WinUI `Control.IsEnabled`).
    pub(crate) fn is_action_enabled(&self) -> bool {
        self.action_enabled()
    }

    /// Enables or disables the action: a disabled button ignores pointer input and accessibility
    /// Activate, reports `disabled`, and is drawn at 40% opacity.
    pub(crate) fn set_action_enabled_state(&self, enabled: bool) {
        if self.action_enabled() == enabled {
            return;
        }
        self.set_action_enabled(enabled);
        if !enabled {
            self.set_pressed(false);
        }
        self.set_opacity(if enabled { 1.0 } else { 0.4 });
        if let Some(mut semantics) = self.intrinsic_accessibility_semantics() {
            semantics.state.disabled = !enabled;
            self.set_intrinsic_accessibility_semantics(semantics);
            self.request_accessibility_update();
        }
    }

    fn bind_pointer_handlers(&self) {
        if self.handlers_bound() {
            return;
        }
        let weak_self: std::rc::Weak<CustomTabCloseButton> = self.weak_self();
        let self_handle: Option<Rc<CustomTabCloseButton>> = weak_self.upgrade();
        if self_handle.is_none() {
            return;
        }
        self.set_handlers_bound(true);

        for (event_name, value) in [("on_pointer_entered", true), ("on_pointer_exited", false)] {
            let weak_self = weak_self.clone();
            self.register_routed_handler::<PointerEventArgs>(
                event_name,
                Box::new(move |_, _| {
                    let button: Option<Rc<CustomTabCloseButton>> = weak_self.upgrade();
                    if let Some(button) = button {
                        button.set_pointer_over(value);
                    }
                }),
            );
        }

        let weak_self = weak_self.clone();
        self.register_routed_handler::<PointerEventArgs>(
            "on_pointer_pressed",
            Box::new(move |event, args| {
                let button: Option<Rc<CustomTabCloseButton>> = weak_self.upgrade();
                if args.handled.get() || event.button != Some(MouseButton::Left) || button.is_none()
                {
                    return;
                }
                let button = button.expect("close button alive");
                if !button.slot_visible() || !button.action_enabled() {
                    return;
                }
                button.set_pressed(true);
                args.handled.set(true);
            }),
        );

        let weak_self: std::rc::Weak<CustomTabCloseButton> = self.weak_self();
        self.register_routed_handler::<PointerEventArgs>(
            "on_pointer_released",
            Box::new(move |event, args| {
                let button: Option<Rc<CustomTabCloseButton>> = weak_self.upgrade();
                let Some(button) = button else {
                    return;
                };
                if !button.pressed() || event.button != Some(MouseButton::Left) {
                    return;
                }
                button.set_pressed(false);
                args.handled.set(true);
                if button.slot_visible()
                    && button.action_enabled()
                    && button.contains_root_point(event.position)
                    && let Some(callback) = button.close_callback()
                {
                    callback();
                }
            }),
        );

        let weak_self: std::rc::Weak<CustomTabCloseButton> = self.weak_self();
        self.register_routed_handler::<PointerEventArgs>(
            "on_pointer_moved",
            Box::new(move |_, args| {
                let button: Option<Rc<CustomTabCloseButton>> = weak_self.upgrade();
                if let Some(button) = button {
                    if button.pressed() {
                        args.handled.set(true);
                    }
                }
            }),
        );

        let weak_self: std::rc::Weak<CustomTabCloseButton> = self.weak_self();
        self.register_routed_handler::<PointerEventArgs>(
            "on_pointer_canceled",
            Box::new(move |_, args| {
                let button: Option<Rc<CustomTabCloseButton>> = weak_self.upgrade();
                if let Some(button) = button {
                    button.set_pressed(false);
                    args.handled.set(true);
                }
            }),
        );
    }

    fn contains_root_point(&self, point: Point) -> bool {
        // Layout still pending has no offsets to compare with.
        self.flush_interactive_relayout();
        let mut offset = self.arranged_offset().unwrap_or(Point { x: 0.0, y: 0.0 });
        let mut parent = self.visual_parent();
        while let Some(element) = parent {
            let child_offset = element
                .arranged_offset()
                .unwrap_or(Point { x: 0.0, y: 0.0 });
            offset.x += child_offset.x;
            offset.y += child_offset.y;
            parent = element.visual_parent();
        }
        let width = self.arranged_width().unwrap_or(20.0);
        let height = self.arranged_height().unwrap_or(32.0);
        point.x >= offset.x
            && point.y >= offset.y
            && point.x < offset.x + width
            && point.y < offset.y + height
    }

    fn weak_self(&self) -> std::rc::Weak<Self> {
        weak_self_from_visual_owner(self)
    }
}

#[cfg(test)]
mod palette_tests {
    use super::*;
    use crate::core::base::Size;
    use crate::core::theme::set_platform_appearance_provider;
    use crate::core::ui::layout_root;
    use std::cell::Cell;

    /// Issue #347 review: the pin glyph (Docking document tabs) follows the platform appearance on
    /// an explicit refresh exactly like the close glyph, through the same `refresh_palette` path.
    #[test]
    fn pin_glyph_follows_a_platform_appearance_change_on_refresh() {
        let dark = Rc::new(Cell::new(false));
        let provider_dark = Rc::clone(&dark);
        set_platform_appearance_provider(Some(Rc::new(move || Some(provider_dark.get()))));
        let button = CustomTabCloseButton::new();
        button.set_glyph_kind(ChromeIcon::Pin);
        button.set_connected_chrome(true);
        button.set_glyph_visible(true);
        let root: Rc<dyn UIElementExt> = button.clone();
        layout_root(
            &root,
            Size {
                width: 24.0,
                height: 24.0,
            },
        );
        button.refresh_palette();
        let light = button.painted_glyph_brush_for_test();
        assert!(light.is_some(), "the pin glyph is painted");

        dark.set(true);
        button.refresh_palette();
        let after = button.painted_glyph_brush_for_test();
        assert_ne!(after, light, "the pin glyph follows the appearance");
        set_platform_appearance_provider(None);
    }
}
