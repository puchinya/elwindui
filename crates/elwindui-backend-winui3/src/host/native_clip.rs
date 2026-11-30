//! Render-tree flattening and `clip_to_bounds` for the WinUI 3 host.
//!
//! [`flatten`] walks the retained `RenderGroup` tree with Core's coordinate rule (the same one
//! `engine.rs`'s `hit_test_at` uses): a group's local-to-root transform is its parent's, then its
//! layout offset, then its local presentation transform. Every command is reported in that
//! group-local space with its local-to-root transform, and a group's own clip brackets its
//! commands and all of its descendants.
//!
//! Composition nodes are clipped exactly through the island clip stack. A projected XAML child
//! (`Text` / `NativeControl`) cannot join a Composition island, so [`NativeClipStack`] keeps the
//! axis-aligned world bounds of every active clip (a rounded, path or rotated clip contributes its
//! bounding box; a clip with no area is empty however it is transformed). [`classify`] then decides
//! per child: fully inside means no clip, partly inside means a rectangular XAML `UIElement.Clip`
//! (which clips XAML hit testing too), fully outside means an empty clip with input disabled and
//! keyboard focus released. The element is never collapsed or detached, so native measurement
//! stays valid and the visual-tree structure is still owned by `set_tree`.

use elwindui_core::base::{AffineTransform, Point, Rect};
use elwindui_core::graphics::{RenderCommand, RenderGroup};

/// One entry of the flattened render tree, in paint order.
pub(crate) enum Collected<'a> {
    /// A command of group `group_id` at `index`, in that group's local space; `transform` maps
    /// that space to the host root.
    Command {
        group_id: u64,
        index: usize,
        command: &'a RenderCommand,
        transform: AffineTransform,
        opacity: f32,
        input_enabled: bool,
    },
    /// A group's own clip, `rect` in the group's local space mapped to the root by `transform`.
    /// Emitted before the group's first command, even for a group that records none.
    PushGroupClip {
        rect: Rect,
        transform: AffineTransform,
    },
    /// Closes the latest `PushGroupClip`, after the group's last descendant.
    PopGroupClip,
}

/// Flattens `root` in paint order with Core's local-to-root composition.
pub(crate) fn flatten(root: &RenderGroup) -> Vec<Collected<'_>> {
    fn visit<'a>(
        group: &'a RenderGroup,
        parent_to_root: AffineTransform,
        parent_opacity: f32,
        parent_input_enabled: bool,
        out: &mut Vec<Collected<'a>>,
    ) {
        let transform = parent_to_root
            .concat(&AffineTransform::translation(
                group.offset.x,
                group.offset.y,
            ))
            .concat(&group.transform);
        let opacity = parent_opacity * group.opacity;
        let input_enabled = parent_input_enabled && group.input_enabled;
        if let Some(clip) = group.clip {
            out.push(Collected::PushGroupClip {
                rect: clip,
                transform,
            });
        }
        for (index, command) in group.commands.iter().enumerate() {
            out.push(Collected::Command {
                group_id: group.id,
                index,
                command,
                transform,
                opacity,
                input_enabled,
            });
        }
        for child in &group.children {
            visit(child, transform, opacity, input_enabled, out);
        }
        if group.clip.is_some() {
            out.push(Collected::PopGroupClip);
        }
    }
    let mut out = Vec::new();
    visit(root, AffineTransform::IDENTITY, 1.0, true, &mut out);
    out
}

/// The world bounds of the active clips seen by projected XAML children, kept in step with the
/// Composition clip stack (one entry per group clip and per command-level clip).
#[derive(Default)]
pub(crate) struct NativeClipStack {
    /// `None` is a clip with no area.
    entries: Vec<Option<Rect>>,
}

impl NativeClipStack {
    /// Pushes a clip whose local `rect` is mapped to the root by `transform`.
    pub(crate) fn push_rect(&mut self, rect: Rect, transform: AffineTransform) {
        let bounds = (rect.width > 0.0 && rect.height > 0.0)
            .then(|| crate::render::composition::transformed_bounds(rect, transform));
        self.entries.push(bounds);
    }

    /// Pushes a non-rectangular clip by its world bounding box (`None` when it has no area).
    pub(crate) fn push_bounds(&mut self, bounds: Option<Rect>) {
        self.entries
            .push(bounds.filter(|rect| rect.width > 0.0 && rect.height > 0.0));
    }

    pub(crate) fn pop(&mut self) {
        self.entries.pop();
    }

    pub(crate) fn current(&self) -> WorldClip {
        WorldClip::of(&self.entries)
    }
}

/// The intersection of the clips active around a command, in world (host) coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum WorldClip {
    /// No clip is active.
    Unclipped,
    /// The active clips intersect in this rect.
    Rect(Rect),
    /// The active clips do not intersect, or one has no area: nothing inside is visible.
    Empty,
}

