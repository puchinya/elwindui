use super::core::ui::UIElementExt;
use std::rc::{Rc, Weak};

/// Accent for self-drawn active chrome: the Theme's `Primary` when it resolves to a value,
/// otherwise the platform accent, so the chrome stays visible under a platform-default Primary.
pub(crate) fn accent_style() -> super::core::theme::BrushStyle {
    use super::core::{
        environment::application_environment,
        graphics::Color,
        theme::{BrushStyle, ResolvedValue, platform_accent_color},
    };
    match BrushStyle::Primary.resolve(&application_environment()) {
        ResolvedValue::Value(_) => BrushStyle::Primary,
        ResolvedValue::PlatformDefault => BrushStyle::Value(
            platform_accent_color()
                .unwrap_or(Color::rgb(0, 120, 215))
                .into(),
        ),
    }
}

/// Tab chrome palette: dark or light. A concrete application foreground (an authored theme)
/// decides by its brightness. A platform-default foreground is drawn in the platform's dynamic
/// text color, so the platform appearance decides (Issue #347); without an appearance provider
/// the text backend's default foreground is the last resort.
pub(crate) fn native_tab_dark(foreground_style: super::core::theme::BrushStyle) -> bool {
    use super::core::{environment::application_environment, theme::ResolvedValue};
    match foreground_style.resolve(&application_environment()) {
        ResolvedValue::Value(value) => light_brush(&value),
        ResolvedValue::PlatformDefault => {
            palette_dark_for_platform_default(super::core::theme::platform_prefers_dark())
        }
    }
}

/// The same decision for the application foreground, shared with the Docking runtime chrome.
#[doc(hidden)]
pub fn chrome_palette_is_dark() -> bool {
    native_tab_dark(super::core::theme::BrushStyle::Foreground)
}

/// `native_tab_dark` for a platform-default foreground, given the platform appearance query.
pub(crate) fn palette_dark_for_platform_default(prefers_dark: Option<bool>) -> bool {
    prefers_dark.unwrap_or_else(|| {
        light_brush(
            &super::core::graphics::text_backend()
                .default_text_style()
                .foreground,
        )
    })
}

fn light_brush(brush: &super::core::graphics::Brush) -> bool {
    matches!(brush, super::core::graphics::Brush::Solid(color) if u16::from(color.r) + u16::from(color.g) + u16::from(color.b) > 384)
}

/// The concrete glyph color for tab chrome icons (close, add, pin): the application foreground
/// when it is concrete, otherwise the palette's text color, so a glyph never falls back to a
/// fixed color that the platform's dynamic text would not use (Issue #347).
pub(crate) fn chrome_glyph_brush(dark: bool) -> super::core::graphics::Brush {
    use super::core::{
        environment::application_environment,
        graphics::Color,
        theme::{BrushStyle, ResolvedValue},
    };
    match BrushStyle::Foreground.resolve(&application_environment()) {
        ResolvedValue::Value(brush) => brush,
        ResolvedValue::PlatformDefault => if dark {
            Color::rgba(255, 255, 255, 230)
        } else {
            Color::rgba(0, 0, 0, 228)
        }
        .into(),
    }
}

pub(crate) fn native_tab_background(selected: bool, dark: bool) -> super::core::theme::BrushStyle {
    use super::core::{graphics::Color, theme::BrushStyle};
    let color = if selected {
        if dark {
            Color::rgb(40, 40, 40)
        } else {
            Color::rgb(249, 249, 249)
        }
    } else if dark {
        Color::rgba(255, 255, 255, 15)
    } else {
        Color::rgba(0, 0, 0, 10)
    };
    BrushStyle::Value(color.into())
}

