use super::core::base::{Point, Rect, Size};
use super::core::graphics::{
    Brush, ImageSource, LineCap, LineJoin, Path, PathBuilder, StrokeStyle, VectorGroup,
    VectorImageBuilder, VectorNode, VectorPaint, VectorPaintOrder, VectorPathNode,
    VectorShapeRendering, VectorStroke,
};
use super::core::layout::{HorizontalAlignment, VerticalAlignment};
use super::core::ui::{IconSourceElement, IconSourceElementExt, UIElementExt};
use std::rc::Rc;
use std::sync::OnceLock;

/// Small monochrome symbols used by the docking chrome. These are intentionally separate from
/// `SystemIcon`: they are private interaction affordances, not public semantic menu icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChromeIcon {
    Close,
    /// Auto-hide ("unpin") affordance of docked chrome: a pin with a small badge, like the
    /// reference's Segoe Fluent `E77A` button.
    Pin,
    Float,
    /// Re-dock affordance of an open auto-hide pane: a plain push-pin, like the reference's
    /// `E840` button.
    Pinned,
    /// `CustomTabView`'s add-tab affordance: a plus, like the standard WinUI 3 TabView add button
    /// (Issue #334).
    Add,
    /// `CustomTabView`'s scroll-backward affordance: a left chevron, like the standard WinUI 3
    /// TabView `ScrollDecreaseButton`.
    ScrollBackward,
    /// The scroll-forward affordance: a right chevron (`ScrollIncreaseButton`).
    ScrollForward,
}

impl ChromeIcon {
    fn index(self) -> usize {
        match self {
            Self::Close => 0,
            Self::Pin => 1,
            Self::Float => 2,
            Self::Pinned => 1,
            Self::Add => 3,
            Self::ScrollBackward => 4,
            Self::ScrollForward => 5,
        }
    }
}

fn point(x: f32, y: f32) -> Point {
    Point { x, y }
}

fn close_path() -> Path {
    let mut path = PathBuilder::new();
    // A 10-pixel cross centered in the 16-pixel box, the visible size of the reference glyph.
    path.add_line(point(3.0, 3.0), point(13.0, 13.0));
    path.add_line(point(13.0, 3.0), point(3.0, 13.0));
    path.build().expect("static close icon geometry is valid")
}

fn pin_path() -> Path {
    let mut path = PathBuilder::new();
    path.move_to(point(5.0, 3.0))
        .line_to(point(11.0, 3.0))
        .line_to(point(10.2, 5.0))
        .line_to(point(10.7, 8.5))
        .line_to(point(5.3, 8.5))
        .line_to(point(5.8, 5.0))
        .close();
    path.add_line(point(8.0, 8.5), point(8.0, 14.0));
    path.build().expect("static pin icon geometry is valid")
}

fn float_path() -> Path {
    let mut path = PathBuilder::new();
    path.add_rect(Rect {
        x: 4.5,
        y: 2.5,
        width: 9.0,
        height: 9.0,
    });
    path.add_rect(Rect {
        x: 2.5,
        y: 5.5,
        width: 9.0,
        height: 8.0,
    });
    path.build().expect("static float icon geometry is valid")
}

fn add_path() -> Path {
    let mut path = PathBuilder::new();
    // A 10-pixel plus centered in the 16-pixel box, matching the close cross's visible size.
    path.add_line(point(8.0, 3.0), point(8.0, 13.0));
    path.add_line(point(3.0, 8.0), point(13.0, 8.0));
    path.build().expect("static add icon geometry is valid")
}

fn chevron_path(forward: bool) -> Path {
    let mut path = PathBuilder::new();
    // A 5×10 chevron centered in the 16-pixel box.
    let (tip, base) = if forward { (10.5, 5.5) } else { (5.5, 10.5) };
    path.move_to(point(base, 3.0))
        .line_to(point(tip, 8.0))
        .line_to(point(base, 13.0));
    path.build().expect("static chevron icon geometry is valid")
}

fn chrome_geometry() -> &'static [Path; 6] {
    static CACHE: OnceLock<[Path; 6]> = OnceLock::new();
    CACHE.get_or_init(|| {
        [
            close_path(),
            pin_path(),
            float_path(),
            add_path(),
            chevron_path(false),
            chevron_path(true),
        ]
    })
}

