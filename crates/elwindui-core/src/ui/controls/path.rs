//! `elwindui::ui::Path` — self-drawn shape with an arbitrary contour.

use super::*;
use crate::graphics::{Clip, FillRule};

/// `elwindui::ui::Path` (see `docs/specs/ui_spec.md#path`), WinUI3's `Shapes.Path`.
#[elwindui_macros::class(inherits = crate::ui::Shape, sealed)]
#[prop(data: Option<crate::graphics::Path>)]
#[prop(fill_rule: Option<crate::graphics::FillRule>)]
#[prop(stretch: Option<crate::graphics::Stretch>)]
pub struct Path {
    data: RefCell<Option<crate::graphics::Path>>,
    fill_rule: Cell<FillRule>,
    stretch: Cell<Stretch>,
}

#[elwindui_macros::class]
impl Path {
    fn data(&self) -> Option<crate::graphics::Path> {
        self.data.borrow().clone()
    }
    fn set_data(&self, data: Option<crate::graphics::Path>) {
        if *self.data.borrow() == data {
            return;
        }
        *self.data.borrow_mut() = data;
        self.invalidate_measure();
    }
    fn fill_rule(&self) -> FillRule {
        self.fill_rule.get()
    }
    fn set_fill_rule(&self, fill_rule: FillRule) {
        self.fill_rule.set(fill_rule);
        self.invalidate_render();
    }
    fn stretch(&self) -> Stretch {
        self.stretch.get()
    }
    fn set_stretch(&self, stretch: Stretch) {
        self.stretch.set(stretch);
        self.invalidate_measure();
    }
    #[overrides]
    fn measure_override(&self, available: Size) -> Size {
        let data = self.data.borrow();
        let Some(data) = data.as_ref() else {
            return Size::default();
        };
        let thickness = stroke_thickness(&self.base);
        let bounds = data.contour_bounds();
        if self.stretch.get() == Stretch::None {
            // WinUI keeps the contour's own coordinates, so the space before it counts too.
            return Size {
                width: (bounds.x + bounds.width + thickness * 0.5).max(0.0),
                height: (bounds.y + bounds.height + thickness * 0.5).max(0.0),
            };
        }
        let inner = Size {
            width: (available.width - thickness).max(0.0),
            height: (available.height - thickness).max(0.0),
        };
        stretched(bounds, self.stretch.get(), thickness, inner).size
    }
    #[overrides]
    fn hit_test_content(&self) -> bool {
        // Nothing is drawn, and so nothing is hit, without both a brush and a contour.
        (self.base.fill.borrow().is_some() || self.base.stroke.borrow().is_some())
            && self.data.borrow().is_some()
    }
    #[overrides]
    fn render(&self, context: &mut RenderContext<'_>) {
        let Some(mut path) = self.data.borrow().clone() else {
            return;
        };
        let size = Size {
            width: self.arranged_width().unwrap_or(0.0),
            height: self.arranged_height().unwrap_or(0.0),
        };
        let thickness = stroke_thickness(&self.base);
        let mut clipped = false;
        if self.stretch.get() != Stretch::None {
            let bounds = path.contour_bounds();
            // Where the stroke takes a whole axis, WinUI's `GetStretchTransform` scales the contour
            // to the stroke's thickness instead of collapsing it.
            let inner = |extent: f32| {
                if extent > thickness {
                    extent - thickness
                } else {
                    thickness
                }
            };
            let target = Size {
                width: inner(size.width),
                height: inner(size.height),
            };
            let fit = stretched(bounds, self.stretch.get(), thickness, target);
            // Space left over is shared; a contour larger than the element starts at its origin.
            let centred = |target: f32, drawn: f32| (target - drawn).max(0.0) * 0.5;
            let left = thickness * 0.5 + centred(target.width, bounds.width * fit.scale_x);
            let top = thickness * 0.5 + centred(target.height, bounds.height * fit.scale_y);
            path = path.transformed(AffineTransform {
                m11: fit.scale_x,
                m12: 0.0,
                m21: 0.0,
                m22: fit.scale_y,
                dx: left - bounds.x * fit.scale_x,
                dy: top - bounds.y * fit.scale_y,
            });
            clipped = fit.size.width > size.width + 0.01 || fit.size.height > size.height + 0.01;
        }
        if clipped {
            context.push_clip(Clip::Rect(Rect {
                x: 0.0,
                y: 0.0,
                width: size.width,
                height: size.height,
            }));
        }
        if let Some(fill) = self.base.fill.borrow().as_ref() {
            context.fill_path(&path, fill, self.fill_rule.get());
        }
        if let Some(stroke) = self.base.stroke.borrow().as_ref()
            && thickness > 0.0
        {
            let style = StrokeStyle {
                width: thickness,
                ..Default::default()
            };
            context.stroke_path(&path, stroke, &style);
        }
        if clipped {
            context.pop_clip();
        }
    }
    #[inherent]
    pub fn into_node(self: Rc<Self>) -> Rc<dyn UIElementExt> {
        self
    }
    fn construct() -> Self {
        Self {
            base: Shape::construct(),
            data: RefCell::new(None),
            fill_rule: Cell::new(FillRule::EvenOdd),
            stretch: Cell::new(Stretch::None),
        }
    }
}

