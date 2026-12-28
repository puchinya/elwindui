//! Shared WinUI 3 surface backdrop helpers for [`super::InnerWindow`],
//! [`super::tray_popup::InnerTrayPopupSurface`], and [`super::popup::InnerPopupSurface`]
//! (Issue #405).
//!
//! `XamlWindow`-backed hosts (`InnerWindow`, `InnerTrayPopupSurface`) apply `Window.SystemBackdrop`
//! using `MicaBackdrop` or `DesktopAcrylicBackdrop` with safe fallbacks when an OS/WinRT call fails
//! (for example on Windows 10 where Mica is unavailable). XAML `Popup`-backed `InnerPopupSurface`
//! has no `Window.SystemBackdrop` property and instead maps each [`SurfaceBackdrop`] onto its
//! `TreeHost` root `Canvas` background using appearance-adaptive brushes.

use crate::bindings::Microsoft::UI::Xaml::Media::{
    DesktopAcrylicBackdrop, MicaBackdrop, SystemBackdrop,
};
use crate::bindings::Microsoft::UI::Xaml::Window as XamlWindow;
use crate::host::TreeHost;
use elwindui_core::ui::SurfaceBackdrop;
use windows::core::Interface;

/// Which WinUI 3 surface kind owns the backdrop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WinUI3SurfaceKind {
    Window,
    TrayPopup,
    XamlPopup,
}

/// Concrete WinUI 3 realization strategy selected for a `(SurfaceBackdrop, WinUI3SurfaceKind)` pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WinUI3BackdropPlan {
    /// Prefer `MicaBackdrop`, falling back to `DesktopAcrylicBackdrop`, then `Solid`.
    MicaThenAcrylic,
    /// Prefer `DesktopAcrylicBackdrop`, falling back to `MicaBackdrop`, then `Solid`.
    AcrylicThenMica,
    /// Appearance-adaptive translucent `Canvas` brush for XAML `Popup` surfaces.
    PopupTranslucent,
    /// Opaque solid system surface background (`SetSystemBackdrop(None)`).
    Solid,
    /// Blur-free alpha-0 `Canvas` background (`SetSystemBackdrop(None)`).
    Transparent,
}

/// Pure decision function mapping a public [`SurfaceBackdrop`] and surface kind to the concrete
/// WinUI 3 realization plan.
pub(crate) fn resolve_winui3_backdrop_plan(
    requested: SurfaceBackdrop,
    kind: WinUI3SurfaceKind,
) -> WinUI3BackdropPlan {
    match (kind, requested) {
        (WinUI3SurfaceKind::Window, SurfaceBackdrop::System) => WinUI3BackdropPlan::MicaThenAcrylic,
        (WinUI3SurfaceKind::Window, SurfaceBackdrop::Glass | SurfaceBackdrop::Translucent) => {
            WinUI3BackdropPlan::AcrylicThenMica
        }
        (
            WinUI3SurfaceKind::TrayPopup,
            SurfaceBackdrop::System | SurfaceBackdrop::Glass | SurfaceBackdrop::Translucent,
        ) => WinUI3BackdropPlan::AcrylicThenMica,
        (
            WinUI3SurfaceKind::XamlPopup,
            SurfaceBackdrop::System | SurfaceBackdrop::Glass | SurfaceBackdrop::Translucent,
        ) => WinUI3BackdropPlan::PopupTranslucent,
        (_, SurfaceBackdrop::Solid) => WinUI3BackdropPlan::Solid,
        (_, SurfaceBackdrop::Transparent) => WinUI3BackdropPlan::Transparent,
    }
}

fn try_set_mica(xaml: &XamlWindow) -> bool {
    MicaBackdrop::new()
        .and_then(|backdrop| backdrop.cast::<SystemBackdrop>())
        .and_then(|backdrop| xaml.SetSystemBackdrop(&backdrop))
        .is_ok()
}

fn try_set_desktop_acrylic(xaml: &XamlWindow) -> bool {
    DesktopAcrylicBackdrop::new()
        .and_then(|backdrop| backdrop.cast::<SystemBackdrop>())
        .and_then(|backdrop| xaml.SetSystemBackdrop(&backdrop))
        .is_ok()
}