pub(crate) fn native_tab_action(
    pressed: bool,
    hovered: bool,
    dark: bool,
) -> super::core::theme::BrushStyle {
    use super::core::{graphics::Color, theme::BrushStyle};
    let color = if !pressed && !hovered {
        Color::TRANSPARENT
    } else if dark {
        Color::rgba(255, 255, 255, if pressed { 10 } else { 15 })
    } else {
        Color::rgba(0, 0, 0, if pressed { 6 } else { 9 })
    };
    BrushStyle::Value(color.into())
}

pub(crate) fn native_tab_stroke(dark: bool) -> super::core::theme::BrushStyle {
    super::core::theme::BrushStyle::Value(
        super::core::graphics::Color::rgba(0, 0, 0, if dark { 25 } else { 15 }).into(),
    )
}

pub(crate) fn selected_tab_stroke(
    selected: bool,
    connected: bool,
    active: bool,
    dark: bool,
) -> super::core::theme::BrushStyle {
    use super::core::{graphics::Color, theme::BrushStyle};
    if !selected {
        BrushStyle::Value(Color::TRANSPARENT.into())
    } else if !connected {
        native_tab_stroke(dark)
    } else if active {
        accent_style()
    } else {
        BrushStyle::Separator
    }
}

/// The outline's side line, measured from the header's edge to the line's centre.
const SIDE: f32 = 4.5;

/// Whether a selected header `width` wide has room for its outline's two sides.
pub(crate) fn selected_tab_has_contour(width: f32) -> bool {
    width.is_finite() && width >= SIDE * 2.0
}

/// The selected header's contour across `width` of the strip: foot, side, rounded top and back
/// down, mirrored for a bottom strip. The line's feet end in the middle of the baseline rule's
/// pixel row. The fill reaches the strip's edge, meeting the content, and stays under the line
/// along the feet.
pub(crate) fn selected_tab_contour(
    width: f32,
    bottom: bool,
    connected: bool,
    filled: bool,
) -> Option<super::core::graphics::Path> {
    use super::core::{base::Point, graphics::PathBuilder};
    let height = super::custom_tab_strip_presenter::TAB_STRIP_HEIGHT;
    if !selected_tab_has_contour(width) {
        return None;
    }
    // A header squeezed below two full corners keeps its outline with smaller ones.
    let corner = f32::min(if connected { 4.0 } else { 8.0 }, width * 0.5 - SIDE + 0.5);
    let shoulder = SIDE + corner - 0.5;
    let foot = if filled { height } else { height - 0.5 };
    let map = |x: f32, y: f32| Point {
        x,
        y: if bottom { height - y } else { y },
    };
    let mut path = PathBuilder::new();
    path.move_to(map(0.0, foot))
        .cubic_to(
            map(2.7, foot),
            map(SIDE, height - 2.3),
            map(SIDE, height - SIDE),
        )
        .line_to(map(SIDE, corner))
        .cubic_to(
            map(SIDE, corner * 0.45),
            map(SIDE + corner * 0.45, 0.5),
            map(shoulder, 0.5),
        )
        .line_to(map(width - shoulder, 0.5))
        .cubic_to(
            map(width - SIDE - corner * 0.45, 0.5),
            map(width - SIDE, corner * 0.45),
            map(width - SIDE, corner),
        )
        .line_to(map(width - SIDE, height - SIDE))
        .cubic_to(
            map(width - SIDE, height - 2.3),
            map(width - 2.7, foot),
            map(width, foot),
        );
    if filled {
        path.close();
    }
    path.build().ok()
}

/// Whether chrome painted against `style` follows the effective platform appearance: the style
/// resolves (through any semantic aliases) to the platform default, not a concrete brush. A
/// concrete style ignores appearance-only notifications entirely (Issue #370).
pub(crate) fn follows_platform_appearance(style: super::core::theme::BrushStyle) -> bool {
    matches!(
        style.resolve(&super::core::environment::application_environment()),
        super::core::theme::ResolvedValue::PlatformDefault
    )
}

