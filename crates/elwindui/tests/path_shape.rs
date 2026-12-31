//! `Path` authored in `view!`: its contour, stretch and brushes follow the component's properties.

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::core::base::{Rect, Size};
use elwindui::core::graphics::{
    Brush, Color, FillRule, PathBuilder, RenderCommand, RenderTree, Stretch,
};
use elwindui::core::theme::BrushStyle;
use elwindui::core::ui::{UIElementExt, layout_root};
use std::rc::Rc;

#[elwindui::component(inherits VerticalLayout)]
struct Figure {
    #[prop(default = None)]
    contour: Option<elwindui::core::graphics::Path>,
    #[prop(default = Stretch::None)]
    fit: Stretch,
    #[prop(default = BrushStyle::Value(Color::BLACK.into()))]
    ink: BrushStyle,
    body: view! {
        Path {
            data: contour
            stretch: fit
            fill: ink
            fill_rule: FillRule::NonZero
        }
    },
}

#[elwindui::component]
impl Figure {}

fn square(side: f32) -> elwindui::core::graphics::Path {
    let mut path = PathBuilder::new();
    path.add_rect(Rect {
        x: 0.0,
        y: 0.0,
        width: side,
        height: side,
    });
    path.build().unwrap()
}

/// The filled contour's size, brush and rule after a layout 40 wide.
fn drawn(root: &Rc<dyn UIElementExt>) -> Option<(f32, f32, Brush, FillRule)> {
    layout_root(
        root,
        Size {
            width: 40.0,
            height: 100.0,
        },
    );
    let tree = RenderTree::new::<()>(root);
    tree.root.children[0]
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::FillPath { path, brush, rule } => Some((
                path.bounds().width,
                path.bounds().height,
                brush.clone(),
                *rule,
            )),
            _ => None,
        })
}

#[test]
fn an_authored_path_follows_its_properties() {
    let figure = Figure::new();
    let root: Rc<dyn UIElementExt> = figure.clone();
    let black = Brush::Solid(Color::BLACK);
    assert_eq!(drawn(&root), None, "no contour, nothing drawn");

    figure.set_contour(Some(square(10.0)));
    assert_eq!(
        drawn(&root),
        Some((10.0, 10.0, black.clone(), FillRule::NonZero))
    );
    figure.set_fit(Stretch::Uniform);
    assert_eq!(drawn(&root), Some((40.0, 40.0, black, FillRule::NonZero)));
    figure.set_ink(BrushStyle::Value(Color::WHITE.into()));
    assert_eq!(
        drawn(&root),
        Some((40.0, 40.0, Brush::Solid(Color::WHITE), FillRule::NonZero))
    );
}
