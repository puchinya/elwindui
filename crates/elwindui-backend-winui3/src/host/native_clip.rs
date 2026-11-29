//! `clip_to_bounds` for the XAML children a render pass projects (`Text` / `NativeControl`).
//!
//! Composition nodes are clipped exactly through the island clip stack. A projected XAML child
//! cannot join a Composition island, so it is clipped by the axis-aligned intersection of every
//! clip active around it (a rounded or path clip contributes its bounding box): fully inside means
//! no clip, partly inside means a rectangular clip on the element's own visual, fully outside means
//! the element is collapsed while staying parented, so a native control keeps its state and focus
//! bookkeeping and the visual-tree structure is still owned by `set_tree`.

use elwindui_core::base::{AffineTransform, Point, Rect};

/// The intersection of the clips active around a command, in world (host) coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum WorldClip {
    /// No clip is active.
    Unclipped,
    /// The active clips intersect in this rect.
    Rect(Rect),
    /// The active clips do not intersect: nothing inside them is visible.
    Empty,
}

impl WorldClip {
    /// The intersection of a stack of world-space clip bounds.
    pub(crate) fn of(stack: &[Rect]) -> Self {
        let mut clips = stack.iter().copied();
        let Some(first) = clips.next() else {
            return Self::Unclipped;
        };
        let mut current = first;
        if current.width <= 0.0 || current.height <= 0.0 {
            return Self::Empty;
        }
        for clip in clips {
            match current.intersect(clip) {
                Some(rect) => current = rect,
                None => return Self::Empty,
            }
        }
        Self::Rect(current)
    }
}

/// How a projected XAML child is clipped, in the element's own local coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum NativeClip {
    /// Entirely visible: the element carries no clip.
    Unclipped,
    /// Partly visible: clip the element's visual to this local rect.
    Partial(Rect),
    /// Entirely clipped away: the element is collapsed.
    Hidden,
}

/// Classifies a projected child placed at `rect` (host coordinates, `Canvas.Left/Top` plus size)
/// whose `RenderTransform` is `transform` about its own top-left corner, against `clip`.
pub(crate) fn classify(clip: WorldClip, rect: Rect, transform: AffineTransform) -> NativeClip {
    let clip = match clip {
        WorldClip::Unclipped => return NativeClip::Unclipped,
        WorldClip::Empty => return NativeClip::Hidden,
        WorldClip::Rect(clip) => clip,
    };
    // world = (rect.x, rect.y) + transform(local), so local = transform⁻¹(world - rect origin).
    let Some(inverse) = transform.invert() else {
        // A singular transform paints nothing.
        return NativeClip::Hidden;
    };
    let local_clip = bounds_of(
        [
            (clip.x, clip.y),
            (clip.x + clip.width, clip.y),
            (clip.x, clip.y + clip.height),
            (clip.x + clip.width, clip.y + clip.height),
        ]
        .map(|(x, y)| {
            inverse.transform_point(Point {
                x: x - rect.x,
                y: y - rect.y,
            })
        }),
    );
    let local = Rect {
        x: 0.0,
        y: 0.0,
        width: rect.width.max(0.0),
        height: rect.height.max(0.0),
    };
    if contains(local_clip, local) {
        return NativeClip::Unclipped;
    }
    match local_clip.intersect(local) {
        Some(visible) => NativeClip::Partial(visible),
        None => NativeClip::Hidden,
    }
}

fn bounds_of(points: [Point; 4]) -> Rect {
    let min_x = points.iter().map(|p| p.x).fold(f32::INFINITY, f32::min);
    let min_y = points.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
    let max_x = points.iter().map(|p| p.x).fold(f32::NEG_INFINITY, f32::max);
    let max_y = points.iter().map(|p| p.y).fold(f32::NEG_INFINITY, f32::max);
    Rect {
        x: min_x,
        y: min_y,
        width: max_x - min_x,
        height: max_y - min_y,
    }
}

