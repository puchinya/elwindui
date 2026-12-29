//! `CALayer` backing-store resolution: keeping every manually created layer in this backend's
//! render trees at the host window's real `backingScaleFactor` instead of `CALayer::new()`'s
//! default `1.0`.
//!
//! `CALayer::new()` always starts at `contentsScale == 1.0`, and Core Animation does **not**
//! inherit `contentsScale` from a superlayer — only the backing layer AppKit itself creates for a
//! layer-backed `NSView` (`view.layer()` after `setWantsLayer(true)`) is kept in sync with the
//! window's `backingScaleFactor`. Every layer this backend builds by hand (`CATextLayer` glyphs,
//! `CAShapeLayer` fills/strokes, `CAGradientLayer`s, clip/mask layers, image containers, SVG scene
//! layers) is therefore rasterized at 1 pixel per point by default and then upscaled by the
//! compositor on a Retina display — the root cause of blurry `TextBlock` text and soft vector
//! edges alike.
//!
//! The fix is to stamp the correct scale down the tree at the moment a layer is attached to its
//! parent (`add_sublayer_scaled`/`set_mask_scaled`), rather than at each of the ~25 individual
//! creation sites: every attachment site already has the parent (and therefore its resolved
//! scale) in hand, and several helpers build a multi-layer subtree before it has a parent at all
//! (e.g. `build_image_container_layer`, `place_offscreen_image`), so a creation-time stamp would
//! miss those inner layers. See `host::TreeHost::backing_scale_factor` for where the
//! authoritative scale value comes from.

use objc2::rc::Retained;
use objc2_core_foundation::CGFloat;
use objc2_foundation::NSString;
use objc2_quartz_core::{CALayer, CATransaction};

thread_local! {
    static PAINT_LAYER_NAME: Retained<NSString> = NSString::from_str("elwindui-paint");
}

/// The `NSString` every hand-built layer in this backend names itself with, memoized per thread
/// instead of allocated fresh (`NSString::from_str`) at each of its ~15 creation sites, all of
/// which pass the same literal.
pub(crate) fn paint_layer_name() -> Retained<NSString> {
    PAINT_LAYER_NAME.with(|name| name.clone())
}

/// Suppresses Core Animation's implicit (default ~0.25s) property animations for the duration of
/// one render synchronization pass. Every `setFrame`/`addSublayer`/`setPath`/`setString`/etc. this
/// backend issues outside this guard runs inside AppKit's own ambient transaction and therefore
/// animates implicitly — harmless for a genuinely new value, but a visible "smear" on every
/// no-op-content, layout-only relayout (a window resize, a theme repaint) where nothing the user
/// asked to animate actually changed. Always `Drop`-based, never a bare `begin()`/`commit()` pair,
/// because the caller (`TreeHost::relayout_inner`) has several early `return`s.
pub(crate) struct ImplicitAnimationGuard;

impl ImplicitAnimationGuard {
    pub(crate) fn begin() -> Self {
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        Self
    }
}

impl Drop for ImplicitAnimationGuard {
    fn drop(&mut self) {
        CATransaction::commit();
    }
}

/// Sets `layer`'s `contentsScale` to `scale`, and recursively does the same for its mask and
/// every sublayer (and their own masks and sublayers, transitively).
///
/// Masks are visited explicitly because `CALayer.mask` is not part of `sublayers` — a
/// `CAShapeLayer` mask left at `1.0` produces visibly stair-stepped clip edges even when the
/// layer it masks is correctly at `2.0`.
pub(crate) fn set_contents_scale_recursive(layer: &CALayer, scale: CGFloat) {
    layer.setContentsScale(scale);
    if let Some(mask) = layer.mask() {
        set_contents_scale_recursive(&mask, scale);
    }
    if let Some(sublayers) = unsafe { layer.sublayers() } {
        for sublayer in sublayers.iter() {
            set_contents_scale_recursive(&sublayer, scale);
        }
    }
}

/// `parent.addSublayer(child)` plus `set_contents_scale_recursive(child, parent.contentsScale())`.
///
/// This is the single choke point every layer attachment in this backend should go through
/// instead of a raw `addSublayer` call. The stamp is recursive rather than a single
/// `setContentsScale` on `child` alone because `child` may already own a subtree built before it
/// had a parent (e.g. `build_image_container_layer`, `place_offscreen_image`, the vector pattern
/// wrapper in `render::vector::paint`).
///
/// A parent still at the default `1.0` (an offscreen rasterization root, or the golden-test
/// harness, which never attaches to a real window) stamps `1.0` onto `child` — a no-op there by
/// construction, which is what keeps every existing golden byte-identical.
pub(crate) fn add_sublayer_scaled(parent: &CALayer, child: &CALayer) {
    super::stats::bump(|s| s.add_sublayer_calls += 1);
    parent.addSublayer(child);
    set_contents_scale_recursive(child, parent.contentsScale());
}

/// `layer.setMask(Some(mask))` plus the same recursive stamp — the mask counterpart of
/// `add_sublayer_scaled`, needed because `CALayer.mask` is not reachable through `sublayers`.
pub(crate) fn set_mask_scaled(layer: &CALayer, mask: &CALayer) {
    unsafe { layer.setMask(Some(mask)) };
    set_contents_scale_recursive(mask, layer.contentsScale());
}