impl WorldClip {
    /// The intersection of a stack of world-space clip bounds (`None` is a clip with no area).
    pub(crate) fn of(stack: &[Option<Rect>]) -> Self {
        let mut current: Option<Rect> = None;
        for entry in stack {
            let Some(clip) = entry else {
                return Self::Empty;
            };
            current = match current {
                None => Some(*clip),
                Some(rect) => match rect.intersect(*clip) {
                    Some(rect) => Some(rect),
                    None => return Self::Empty,
                },
            };
        }
        current.map_or(Self::Unclipped, Self::Rect)
    }
}

/// Where a projected XAML child is placed: XAML puts the element at `Canvas.Left/Top` and applies
/// its `RenderTransform` about the element's own top-left corner, so a command `rect` in
/// group-local space with local-to-root `transform` is placed at the transformed top-left corner
/// with only the linear part as the render transform. A pure translation therefore yields an
/// identity render transform and an absolute rect, exactly the untransformed placement.
pub(crate) fn place(rect: Rect, transform: AffineTransform) -> (Rect, AffineTransform) {
    let origin = transform.transform_point(Point {
        x: rect.x,
        y: rect.y,
    });
    (
        Rect {
            x: origin.x,
            y: origin.y,
            width: rect.width,
            height: rect.height,
        },
        AffineTransform {
            dx: 0.0,
            dy: 0.0,
            ..transform
        },
    )
}