/// Whether `outer` contains `inner`, edges included. A zero-size `inner` inside `outer` counts as
/// contained, so an empty element under a non-empty clip is simply unclipped.
fn contains(outer: Rect, inner: Rect) -> bool {
    inner.x >= outer.x
        && inner.y >= outer.y
        && inner.x + inner.width <= outer.x + outer.width
        && inner.y + inner.height <= outer.y + outer.height
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn world_clip_intersects_the_stack() {
        assert_eq!(WorldClip::of(&[]), WorldClip::Unclipped);
        assert_eq!(
            WorldClip::of(&[rect(0.0, 0.0, 100.0, 100.0), rect(50.0, 20.0, 100.0, 30.0)]),
            WorldClip::Rect(rect(50.0, 20.0, 50.0, 30.0))
        );
        assert_eq!(
            WorldClip::of(&[rect(0.0, 0.0, 10.0, 10.0), rect(20.0, 0.0, 10.0, 10.0)]),
            WorldClip::Empty
        );
    }

    #[test]
    fn a_zero_size_clip_is_empty_even_alone_or_outermost() {
        // CustomTabView hides a non-selected page by arranging it to 0x0 with clip_to_bounds.
        assert_eq!(
            WorldClip::of(&[rect(10.0, 10.0, 0.0, 0.0)]),
            WorldClip::Empty
        );
        assert_eq!(
            WorldClip::of(&[rect(10.0, 10.0, 0.0, 0.0), rect(0.0, 0.0, 100.0, 100.0)]),
            WorldClip::Empty
        );
        assert_eq!(
            WorldClip::of(&[rect(0.0, 0.0, 100.0, 100.0), rect(10.0, 10.0, 0.0, 0.0)]),
            WorldClip::Empty
        );
    }

    #[test]
    fn classify_inside_partial_outside_and_empty() {
        let identity = AffineTransform::IDENTITY;
        let clip = WorldClip::Rect(rect(0.0, 0.0, 100.0, 100.0));
        assert_eq!(
            classify(
                WorldClip::Unclipped,
                rect(500.0, 500.0, 10.0, 10.0),
                identity
            ),
            NativeClip::Unclipped
        );
        assert_eq!(
            classify(clip, rect(10.0, 10.0, 20.0, 20.0), identity),
            NativeClip::Unclipped
        );
        assert_eq!(
            classify(clip, rect(0.0, 0.0, 100.0, 100.0), identity),
            NativeClip::Unclipped
        );
        assert_eq!(
            classify(clip, rect(90.0, 40.0, 20.0, 20.0), identity),
            NativeClip::Partial(rect(0.0, 0.0, 10.0, 20.0)),
            "the visible part is in the element's own local coordinates"
        );
        assert_eq!(
            classify(clip, rect(-5.0, -8.0, 20.0, 20.0), identity),
            NativeClip::Partial(rect(5.0, 8.0, 15.0, 12.0))
        );
        assert_eq!(
            classify(clip, rect(100.0, 0.0, 20.0, 20.0), identity),
            NativeClip::Hidden
        );
        assert_eq!(
            classify(WorldClip::Empty, rect(0.0, 0.0, 20.0, 20.0), identity),
            NativeClip::Hidden
        );
    }

    #[test]
    fn classify_maps_the_clip_through_the_render_transform() {
        // A 2x scale about the element's top-left: a 20x20 element covers 40x40 on screen.
        let scale = AffineTransform::scale(2.0, 2.0);
        let clip = WorldClip::Rect(rect(0.0, 0.0, 30.0, 100.0));
        assert_eq!(
            classify(clip, rect(10.0, 0.0, 20.0, 20.0), scale),
            NativeClip::Partial(rect(0.0, 0.0, 10.0, 20.0))
        );
        // A translation moves the element, not the clip.
        let shifted = AffineTransform::translation(200.0, 0.0);
        assert_eq!(
            classify(clip, rect(0.0, 0.0, 20.0, 20.0), shifted),
            NativeClip::Hidden
        );
        let singular = AffineTransform::scale(0.0, 1.0);
        assert_eq!(
            classify(clip, rect(0.0, 0.0, 20.0, 20.0), singular),
            NativeClip::Hidden
        );
    }
}