/// Every Core Animation property setter is a mutation Core Animation itself has to track (and,
/// absent `ImplicitAnimationGuard`, animate) even when the new value is byte-identical to the old
/// one — these four helpers skip the underlying setter whenever that's the case. Called every
/// pass on every group's persistent container (`host::replay::replay_group`), so a static UI's
/// steady-state relayout should hit the skip branch every time and touch nothing.
pub(crate) fn set_contents_scale_if_changed(layer: &CALayer, scale: CGFloat) {
    if layer.contentsScale() != scale {
        crate::render::stats::bump(|s| s.setter_calls += 1);
        layer.setContentsScale(scale);
    } else {
        crate::render::stats::bump(|s| s.setter_calls_skipped += 1);
    }
}

/// See `set_contents_scale_if_changed`'s own doc comment. Used for a group container's own
/// `bounds` (always `(0, 0, root_layer.bounds().size)` — see `replay_group`'s own doc comment on
/// why a group container carries its absolute origin via `position` rather than `frame`), which
/// only actually changes on a window resize.
pub(crate) fn set_bounds_if_changed(layer: &CALayer, bounds: objc2_core_foundation::CGRect) {
    if layer.bounds() != bounds {
        crate::render::stats::bump(|s| s.setter_calls += 1);
        layer.setBounds(bounds);
    } else {
        crate::render::stats::bump(|s| s.setter_calls_skipped += 1);
    }
}

/// See `set_contents_scale_if_changed`'s own doc comment. Used for a group container's own
/// `position` (its absolute origin) — the one property among the four here that changes often in
/// practice (any layout change moves it), which is exactly the case Step 6 of the AppKit render
/// optimization work introduced this for: a `setPosition` alone, with no `CGPath` rebuild, is now
/// enough to reflect a scrolled/moved group.
pub(crate) fn set_position_if_changed(layer: &CALayer, position: objc2_core_foundation::CGPoint) {
    if layer.position() != position {
        crate::render::stats::bump(|s| s.setter_calls += 1);
        layer.setPosition(position);
    } else {
        crate::render::stats::bump(|s| s.setter_calls_skipped += 1);
    }
}

/// See `set_contents_scale_if_changed`'s own doc comment. Used for a group container's own
/// `hidden` state (`ClipRelation::Outside` — see that enum's own doc comment).
pub(crate) fn set_hidden_if_changed(layer: &CALayer, hidden: bool) {
    if layer.isHidden() != hidden {
        crate::render::stats::bump(|s| s.setter_calls += 1);
        layer.setHidden(hidden);
    } else {
        crate::render::stats::bump(|s| s.setter_calls_skipped += 1);
    }
}

/// Cuts a group container's content at `clip` (in the container's own coordinates), or stops
/// cutting it. Only a group across its clip's edge has a mask.
pub(crate) fn set_clip_mask_if_changed(layer: &CALayer, clip: Option<elwindui_core::base::Rect>) {
    let current = layer.mask();
    let Some(clip) = clip else {
        if current.is_some() {
            crate::render::stats::bump(|s| s.setter_calls += 1);
            unsafe { layer.setMask(None) };
        }
        return;
    };
    let frame = objc2_core_foundation::CGRect::new(
        objc2_core_foundation::CGPoint::new(clip.x as f64, clip.y as f64),
        objc2_core_foundation::CGSize::new(clip.width as f64, clip.height as f64),
    );
    match current {
        Some(mask) if mask.frame() == frame => {
            crate::render::stats::bump(|s| s.setter_calls_skipped += 1);
        }
        Some(mask) => {
            crate::render::stats::bump(|s| s.setter_calls += 1);
            mask.setFrame(frame);
        }
        None => {
            crate::render::stats::bump(|s| s.layers_created += 1);
            let mask = CALayer::new();
            mask.setName(Some(&paint_layer_name()));
            mask.setBackgroundColor(Some(&super::color_to_cgcolor(
                elwindui_core::graphics::Color::rgb(0, 0, 0),
            )));
            mask.setFrame(frame);
            set_mask_scaled(layer, &mask);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_sublayer_scaled_propagates_to_sublayer_mask_and_grandchild() {
        let parent = CALayer::new();
        parent.setContentsScale(2.0);

        let child = CALayer::new();
        let grandchild = CALayer::new();
        child.addSublayer(&grandchild);
        let mask = CALayer::new();
        unsafe { child.setMask(Some(&mask)) };

        add_sublayer_scaled(&parent, &child);

        assert_eq!(child.contentsScale(), 2.0);
        assert_eq!(grandchild.contentsScale(), 2.0);
        assert_eq!(mask.contentsScale(), 2.0);
    }

    #[test]
    fn add_sublayer_scaled_is_a_no_op_at_the_default_scale() {
        // Guards golden-test invariance: offscreen rasterization roots and the golden-test
        // harness never attach to a real window, so they stay at the default 1.0, and this must
        // not silently change that.
        let parent = CALayer::new();
        let child = CALayer::new();

        add_sublayer_scaled(&parent, &child);

        assert_eq!(parent.contentsScale(), 1.0);
        assert_eq!(child.contentsScale(), 1.0);
    }

    #[test]
    fn set_mask_scaled_propagates_to_the_masks_own_sublayers() {
        let layer = CALayer::new();
        layer.setContentsScale(3.0);

        let mask = CALayer::new();
        let mask_child = CALayer::new();
        mask.addSublayer(&mask_child);

        set_mask_scaled(&layer, &mask);

        assert_eq!(mask.contentsScale(), 3.0);
        assert_eq!(mask_child.contentsScale(), 3.0);
    }
}