/// How a projected XAML child is clipped, in the element's own local coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum NativeClip {
    /// Entirely visible: the element carries no clip.
    Unclipped,
    /// Partly visible: clip the element's visual to this local rect.
    Partial(Rect),
    /// Entirely clipped away: an empty clip, with hit testing and tab stop disabled.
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
            WorldClip::of(&[
                Some(rect(0.0, 0.0, 100.0, 100.0)),
                Some(rect(50.0, 20.0, 100.0, 30.0))
            ]),
            WorldClip::Rect(rect(50.0, 20.0, 50.0, 30.0))
        );
        assert_eq!(
            WorldClip::of(&[
                Some(rect(0.0, 0.0, 10.0, 10.0)),
                Some(rect(20.0, 0.0, 10.0, 10.0))
            ]),
            WorldClip::Empty
        );
    }

    #[test]
    fn a_zero_size_clip_is_empty_even_alone_outermost_or_rotated() {
        // CustomTabView hides a non-selected page by arranging it to 0x0 with clip_to_bounds.
        let mut stack = NativeClipStack::default();
        stack.push_rect(rect(10.0, 10.0, 0.0, 0.0), AffineTransform::IDENTITY);
        assert_eq!(stack.current(), WorldClip::Empty);
        stack.push_rect(rect(0.0, 0.0, 100.0, 100.0), AffineTransform::IDENTITY);
        assert_eq!(
            stack.current(),
            WorldClip::Empty,
            "an outer empty clip stays empty"
        );
        stack.pop();
        stack.pop();
        stack.push_rect(rect(0.0, 0.0, 100.0, 100.0), AffineTransform::IDENTITY);
        stack.push_rect(rect(10.0, 10.0, 0.0, 0.0), AffineTransform::IDENTITY);
        assert_eq!(
            stack.current(),
            WorldClip::Empty,
            "an inner empty clip empties it"
        );
        stack.pop();
        stack.pop();
        // A zero-width clip rotated by 45 degrees has a bounding box with area, yet clips all.
        stack.push_rect(
            rect(0.0, 0.0, 0.0, 100.0),
            AffineTransform::rotation(std::f32::consts::FRAC_PI_4),
        );
        assert_eq!(stack.current(), WorldClip::Empty);
        stack.pop();
        stack.push_bounds(Some(rect(5.0, 5.0, 0.0, 10.0)));
        assert_eq!(stack.current(), WorldClip::Empty);
        stack.pop();
        assert_eq!(stack.current(), WorldClip::Unclipped);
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

    fn group(id: u64, offset: (f32, f32), clip: Option<Rect>) -> RenderGroup {
        let mut group = RenderGroup::new(
            id,
            Point {
                x: offset.0,
                y: offset.1,
            },
            clip,
        );
        group.size = elwindui_core::base::Size {
            width: clip.map_or(0.0, |c| c.width),
            height: clip.map_or(0.0, |c| c.height),
        };
        group
    }

    fn shape(entries: &[Collected<'_>]) -> Vec<String> {
        entries
            .iter()
            .map(|entry| match entry {
                Collected::Command {
                    group_id, command, ..
                } => match command {
                    RenderCommand::PushClip { .. } => format!("{group_id}:push"),
                    RenderCommand::PopClip => format!("{group_id}:pop"),
                    _ => format!("{group_id}:draw"),
                },
                Collected::PushGroupClip { .. } => "clip{".to_owned(),
                Collected::PopGroupClip => "}".to_owned(),
            })
            .collect()
    }

    #[test]
    fn group_clips_bracket_commands_and_descendants_even_without_commands() {
        use elwindui_core::graphics::Clip;
        let mut root = group(1, (0.0, 0.0), None);
        // A clipping group with no commands of its own, whose child uses a command-level clip.
        let mut clipper = group(2, (0.0, 0.0), Some(rect(0.0, 0.0, 50.0, 50.0)));
        let mut leaf = group(3, (0.0, 0.0), None);
        leaf.commands = vec![
            RenderCommand::PushClip {
                clip: Clip::Rect(rect(0.0, 0.0, 10.0, 10.0)),
            },
            RenderCommand::PopOpacity,
            RenderCommand::PopClip,
        ];
        clipper.children.push(leaf);
        root.children.push(clipper);
        let mut after = group(4, (0.0, 0.0), None);
        after.commands = vec![RenderCommand::PopOpacity];
        root.children.push(after);

        let entries = flatten(&root);
        assert_eq!(
            shape(&entries),
            ["clip{", "3:push", "3:draw", "3:pop", "}", "4:draw"],
            "the group clip opens before and closes after its subtree, LIFO with command clips"
        );

        // Replaying the entries the way the host does keeps the native stack in step.
        let mut stack = NativeClipStack::default();
        let mut seen = Vec::new();
        for entry in &entries {
            match entry {
                Collected::PushGroupClip { rect, transform } => stack.push_rect(*rect, *transform),
                Collected::PopGroupClip => stack.pop(),
                Collected::Command {
                    command, transform, ..
                } => match command {
                    RenderCommand::PushClip {
                        clip: Clip::Rect(clip),
                    } => stack.push_rect(*clip, *transform),
                    RenderCommand::PopClip => stack.pop(),
                    _ => seen.push(stack.current()),
                },
            }
        }
        assert_eq!(
            seen,
            [
                WorldClip::Rect(rect(0.0, 0.0, 10.0, 10.0)),
                WorldClip::Unclipped
            ]
        );
    }

    #[test]
    fn flatten_composes_offsets_and_transforms_like_core_hit_testing() {
        // Parent at (100, 0) scaled 2x about its top-left; child at (10, 5) inside it.
        let mut root = group(1, (0.0, 0.0), None);
        let mut parent = group(2, (100.0, 0.0), Some(rect(0.0, 0.0, 20.0, 20.0)));
        parent.transform = AffineTransform::scale(2.0, 2.0);
        let mut child = group(3, (10.0, 5.0), None);
        child.commands = vec![RenderCommand::PopOpacity];
        parent.children.push(child);
        root.children.push(parent);

        let entries = flatten(&root);
        let Collected::PushGroupClip {
            rect: clip,
            transform,
        } = &entries[0]
        else {
            panic!("the parent's clip comes first");
        };
        // Core: root = T(100,0) . S(2): the clip covers 100..140 x 0..40, not 200..240.
        let mut stack = NativeClipStack::default();
        stack.push_rect(*clip, *transform);
        assert_eq!(
            stack.current(),
            WorldClip::Rect(rect(100.0, 0.0, 40.0, 40.0))
        );
        let Collected::Command { transform, .. } = &entries[1] else {
            panic!("then the child's command");
        };
        // Core: T(100,0) . S(2) . T(10,5): local (0,0) is at (120, 10).
        assert_eq!(
            transform.transform_point(Point { x: 0.0, y: 0.0 }),
            Point { x: 120.0, y: 10.0 }
        );

        // A projected child placed from that transform lands where XAML draws it.
        let (placed, linear) = place(rect(1.0, 2.0, 4.0, 4.0), *transform);
        assert_eq!(placed, rect(122.0, 14.0, 4.0, 4.0));
        assert_eq!(linear, AffineTransform::scale(2.0, 2.0));
        // 8x8 on screen at (122, 14) is inside the 100..140 clip.
        assert_eq!(
            classify(stack.current(), placed, linear),
            NativeClip::Unclipped
        );
        // Moved to local x=12 it spans 144..152 on screen: outside.
        let (placed, linear) = place(rect(12.0, 2.0, 4.0, 4.0), *transform);
        assert_eq!(
            classify(stack.current(), placed, linear),
            NativeClip::Hidden
        );
        // At local x=9 it spans 138..146: partly inside, the visible part is local 0..1.
        let (placed, linear) = place(rect(9.0, 2.0, 4.0, 4.0), *transform);
        assert_eq!(
            classify(stack.current(), placed, linear),
            NativeClip::Partial(rect(0.0, 0.0, 1.0, 4.0))
        );
    }

    #[test]
    fn a_pure_translation_places_exactly_like_the_untransformed_path() {
        let world = AffineTransform::translation(30.0, 40.0);
        let (placed, linear) = place(rect(5.0, 6.0, 7.0, 8.0), world);
        assert_eq!(placed, rect(35.0, 46.0, 7.0, 8.0));
        assert_eq!(linear, AffineTransform::IDENTITY);
    }

    #[test]
    fn a_rotated_clip_uses_its_bounding_box_for_projected_children() {
        let mut stack = NativeClipStack::default();
        stack.push_rect(
            rect(0.0, 0.0, 10.0, 10.0),
            AffineTransform::rotation(std::f32::consts::FRAC_PI_2),
        );
        let WorldClip::Rect(bounds) = stack.current() else {
            panic!("a rotated clip with area is a rect");
        };
        assert!((bounds.x + 10.0).abs() < 1e-4 && bounds.y.abs() < 1e-4);
        assert!((bounds.width - 10.0).abs() < 1e-4 && (bounds.height - 10.0).abs() < 1e-4);
    }
}