/// Applies `requested` to a `XamlWindow`-backed surface (`InnerWindow` or `InnerTrayPopupSurface`).
pub(crate) fn apply_xaml_window_backdrop(
    xaml: &XamlWindow,
    content_host: &TreeHost,
    requested: SurfaceBackdrop,
    kind: WinUI3SurfaceKind,
) {
    match resolve_winui3_backdrop_plan(requested, kind) {
        WinUI3BackdropPlan::MicaThenAcrylic => {
            if try_set_mica(xaml) || try_set_desktop_acrylic(xaml) {
                content_host.set_transparent_background(true);
            } else {
                let _ = xaml.SetSystemBackdrop(None::<&SystemBackdrop>);
                content_host.set_transparent_background(false);
            }
        }
        WinUI3BackdropPlan::AcrylicThenMica => {
            if try_set_desktop_acrylic(xaml) || try_set_mica(xaml) {
                content_host.set_transparent_background(true);
            } else {
                let _ = xaml.SetSystemBackdrop(None::<&SystemBackdrop>);
                content_host.set_transparent_background(false);
            }
        }
        WinUI3BackdropPlan::PopupTranslucent => {
            let _ = xaml.SetSystemBackdrop(None::<&SystemBackdrop>);
            apply_xaml_popup_backdrop(content_host, requested);
        }
        WinUI3BackdropPlan::Solid => {
            let _ = xaml.SetSystemBackdrop(None::<&SystemBackdrop>);
            content_host.set_transparent_background(false);
        }
        WinUI3BackdropPlan::Transparent => {
            let _ = xaml.SetSystemBackdrop(None::<&SystemBackdrop>);
            content_host.set_transparent_background(true);
        }
    }
}

/// Returns whether a XAML `Popup` backdrop depends on the effective Light/Dark appearance and
/// should re-apply its brush when `observe_platform_appearance` fires (`Transparent` is never
/// modified on appearance changes).
pub(crate) fn should_reapply_xaml_popup_on_appearance_change(requested: SurfaceBackdrop) -> bool {
    !matches!(
        resolve_winui3_backdrop_plan(requested, WinUI3SurfaceKind::XamlPopup),
        WinUI3BackdropPlan::Transparent
    )
}

/// Computes the concrete `(a, r, g, b)` brush color for a XAML `Popup` surface under
/// `prefers_dark`, or `None` for `SurfaceBackdrop::Transparent` (alpha-0 transparent background).
pub(crate) fn xaml_popup_brush_argb(
    requested: SurfaceBackdrop,
    prefers_dark: bool,
) -> Option<(u8, u8, u8, u8)> {
    match resolve_winui3_backdrop_plan(requested, WinUI3SurfaceKind::XamlPopup) {
        WinUI3BackdropPlan::PopupTranslucent
        | WinUI3BackdropPlan::MicaThenAcrylic
        | WinUI3BackdropPlan::AcrylicThenMica => {
            if prefers_dark {
                Some((216, 36, 36, 40))
            } else {
                Some((224, 248, 248, 252))
            }
        }
        WinUI3BackdropPlan::Solid => {
            if prefers_dark {
                Some((255, 40, 40, 44))
            } else {
                Some((255, 249, 249, 251))
            }
        }
        WinUI3BackdropPlan::Transparent => None,
    }
}