fn badge_path() -> &'static Path {
    static CACHE: OnceLock<Path> = OnceLock::new();
    CACHE.get_or_init(|| {
        let mut path = PathBuilder::new();
        path.add_circle(point(12.0, 12.0), 2.0);
        path.build().expect("static pin badge geometry is valid")
    })
}

fn stroke_node(
    path: Path,
    transform: super::core::base::AffineTransform,
    brush: &Brush,
) -> VectorNode {
    VectorNode::Path(VectorPathNode {
        path,
        transform,
        fill: None,
        stroke: Some(VectorStroke {
            paint: VectorPaint::Brush(brush.clone()),
            opacity: 1.0,
            style: StrokeStyle {
                width: 1.5,
                start_cap: LineCap::Round,
                end_cap: LineCap::Round,
                dash_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..StrokeStyle::default()
            },
        }),
        paint_order: VectorPaintOrder::default(),
        rendering: VectorShapeRendering::GeometricPrecision,
        visibility: true,
    })
}

/// The 16x16 vector image of `kind` stroked with `foreground`. `None` is the platform
/// default: the glyph color of the effective appearance, or the text default when no backend
/// reports an appearance (Issue #398).
fn chrome_icon_source(
    kind: ChromeIcon,
    foreground: Option<Brush>,
) -> super::core::graphics::IconSource {
    let brush = foreground.unwrap_or_else(|| match super::core::theme::platform_prefers_dark() {
        Some(_) => super::support::chrome_glyph_brush(super::chrome_palette_is_dark()),
        None => {
            super::core::graphics::text_backend()
                .default_text_style()
                .foreground
        }
    });
    use super::core::base::AffineTransform;
    let tilted = matches!(kind, ChromeIcon::Pin | ChromeIcon::Pinned);
    let transform = if tilted {
        AffineTransform::translation(8.0, 8.0)
            .concat(&AffineTransform::rotation(std::f32::consts::FRAC_PI_4))
            .concat(&AffineTransform::translation(-8.0, -8.0))
    } else {
        AffineTransform::IDENTITY
    };
    let mut nodes = vec![stroke_node(
        chrome_geometry()[kind.index()].clone(),
        transform,
        &brush,
    )];
    if kind == ChromeIcon::Pin {
        nodes.push(stroke_node(
            badge_path().clone(),
            AffineTransform::IDENTITY,
            &brush,
        ));
    }
    let image = VectorImageBuilder::new(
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
    .expect("16x16 chrome icon canvas is valid")
    .root(VectorGroup {
        children: std::sync::Arc::from(nodes),
        ..VectorGroup::default()
    })
    .finish()
    .expect("static chrome icon scene is valid");
    super::core::graphics::IconSource::Image(ImageSource::Vector(image))
}

/// Creates a crisp, backend-neutral vector glyph with a centered 16x16 drawing box.
pub fn chrome_icon(kind: ChromeIcon, foreground: Option<Brush>) -> Rc<dyn UIElementExt> {
    let icon = IconSourceElement::new();
    icon.set_icon_source(Some(chrome_icon_source(kind, foreground)));
    icon.set_width(16.0);
    icon.set_height(16.0);
    icon.set_horizontal_alignment(HorizontalAlignment::Center);
    icon.set_vertical_alignment(VerticalAlignment::Center);
    icon.into_node()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::graphics::PathCommand;

    #[test]
    fn chrome_symbols_use_cached_vector_paths() {
        let first = chrome_geometry();
        let second = chrome_geometry();
        assert!(std::ptr::eq(first, second));
        assert_eq!(first[ChromeIcon::Close.index()].commands().len(), 4);
        assert!(
            first[ChromeIcon::Pin.index()]
                .commands()
                .iter()
                .any(|command| matches!(command, PathCommand::Close))
        );
        assert_eq!(first[ChromeIcon::Float.index()].commands().len(), 10);
        assert_eq!(first[ChromeIcon::Add.index()].commands().len(), 4);
    }
}

/// Repaints an icon made by [`chrome_icon`] in place with a new foreground: the element keeps its
/// identity and size, so only rendering is invalidated. Returns `false` when `icon` is not a
/// chrome icon element.
#[doc(hidden)]
pub fn repaint_chrome_icon(
    icon: &Rc<dyn UIElementExt>,
    kind: ChromeIcon,
    foreground: Option<Brush>,
) -> bool {
    let Some(element) = icon.as_any().downcast_ref::<IconSourceElement>() else {
        return false;
    };
    element.set_icon_source(Some(chrome_icon_source(kind, foreground)));
    true
}