/// Runs the appearance-only `refresh` on a mounted self-drawn control after each change of the
/// effective platform appearance (the OS app mode or a forced `appearance`), so chrome left at the
/// platform-default foreground re-selects its palette at runtime (Issue #370). This is separate
/// from the explicit Theme refresh. Call from `on_mount`; the subscription is released when the
/// control unmounts and taken again on the next mount.
pub(crate) fn follow_platform_appearance<T: UIElementExt + 'static>(element: &T, refresh: fn(&T)) {
    let weak = weak_self_from_visual_owner(element);
    let subscription = std::cell::RefCell::new(Some(
        super::core::theme::observe_platform_appearance(move || {
            if let Some(element) = weak.upgrade() {
                refresh(&element);
            }
        }),
    ));
    element.add_unmount_hook(Box::new(move || {
        subscription.borrow_mut().take();
    }));
}

/// Recovers the concrete self handle from the Visual collection's owner weak reference.
///
/// Generated component storage is intentionally private to the #[component] expansion. The
/// collection owner is the same most-derived Rc used to initialize that storage, so this keeps
/// callback wiring weak without depending on generated implementation fields that are not part
/// of the rust-analyzer shadow surface.
pub(crate) fn weak_self_from_visual_owner<T: UIElementExt + 'static>(value: &T) -> Weak<T> {
    let owner: Option<Rc<dyn UIElementExt>> = value.as_ui_element().visual_collection.owner_rc();
    let Some(owner) = owner else {
        return Weak::<T>::new();
    };
    assert!(
        owner.as_any().is::<T>(),
        "component Visual collection owner has an unexpected concrete type"
    );
    let raw = Rc::into_raw(owner) as *const () as *const T;
    // SAFETY: the owner was checked against the exact T type above. Reconstructing this
    // temporary Rc<T> preserves the original strong count; it is dropped normally after the
    // weak callback handle is derived.
    let owner = unsafe { Rc::from_raw(raw) };
    let weak = Rc::downgrade(&owner);
    drop(owner);
    weak
}

#[cfg(test)]
mod tests {
    use super::super::CustomTabView;
    use super::super::core::ui::Control;
    use super::*;

    #[test]
    fn selected_tab_contour_is_one_symmetric_figure_that_meets_the_content() {
        use super::super::core::graphics::PathCommand;
        for connected in [false, true] {
            for bottom in [false, true] {
                let fill = selected_tab_contour(120.0, bottom, connected, true).unwrap();
                let line = selected_tab_contour(120.0, bottom, connected, false).unwrap();
                for path in [&fill, &line] {
                    let figures = path
                        .commands()
                        .iter()
                        .filter(|command| matches!(command, PathCommand::MoveTo(_)));
                    assert_eq!(figures.count(), 1, "pieces would show a seam between them");
                    assert_eq!((path.bounds().x, path.bounds().width), (0.0, 120.0));
                }
                // The fill reaches the content's edge; the line ends on the baseline's centre.
                let (fill, line) = (fill.bounds(), line.bounds());
                if bottom {
                    assert_eq!((fill.y, line.y), (0.0, 0.5));
                } else {
                    assert_eq!((fill.y + fill.height, line.y + line.height), (32.0, 31.5));
                }
            }
        }
        assert!(selected_tab_contour(8.0, false, false, true).is_none());
        // Many connected tabs in a narrow group: smaller corners, still one outline.
        let narrow = selected_tab_contour(11.0, false, true, false).unwrap();
        assert_eq!((narrow.bounds().x, narrow.bounds().width), (0.0, 11.0));
    }

    #[test]
    fn native_palette_tracks_light_and_dark_foregrounds_and_action_states() {
        use super::super::core::{graphics::Color, theme::BrushStyle};
        assert!(!native_tab_dark(BrushStyle::Value(Color::BLACK.into())));
        assert!(native_tab_dark(BrushStyle::Value(Color::WHITE.into())));
        assert_eq!(
            native_tab_background(true, false),
            BrushStyle::Value(Color::rgb(249, 249, 249).into())
        );
        assert_eq!(
            native_tab_background(true, true),
            BrushStyle::Value(Color::rgb(40, 40, 40).into())
        );
        assert_eq!(
            native_tab_action(false, false, true),
            BrushStyle::Value(Color::TRANSPARENT.into())
        );
        assert_ne!(
            native_tab_action(true, true, true),
            native_tab_action(false, true, true)
        );
    }