/// Applies `requested` to a XAML `Popup`-backed surface (`InnerPopupSurface`).
pub(crate) fn apply_xaml_popup_backdrop(content_host: &TreeHost, requested: SurfaceBackdrop) {
    let prefers_dark = elwindui_core::theme::platform_prefers_dark().unwrap_or(false);
    match xaml_popup_brush_argb(requested, prefers_dark) {
        Some((a, r, g, b)) => content_host.set_solid_color_background(a, r, g, b),
        None => content_host.set_transparent_background(true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn winui3_backdrop_plan_matches_surface_kind_and_variants() {
        assert_eq!(
            resolve_winui3_backdrop_plan(SurfaceBackdrop::System, WinUI3SurfaceKind::Window),
            WinUI3BackdropPlan::MicaThenAcrylic
        );
        assert_eq!(
            resolve_winui3_backdrop_plan(SurfaceBackdrop::Glass, WinUI3SurfaceKind::Window),
            WinUI3BackdropPlan::AcrylicThenMica
        );
        assert_eq!(
            resolve_winui3_backdrop_plan(SurfaceBackdrop::Translucent, WinUI3SurfaceKind::Window),
            WinUI3BackdropPlan::AcrylicThenMica
        );
        assert_eq!(
            resolve_winui3_backdrop_plan(SurfaceBackdrop::Solid, WinUI3SurfaceKind::Window),
            WinUI3BackdropPlan::Solid
        );
        assert_eq!(
            resolve_winui3_backdrop_plan(SurfaceBackdrop::Transparent, WinUI3SurfaceKind::Window),
            WinUI3BackdropPlan::Transparent
        );

        assert_eq!(
            resolve_winui3_backdrop_plan(SurfaceBackdrop::System, WinUI3SurfaceKind::TrayPopup),
            WinUI3BackdropPlan::AcrylicThenMica
        );
        assert_eq!(
            resolve_winui3_backdrop_plan(SurfaceBackdrop::Solid, WinUI3SurfaceKind::TrayPopup),
            WinUI3BackdropPlan::Solid
        );
        assert_eq!(
            resolve_winui3_backdrop_plan(
                SurfaceBackdrop::Transparent,
                WinUI3SurfaceKind::TrayPopup
            ),
            WinUI3BackdropPlan::Transparent
        );

        assert_eq!(
            resolve_winui3_backdrop_plan(SurfaceBackdrop::System, WinUI3SurfaceKind::XamlPopup),
            WinUI3BackdropPlan::PopupTranslucent
        );
        assert_eq!(
            resolve_winui3_backdrop_plan(SurfaceBackdrop::Glass, WinUI3SurfaceKind::XamlPopup),
            WinUI3BackdropPlan::PopupTranslucent
        );
        assert_eq!(
            resolve_winui3_backdrop_plan(
                SurfaceBackdrop::Translucent,
                WinUI3SurfaceKind::XamlPopup
            ),
            WinUI3BackdropPlan::PopupTranslucent
        );
        assert_eq!(
            resolve_winui3_backdrop_plan(SurfaceBackdrop::Solid, WinUI3SurfaceKind::XamlPopup),
            WinUI3BackdropPlan::Solid
        );
        assert_eq!(
            resolve_winui3_backdrop_plan(
                SurfaceBackdrop::Transparent,
                WinUI3SurfaceKind::XamlPopup
            ),
            WinUI3BackdropPlan::Transparent
        );
    }

    #[test]
    fn xaml_popup_appearance_refresh_updates_solid_and_translucent_and_skips_transparent() {
        for mode in [
            SurfaceBackdrop::System,
            SurfaceBackdrop::Glass,
            SurfaceBackdrop::Translucent,
        ] {
            assert!(should_reapply_xaml_popup_on_appearance_change(mode));
            let light = xaml_popup_brush_argb(mode, false).expect("light translucent brush");
            let dark = xaml_popup_brush_argb(mode, true).expect("dark translucent brush");
            assert_ne!(light, dark);
            assert!(light.0 < 255 && dark.0 < 255);
        }
        assert!(should_reapply_xaml_popup_on_appearance_change(
            SurfaceBackdrop::Solid
        ));
        let light_solid =
            xaml_popup_brush_argb(SurfaceBackdrop::Solid, false).expect("light solid brush");
        let dark_solid =
            xaml_popup_brush_argb(SurfaceBackdrop::Solid, true).expect("dark solid brush");
        assert_ne!(light_solid, dark_solid);
        assert_eq!((light_solid.0, dark_solid.0), (255, 255));

        assert!(!should_reapply_xaml_popup_on_appearance_change(
            SurfaceBackdrop::Transparent
        ));
        assert_eq!(
            xaml_popup_brush_argb(SurfaceBackdrop::Transparent, false),
            None
        );
        assert_eq!(
            xaml_popup_brush_argb(SurfaceBackdrop::Transparent, true),
            None
        );
    }
}