fn stroke_thickness(shape: &Shape) -> f32 {
    if shape.stroke.borrow().is_some() {
        shape.stroke_width.get().max(0.0)
    } else {
        0.0
    }
}

struct StretchedContour {
    scale_x: f32,
    scale_y: f32,
    /// The scaled contour including its stroke, which is not scaled.
    size: Size,
}

/// Scales a contour with `bounds` to `inner`, the space left inside the stroke (WinUI
/// `CShape::ApplyContentStretch`).
///
/// A contour that is flat on an axis keeps that axis at 1, and the uniform modes count that 1 like
/// any other scale. An unbounded axis has no scale: `Fill` keeps it at 1 and the uniform modes
/// follow the other axis.
fn stretched(bounds: Rect, stretch: Stretch, thickness: f32, inner: Size) -> StretchedContour {
    let axis = |inner: f32, extent: f32| {
        inner
            .is_finite()
            .then(|| if extent > 0.0 { inner / extent } else { 1.0 })
    };
    let (x, y) = (
        axis(inner.width, bounds.width),
        axis(inner.height, bounds.height),
    );
    let (scale_x, scale_y) = match (stretch, x, y) {
        (Stretch::None, ..) => (1.0, 1.0),
        (Stretch::Uniform, Some(x), Some(y)) => (x.min(y), x.min(y)),
        (Stretch::UniformToFill, Some(x), Some(y)) => (x.max(y), x.max(y)),
        (Stretch::Uniform | Stretch::UniformToFill, Some(one), None)
        | (Stretch::Uniform | Stretch::UniformToFill, None, Some(one)) => (one, one),
        _ => (x.unwrap_or(1.0), y.unwrap_or(1.0)),
    };
    StretchedContour {
        scale_x,
        scale_y,
        size: Size {
            width: bounds.width * scale_x + thickness,
            height: bounds.height * scale_y + thickness,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::PathBuilder;

    /// A 20 x 10 rectangle whose near corner is at (4, 6).
    fn path(stretch: Stretch, stroke: f32) -> Rc<Path> {
        let mut builder = PathBuilder::new();
        builder.add_rect(Rect {
            x: 4.0,
            y: 6.0,
            width: 20.0,
            height: 10.0,
        });
        let path = Path::new();
        path.set_data(Some(builder.build().unwrap()));
        path.set_stretch(stretch);
        path.set_fill(Some(Brush::Solid(Color::BLACK)));
        if stroke > 0.0 {
            path.set_stroke(Some(Brush::Solid(Color::BLACK)));
            path.set_stroke_width(stroke);
        }
        path
    }

    fn natural(path: &Rc<Path>, width: f32, height: f32) -> (f32, f32) {
        path.measure(Size { width, height });
        let size = path.measured_size().unwrap();
        (size.width, size.height)
    }

    fn drawn(path: &Rc<Path>, width: f32, height: f32) -> (Rect, Vec<RenderCommand>) {
        let root: Rc<dyn UIElementExt> = path.clone();
        path.measure(Size { width, height });
        path.arrange(Rect {
            x: 0.0,
            y: 0.0,
            width,
            height,
        });
        let mut group = RenderGroup::new(1, Point { x: 0.0, y: 0.0 }, None);
        root.render(&mut RenderContext::begin_group(
            &mut group.commands,
            Point { x: 0.0, y: 0.0 },
            None,
        ));
        let bounds = group
            .commands
            .iter()
            .find_map(|command| match command {
                RenderCommand::FillPath { path, .. } => Some(path.contour_bounds()),
                _ => None,
            })
            .expect("filled contour");
        (bounds, group.commands)
    }

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn natural_size_follows_winui_for_every_stretch() {
        // `None` keeps the contour where it is and includes half of the stroke.
        assert_eq!(
            natural(&path(Stretch::None, 0.0), 100.0, 100.0),
            (24.0, 16.0)
        );
        assert_eq!(
            natural(&path(Stretch::None, 2.0), 100.0, 100.0),
            (25.0, 17.0)
        );
        assert_eq!(natural(&path(Stretch::Fill, 2.0), 42.0, 52.0), (42.0, 52.0));
        assert_eq!(
            natural(&path(Stretch::Uniform, 2.0), 42.0, 52.0),
            (42.0, 22.0)
        );
        assert_eq!(
            natural(&path(Stretch::UniformToFill, 0.0), 40.0, 50.0),
            (100.0, 50.0)
        );
    }

    #[test]
    fn an_unbounded_axis_does_not_scale_to_infinity() {
        let inf = f32::INFINITY;
        assert_eq!(natural(&path(Stretch::Fill, 0.0), inf, 30.0), (20.0, 30.0));
        assert_eq!(
            natural(&path(Stretch::Uniform, 0.0), inf, 30.0),
            (60.0, 30.0)
        );
        assert_eq!(
            natural(&path(Stretch::Uniform, 0.0), inf, inf),
            (20.0, 10.0)
        );
    }

    #[test]
    fn stretch_scales_the_contour_but_not_the_stroke() {
        assert_eq!(
            drawn(&path(Stretch::None, 0.0), 100.0, 100.0).0,
            rect(4.0, 6.0, 20.0, 10.0)
        );
        let (bounds, commands) = drawn(&path(Stretch::Fill, 2.0), 42.0, 52.0);
        assert_eq!(bounds, rect(1.0, 1.0, 40.0, 50.0));
        assert!(commands.iter().any(
            |command| matches!(command, RenderCommand::StrokePath { stroke, .. } if stroke.width == 2.0)
        ));
        // The space `Uniform` leaves is shared by both sides.
        assert_eq!(
            drawn(&path(Stretch::Uniform, 0.0), 40.0, 50.0).0,
            rect(0.0, 15.0, 40.0, 20.0)
        );
    }

    #[test]
    fn uniform_to_fill_is_clipped_to_the_element() {
        let (bounds, commands) = drawn(&path(Stretch::UniformToFill, 0.0), 40.0, 50.0);
        assert_eq!(bounds, rect(0.0, 0.0, 100.0, 50.0));
        assert!(matches!(commands[0], RenderCommand::PushClip { .. }));
        assert!(matches!(commands.last(), Some(RenderCommand::PopClip)));
    }

    /// A flat axis has the scale 1, which the uniform modes compare like any other.
    #[test]
    fn a_flat_contour_keeps_its_flat_axis_at_one() {
        let mut builder = PathBuilder::new();
        builder.add_line(Point { x: 0.0, y: 0.0 }, Point { x: 10.0, y: 0.0 });
        let line = Path::new();
        line.set_data(Some(builder.build().unwrap()));
        for (stretch, width, expected) in [
            (Stretch::Fill, 50.0, 50.0),
            (Stretch::Uniform, 50.0, 10.0),
            (Stretch::Uniform, 5.0, 5.0),
            (Stretch::UniformToFill, 50.0, 50.0),
            (Stretch::UniformToFill, 5.0, 10.0),
        ] {
            line.set_stretch(stretch);
            assert_eq!(natural(&line, width, 50.0), (expected, 0.0), "{stretch:?}");
        }
    }

    /// WinUI's own cases for a stroke as thick as the element: the 20 x 10 contour is still drawn,
    /// and centred in the space the stroke's thickness stands in for.
    #[test]
    fn a_stroke_as_thick_as_the_element_does_not_collapse_the_contour() {
        for (stretch, width, height, expected) in [
            (Stretch::Fill, 10.0, 10.0, rect(10.0, 10.0, 20.0, 20.0)),
            (Stretch::Uniform, 10.0, 10.0, rect(10.0, 15.0, 20.0, 10.0)),
            (Stretch::Uniform, 30.0, 12.0, rect(10.0, 17.5, 10.0, 5.0)),
            (Stretch::Uniform, 100.0, 10.0, rect(30.0, 10.0, 40.0, 20.0)),
        ] {
            let drawn = drawn(&path(stretch, 20.0), width, height).0;
            assert_eq!(drawn, expected, "{stretch:?} in {width} x {height}");
        }
    }

    #[test]
    fn without_a_contour_it_takes_no_space_and_draws_nothing() {
        let empty = Path::new();
        empty.set_fill(Some(Brush::Solid(Color::BLACK)));
        assert_eq!(natural(&empty, 50.0, 50.0), (0.0, 0.0));
        let mut commands = Vec::new();
        empty.render(&mut RenderContext::begin_group(
            &mut commands,
            Point { x: 0.0, y: 0.0 },
            None,
        ));
        assert!(commands.is_empty());
    }
}