    #[test]
    fn weak_self_helper_does_not_leak_owner_strong_reference() {
        let owner = Control::new();
        let original = Rc::downgrade(&owner);
        let strong_before = Rc::strong_count(&owner);

        let returned = weak_self_from_visual_owner(owner.as_ref());

        assert!(returned.upgrade().is_some());
        assert_eq!(Rc::strong_count(&owner), strong_before);

        drop(returned.upgrade());
        drop(owner);

        assert!(original.upgrade().is_none());
        assert!(returned.upgrade().is_none());
    }

    #[test]
    fn weak_self_helper_does_not_leak_component_owner_strong_reference() {
        let owner = CustomTabView::new_view();
        let original = Rc::downgrade(&owner);
        let strong_before = Rc::strong_count(&owner);
        let returned = weak_self_from_visual_owner(owner.as_ref());

        assert_eq!(Rc::strong_count(&owner), strong_before);
        drop(owner);

        assert!(original.upgrade().is_none());
        assert!(returned.upgrade().is_none());
    }
}

#[cfg(test)]
mod palette_tests {
    use super::*;
    use crate::core::graphics::{Brush, Color};
    use crate::core::theme::{BrushStyle, set_platform_appearance_provider};
    use std::rc::Rc;

    fn with_appearance<R>(prefers_dark: Option<bool>, f: impl FnOnce() -> R) -> R {
        set_platform_appearance_provider(Some(Rc::new(move || prefers_dark)));
        let result = f();
        set_platform_appearance_provider(None);
        result
    }

    /// Issue #347: a platform-default foreground follows the platform appearance, not the text
    /// backend's fixed default color.
    #[test]
    fn platform_default_foreground_follows_the_platform_appearance() {
        assert!(palette_dark_for_platform_default(Some(true)));
        assert!(!palette_dark_for_platform_default(Some(false)));
        assert!(with_appearance(Some(true), || native_tab_dark(
            BrushStyle::PlatformDefault
        )));
        assert!(!with_appearance(Some(false), || native_tab_dark(
            BrushStyle::PlatformDefault
        )));
    }

    /// Without an appearance provider the previous text-backend estimate still applies.
    #[test]
    fn missing_appearance_provider_falls_back_to_the_text_backend() {
        let fallback = light_brush(
            &crate::core::graphics::text_backend()
                .default_text_style()
                .foreground,
        );
        assert_eq!(palette_dark_for_platform_default(None), fallback);
        assert_eq!(
            with_appearance(None, || native_tab_dark(BrushStyle::PlatformDefault)),
            fallback
        );
    }

    /// An authored (concrete) foreground keeps deciding by its own brightness, whatever the
    /// platform appearance says.
    #[test]
    fn concrete_foreground_decides_regardless_of_the_platform() {
        let white = BrushStyle::Value(Brush::Solid(Color::rgb(250, 250, 250)));
        let black = BrushStyle::Value(Brush::Solid(Color::rgb(10, 10, 10)));
        assert!(with_appearance(Some(false), || native_tab_dark(
            white.clone()
        )));
        assert!(!with_appearance(Some(true), || native_tab_dark(
            black.clone()
        )));
    }

    /// Glyphs left at the platform foreground take the palette's text color.
    #[test]
    fn chrome_glyphs_follow_the_palette() {
        let light_on_dark = chrome_glyph_brush(true);
        let dark_on_light = chrome_glyph_brush(false);
        assert!(light_brush(&light_on_dark));
        assert!(!light_brush(&dark_on_light));
    }
}
