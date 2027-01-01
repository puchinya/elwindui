//! Issue #468: an `if let`/`match` arm shows its value wherever it stands, an attribute takes any
//! Rust expression whose inputs are known, and the expression body of a handler reads owner paths.
#![cfg(feature = "backend-appkit")]
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use std::cell::RefCell;
use std::rc::Rc;

use elwindui::component;
use elwindui::core::environment::EnvironmentContext;
use elwindui::core::reactive::ObservableExt;
use elwindui::core::ui::{ControlTemplate, ControlTemplateContext, UIElementExt, ViewBuildContext};
use elwindui::ui::TextBlock;

#[elwindui::viewmodel]
mod models {
    pub struct Model {
        #[observable(default = 1)]
        count: i32,
        #[observable(default = "N".to_string())]
        name: String,
    }
}

#[elwindui::dsl_enum]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    View,
    Edit,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Doc {
    Empty,
    Text(String),
}

#[elwindui::environment_key(name = lvl, value = i32, default = 0)]
struct Level;

fn texts(element: &Rc<dyn UIElementExt>) -> Vec<String> {
    if let Some(text) = element.as_any().downcast_ref::<TextBlock>() {
        return vec![text.text.borrow().to_string()];
    }
    element.visual_children().iter().flat_map(texts).collect()
}

fn shown(view: &impl UIElementExt) -> Vec<String> {
    view.visual_children().iter().flat_map(texts).collect()
}

// --- A: the values of an arm ---------------------------------------------------------------------

#[component(inherits VerticalLayout)]
struct ArmOrders {
    #[prop(default = Some("q".to_string()))]
    d: Option<String>,
    #[prop(default = Doc::Text("q".to_string()))]
    doc: Doc,
    #[prop(default = true)]
    inner: bool,
    #[prop(default = vec![1, 2])]
    rows: Vec<i32>,
    body: view! {
        TextBlock { text: "a" }
        if let Some(k) = d { TextBlock { text: k } TextBlock { text: format!("{k}!") } }
        TextBlock { text: "b" }
        match doc {
            Doc::Text(t) => {
                TextBlock { text: "0" }
                TextBlock { text: t }
                TextBlock { text: format!("{t}!") }
                TextBlock { text: t }
                TextBlock { text: format!("{t}?") }
            }
            Doc::Empty => { TextBlock { text: "empty" } }
        }
        TextBlock { text: "c" }
        if let Some(other) = d {
            TextBlock { text: format!("{other}1") }
            if inner { TextBlock { text: other } TextBlock { text: format!("{other}2") } }
            TextBlock { text: other }
            for row in rows { TextBlock { text: format!("{row}") } }
            TextBlock { text: format!("{other}3") }
        }
        TextBlock { text: "d" }
    },
}

#[component]
impl ArmOrders {}

#[test]
fn an_arm_shows_its_value_in_every_order_of_its_elements() {
    let view = ArmOrders::new();
    let expected = |d: Option<&str>, doc: Option<&str>, inner: bool, rows: &[i32]| {
        let mut all = vec!["a".to_string()];
        all.extend(d.iter().flat_map(|k| [k.to_string(), format!("{k}!")]));
        all.push("b".to_string());
        match doc {
            Some(t) => {
                all.extend(["0", t, &format!("{t}!"), t, &format!("{t}?")].map(String::from))
            }
            None => all.push("empty".to_string()),
        }
        all.push("c".to_string());
        if let Some(k) = d {
            all.push(format!("{k}1"));
            if inner {
                all.extend([k.to_string(), format!("{k}2")]);
            }
            all.push(k.to_string());
            all.extend(rows.iter().map(i32::to_string));
            all.push(format!("{k}3"));
        }
        all.push("d".to_string());
        all
    };
    let mut rows = vec![1, 2];
    assert_eq!(shown(&*view), expected(Some("q"), Some("q"), true, &rows));
    view.set_d(Some("w".to_string()));
    view.set_doc(Doc::Text("w".to_string()));
    assert_eq!(shown(&*view), expected(Some("w"), Some("w"), true, &rows));
    view.set_inner(false);
    rows = vec![3];
    view.set_rows(rows.clone());
    view.set_d(Some("e".to_string()));
    assert_eq!(shown(&*view), expected(Some("e"), Some("w"), false, &rows));
    view.set_d(None);
    view.set_doc(Doc::Empty);
    assert_eq!(shown(&*view), expected(None, None, false, &rows));
    view.set_inner(true);
    view.set_doc(Doc::Text("r".to_string()));
    view.set_d(Some("r".to_string()));
    assert_eq!(shown(&*view), expected(Some("r"), Some("r"), true, &rows));
}

// --- B: attribute values -------------------------------------------------------------------------

#[component(inherits VerticalLayout)]
struct Scoped {
    #[environment(lvl)]
    level: i32,
    body: view! { TextBlock { text: format!("level {level}") } },
}

#[component]
impl Scoped {}

#[component(inherits VerticalLayout)]
struct ScopedArms {
    #[prop(default = 1)]
    level: i32,
    #[prop(default = Some("q".to_string()))]
    d: Option<String>,
    #[prop(default = Doc::Text("q".to_string()))]
    doc: Doc,
    #[prop(default = true)]
    b: bool,
    #[prop(default = vec![1, 2])]
    rows: Vec<i32>,
    body: view! {
        if let Some(k) = d {
            EnvironmentScope { lvl: level TextBlock { text: k } TextBlock { text: format!("{k}!") } }
        }
        TextBlock { text: "|" }
        if let Some(a) = d {
            EnvironmentScope {
                lvl: level
                if b { Scoped {} }
                TextBlock { text: a }
            }
            TextBlock { text: format!("{a}!") }
        }
        TextBlock { text: "|" }
        match doc {
            Doc::Text(t) => {
                TextBlock { text: format!("{t}1") }
                EnvironmentScope {
                    lvl: level + 1
                    TextBlock { text: t }
                    for row in rows { TextBlock { text: format!("{row}") } }
                    EnvironmentScope { lvl: level + 2 if b { TextBlock { text: t } } Scoped {} }
                    Scoped {}
                }
                TextBlock { text: t }
            }
            Doc::Empty => { EnvironmentScope { lvl: 9, Scoped {} } }
        }
        TextBlock { text: "|" }
    },
}

#[component]
impl ScopedArms {}

/// What stands in an `EnvironmentScope` of an arm belongs to the arm.
#[test]
fn an_arm_shows_its_value_in_an_environment_scope() {
    let view = ScopedArms::new();
    let expected = |d: Option<&str>, t: Option<&str>, b: bool, level: i32, rows: &[i32]| {
        let scoped = |level: i32| format!("level {level}");
        let mut all = Vec::new();
        all.extend(d.iter().flat_map(|k| [k.to_string(), format!("{k}!")]));
        all.push("|".to_string());
        if let Some(a) = d {
            all.extend(b.then(|| scoped(level)));
            all.extend([a.to_string(), format!("{a}!")]);
        }
        all.push("|".to_string());
        if let Some(t) = t {
            all.extend([format!("{t}1"), t.to_string()]);
            all.extend(rows.iter().map(i32::to_string));
            all.extend(b.then(|| t.to_string()));
            all.extend([scoped(level + 2), scoped(level + 1), t.to_string()]);
        } else {
            all.push(scoped(9));
        }
        all.push("|".to_string());
        all
    };
    assert_eq!(
        shown(&*view),
        expected(Some("q"), Some("q"), true, 1, &[1, 2])
    );
    view.set_d(Some("w".to_string()));
    view.set_doc(Doc::Text("w".to_string()));
    assert_eq!(
        shown(&*view),
        expected(Some("w"), Some("w"), true, 1, &[1, 2])
    );
    view.set_b(false);
    view.set_level(5);
    view.set_rows(vec![3]);
    assert_eq!(
        shown(&*view),
        expected(Some("w"), Some("w"), false, 5, &[3])
    );
    view.set_d(None);
    view.set_doc(Doc::Empty);
    assert_eq!(shown(&*view), expected(None, None, false, 5, &[3]));
    view.set_b(true);
    view.set_d(Some("e".to_string()));
    view.set_doc(Doc::Text("e".to_string()));
    assert_eq!(shown(&*view), expected(Some("e"), Some("e"), true, 5, &[3]));
}

/// Shows the number it is given.
#[component(inherits VerticalLayout)]
struct Gap {
    #[prop(default = 0.0)]
    amount: f32,
    body: view! { TextBlock { text: format!("{amount}") } },
}

#[component]
impl Gap {}

#[component(inherits VerticalLayout)]
struct Values {
    #[bindable]
    vm: Rc<Model>,
    #[prop(default = 3.0)]
    gap: f32,
    #[prop(default = 1)]
    n: i32,
    #[prop(default = true)]
    b: bool,
    #[prop(default = "s".to_string())]
    s: String,
    #[prop(default = Mode::View)]
    mode: Mode,
    body: view! {
        Gap { amount: gap * 2.0 }
        Gap { amount: 2.0 * gap }
        Gap { amount: vm.count as f32 * 2.0 }
        Gap { amount: -gap }
        Gap { amount: (gap * 2.0) }
        Gap { amount: n as f32 }
        VerticalLayout { opacity: gap / 10.0 TextBlock { text: "child" } }
        TextBlock { text: if b { "y" } else { "z" } hit_test_visible: n > 0 }
        TextBlock { text: match n { 1 => "one", _ => "many" }, hit_test_visible: !b }
        TextBlock { text: s + "!", hit_test_visible: b && vm.count > 1 }
        TextBlock { text: once!(if b { "first" } else { "later" }) }
        TextBlock { text: match mode { Mode::View => vm.name, Mode::Edit => format!("{n}") } }
        Grid { TextBlock { text: "cell", Grid::row: n + 1 } }
        EnvironmentScope { lvl: n + 1, Scoped {} }
    },
}

#[component]
impl Values {}

#[test]
fn an_attribute_takes_an_expression_and_follows_its_inputs() {
    let model = Model::new();
    let view = Values::new(model.clone());
    let hit = || -> Vec<bool> {
        let children = view.visual_children();
        children[7..10]
            .iter()
            .map(|text| text.hit_test_visible())
            .collect()
    };
    let row = || {
        let grid = view.visual_children()[12].clone();
        grid.visual_children()[0]
            .as_ui_element()
            .get_attached("Grid", "row", 0i32)
    };
    let opacity = || view.visual_children()[6].opacity();
    let numbers = ["6", "6", "2", "-3", "6", "1"];
    assert_eq!(shown(&*view)[..6], numbers);
    assert_eq!(
        (hit(), row(), opacity()),
        (vec![true, false, false], 2, 0.3)
    );
    let all = ["child", "y", "one", "s!", "first", "N", "cell", "level 2"];
    assert_eq!(shown(&*view)[6..], all);

    view.set_gap(4.0);
    view.set_n(0);
    view.set_b(false);
    view.set_s("t".to_string());
    model.set_count(5);
    model.set_name("M".to_string());
    assert_eq!(shown(&*view)[..6], ["8", "8", "10", "-4", "8", "0"]);
    assert_eq!(
        (hit(), row(), opacity()),
        (vec![false, true, false], 1, 0.4)
    );
    let all = ["child", "z", "many", "t!", "first", "M", "cell", "level 1"];
    assert_eq!(shown(&*view)[6..], all);
    view.set_mode(Mode::Edit);
    view.set_b(true);
    assert_eq!(shown(&*view)[11], "0");
    assert_eq!(hit(), [false, false, true]);
}

#[component(inherits Control)]
struct Host {
    #[prop(default = 2)]
    n: i32,
    #[prop(default = true)]
    b: bool,
    template: template_view!(|host: Self| { VerticalLayout {} }),
}

#[component]
impl Host {}

#[test]
fn a_standalone_template_takes_the_same_expressions() {
    let items = vec![1, 2];
    let template: ControlTemplate<Host> = elwindui::template_view!(|control: Host| {
        VerticalLayout {
            opacity: control.n as f32 / 10.0
            TextBlock { text: if control.b { "y" } else { "z" }, hit_test_visible: control.n > 2 }
            TextBlock { text: match control.n { 2 => "two", _ => "other" } }
            TextBlock { text: items[1].to_string(), hit_test_visible: !control.b }
        }
    });
    let control = Host::new();
    let root = template.__build(ControlTemplateContext {
        control: control.clone(),
        environment: EnvironmentContext::root(),
    });
    let state = || {
        let children = root.visual_children();
        let hit = [0, 2].map(|index: usize| children[index].hit_test_visible());
        (root.opacity(), texts(&root), hit)
    };
    let strings = |all: [&str; 3]| all.map(String::from).to_vec();
    assert_eq!(state(), (0.2, strings(["y", "two", "2"]), [false, false]));
    control.set_n(3);
    control.set_b(false);
    assert_eq!(state(), (0.3, strings(["z", "other", "2"]), [true, true]));
}

// --- B: attached properties ----------------------------------------------------------------------

#[elwindui::viewmodel]
mod place {
    pub struct Place {
        #[observable(default = 0)]
        row: i32,
    }
}

#[elwindui::viewmodel]
mod cells {
    pub struct Slot {
        #[observable(default = 0)]
        row: i32,
        #[observable(default = Place::new())]
        place: Rc<Place>,
    }
}

#[component(inherits Grid)]
struct Board {
    #[bindable]
    vm: Rc<Model>,
    #[prop(default = 1)]
    n: i32,
    #[prop(default = Some(7))]
    extra: Option<i32>,
    #[prop(default = Vec::new())]
    cells: Vec<Rc<Slot>>,
    body: view! {
        TextBlock { text: "owner", Grid::row: vm.count, Grid::column: 3 }
        Gap { Grid::row: if n > 1 { n * 10 } else { 0 } }
        if let Some(at) = extra { TextBlock { text: "arm", Grid::row: at + n } }
        for cell in cells {
            TextBlock { text: "cell", Grid::row: cell.row + 1, Grid::column: n }
            TextBlock { text: "place", Grid::row: cell.place.row, Grid::column: cell.row + n }
        }
    },
}

#[component]
impl Board {}

fn places(grid: &impl UIElementExt) -> Vec<(i32, i32)> {
    let place = |child: &Rc<dyn UIElementExt>| {
        let element = child.as_ui_element();
        (
            element.get_attached("Grid", "row", 0i32),
            element.get_attached("Grid", "column", 0i32),
        )
    };
    grid.visual_children().iter().map(place).collect()
}

#[test]
fn an_attached_property_follows_its_inputs() {
    let model = Model::new();
    let cell = Slot::new();
    let view = Board::new(model.clone());
    view.set_cells(vec![cell.clone()]);
    assert_eq!(places(&*view), [(1, 3), (0, 0), (8, 0), (1, 1), (0, 1)]);
    let before = view.visual_children();
    model.set_count(4);
    view.set_n(2);
    cell.set_row(5);
    cell.place().set_row(6);
    assert_eq!(places(&*view), [(4, 3), (20, 0), (9, 0), (6, 2), (6, 7)]);
    let after = view.visual_children();
    let kept: Vec<bool> = before
        .iter()
        .zip(&after)
        .map(|(old, new)| Rc::ptr_eq(old, new))
        .collect();
    assert_eq!(kept, [true; 5], "no element is built again");
    let place = Place::new();
    cell.set_place(place.clone());
    place.set_row(8);
    view.set_extra(Some(1));
    assert_eq!(places(&*view), [(4, 3), (20, 0), (3, 0), (6, 2), (8, 7)]);
    view.set_extra(None);
    assert_eq!(places(&*view), [(4, 3), (20, 0), (6, 2), (8, 7)]);
}

#[component(inherits VerticalLayout)]
struct HiddenArms {
    #[prop(default = true)]
    on: bool,
    #[prop(default = true)]
    b: bool,
    #[prop(default = vec![1, 2])]
    rows: Vec<i32>,
    #[prop(default = Some(7))]
    d: Option<i32>,
    body: view! {
        if on {
            TextBlock { text: "s" }
            EnvironmentScope { lvl: 1, TextBlock { text: "z" } if b { TextBlock { text: "y" } } }
        }
        TextBlock { text: "E" }
        if on { if b { TextBlock { text: "A" } for row in rows { TextBlock { text: "r" } } } }
        TextBlock { text: "F" }
        if let Some(k) = d {
            EnvironmentScope { lvl: k, VerticalLayout { for row in rows { Scoped {} } } for row in rows { Scoped {} } }
        }
        TextBlock { text: "G" }
        if let Some(j) = d {
            TextBlock { text: format!("{j}") }
            EnvironmentScope { lvl: 2, Scoped {} if b { TextBlock { text: format!("{j}!") } } }
        }
    },
}

#[component]
impl HiddenArms {}

/// What follows a hidden branch stays, whatever the branch held last.
#[test]
fn a_hidden_branch_takes_only_its_own_elements() {
    let view = HiddenArms::new();
    let check = |on: bool, b: bool, rows: usize, d: Option<i32>| {
        let mut all: Vec<String> = Vec::new();
        let mut push = |shown: bool, text: &str| all.extend(shown.then(|| text.to_string()));
        push(on, "s");
        push(on, "z");
        push(on && b, "y");
        push(true, "E");
        push(on && b, "A");
        (0..rows).for_each(|_| push(on && b, "r"));
        push(true, "F");
        let level = format!("level {}", d.unwrap_or_default());
        (0..rows * 2).for_each(|_| push(d.is_some(), &level));
        push(true, "G");
        let value = d.unwrap_or_default().to_string();
        push(d.is_some(), &value);
        push(d.is_some(), "level 2");
        push(d.is_some() && b, &format!("{value}!"));
        view.set_on(on);
        view.set_b(b);
        view.set_rows((0..rows as i32).collect());
        view.set_d(d);
        assert_eq!(shown(&*view), all, "{on} {b} {rows} {d:?}");
    };
    for d in [Some(7), None, Some(8)] {
        for (on, b) in [
            (true, true),
            (false, true),
            (true, false),
            (false, false),
            (true, true),
        ] {
            for rows in [2, 0, 1] {
                check(on, b, rows, d);
            }
        }
    }
}

/// The same in a template, and in a branch of a row.
#[test]
fn a_scope_in_a_branch_of_a_template_or_a_row_keeps_its_order() {
    let template: ControlTemplate<Host> = elwindui::template_view!(|control: Host| {
        VerticalLayout {
            if control.n > 0 {
                TextBlock { text: "a" }
                EnvironmentScope {
                    lvl: control.n
                    Scoped {}
                    if control.b { TextBlock { text: format!("b{}", control.n) } }
                    Scoped {}
                }
                TextBlock { text: format!("c{}", control.n) }
                if control.b { EnvironmentScope { lvl: 9, Scoped {} if control.b { Scoped {} } } }
            }
            TextBlock { text: "e" }
            for i in vec![1, 2] {
                if control.n > i {
                    EnvironmentScope {
                        lvl: control.n + i
                        TextBlock { text: format!("r{i}") }
                        if control.b { Scoped {} }
                        TextBlock { text: format!("s{}", control.n) }
                    }
                    TextBlock { text: "t" }
                }
            }
        }
    });
    let control = Host::new();
    let root = template.__build(ControlTemplateContext {
        control: control.clone(),
        environment: EnvironmentContext::root(),
    });
    let expected = |n: i32, b: bool| {
        let mut all = Vec::new();
        if n > 0 {
            all.extend(["a".to_string(), format!("level {n}")]);
            all.extend(b.then(|| format!("b{n}")));
            all.extend([format!("level {n}"), format!("c{n}")]);
            all.extend(vec!["level 9".to_string(); if b { 2 } else { 0 }]);
        }
        all.push("e".to_string());
        for i in (1..=2).filter(|i| n > *i) {
            all.push(format!("r{i}"));
            all.extend(b.then(|| format!("level {}", n + i)));
            all.extend([format!("s{n}"), "t".to_string()]);
        }
        all
    };
    assert_eq!(texts(&root), expected(2, true));
    for (n, b) in [
        (3, true),
        (3, false),
        (4, false),
        (4, true),
        (0, true),
        (2, false),
    ] {
        control.set_n(n);
        control.set_b(b);
        assert_eq!(texts(&root), expected(n, b), "{n} {b}");
    }
}

#[test]
fn an_attached_property_of_a_template_follows_the_parent() {
    let template: ControlTemplate<Host> = elwindui::template_view!(|control: Host| {
        Grid {
            TextBlock { text: "a", Grid::row: control.n * 2 }
            for i in vec![1, 2] { TextBlock { text: format!("{i}"), Grid::row: i + control.n } }
        }
    });
    let control = Host::new();
    let root = template.__build(ControlTemplateContext {
        control: control.clone(),
        environment: EnvironmentContext::root(),
    });
    let rows = || -> Vec<i32> {
        let children = root.visual_children();
        children
            .iter()
            .map(|child| child.as_ui_element().get_attached("Grid", "row", 0))
            .collect()
    };
    assert_eq!(rows(), [4, 3, 4]);
    control.set_n(5);
    assert_eq!(rows(), [10, 6, 7]);
}

// --- F: handlers ---------------------------------------------------------------------------------

fn tap(element: &Rc<dyn UIElementExt>) {
    use elwindui::core::input::{KeyModifiers, RoutedEventArgs, TappedEventArgs};
    let args = TappedEventArgs {
        position: elwindui::core::base::Point { x: 0.0, y: 0.0 },
        modifiers: KeyModifiers::default(),
    };
    elwindui::core::ui::dispatch_routed(element, "on_tapped", &args, &RoutedEventArgs::default());
}

thread_local!(static LOG: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) });

fn push(value: i32) {
    LOG.with(|log| log.borrow_mut().push(value));
}

#[component(inherits VerticalLayout)]
struct Handlers {
    #[bindable]
    vm: Rc<Model>,
    #[state(default = 0)]
    n: i32,
    body: view! {
        TextBlock { text: "if", on_tapped: |_| if vm.count > 1 { push(vm.count) } else { push(-1) } }
        TextBlock { text: "match", on_tapped: |_| match vm.count { 1 => push(10), other => push(other) } }
        TextBlock { text: "set", on_tapped: |_| n = vm.count }
        TextBlock { text: "add", on_tapped: |_| n += vm.count }
        TextBlock { text: "call", on_tapped: |_| push(vm.count + 1) }
        TextBlock { text: "method", on_tapped: |_| vm.set_count(vm.count + 1) }
        TextBlock { text: format!("{n}") }
        TextBlock {
            text: "popup",
            context_popup: view! { TextBlock { text: "inside", on_tapped: |_| { n += 1; n *= 2; } } }
        }
    },
}

#[component]
impl Handlers {}

#[test]
fn the_expression_body_of_a_handler_reads_owner_paths() {
    let model = Model::new();
    let view = Handlers::new(model.clone());
    let children = view.visual_children();
    let tap_all = || {
        children[..5].iter().for_each(tap);
        LOG.with(|log| std::mem::take(&mut *log.borrow_mut()))
    };
    assert_eq!(tap_all(), [-1, 10, 2]);
    assert_eq!(shown(&*view)[6], "2");
    tap(&children[5]);
    assert_eq!(model.count(), 2);
    assert_eq!(tap_all(), [2, 2, 3]);
    assert_eq!(shown(&*view)[6], "4");
}

/// `+=` in a handler of a deferred view.
#[test]
fn a_handler_of_a_deferred_view_assigns_with_an_operator() {
    let view = Handlers::new(Model::new());
    let children = view.visual_children();
    let factory = children[7].context_popup().expect("the popup");
    let context = ViewBuildContext {
        owner: Rc::downgrade(&children[7]),
        environment: EnvironmentContext::root(),
    };
    let popup = factory.build(context).expect("the owner is alive");
    let mut inside = popup.clone();
    while !inside.as_any().is::<TextBlock>() {
        inside = inside.visual_children()[0].clone();
    }
    tap(&inside);
    assert_eq!(shown(&*view)[6], "2");
    tap(&inside);
    assert_eq!(shown(&*view)[6], "6");
}

// --- G: a value that is read while it is being set -----------------------------------------------

#[test]
fn a_stored_value_may_be_read_while_its_change_is_notified() {
    let view = ArmOrders::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let _subscription = view.subscribe_property_changed({
        let (view, seen) = (Rc::downgrade(&view), seen.clone());
        move |_| {
            let view = view.upgrade().expect("the view");
            let doc = view.doc();
            // Set again from inside: the value must not be borrowed here either.
            if doc == Doc::Empty {
                view.set_doc(Doc::Text("again".to_string()));
            }
            seen.borrow_mut().push(doc);
        }
    });
    view.set_doc(Doc::Empty);
    assert_eq!(view.doc(), Doc::Text("again".to_string()));
    assert!(seen.borrow().contains(&Doc::Empty));
    assert_eq!(shown(&*view)[4], "0");
}

#[component(inherits VerticalLayout)]
struct RawStrings {
    #[prop(default = 1)]
    level: i32,
    body: view! {
        TextBlock { text: r#"a "quoted { text"#, opacity: 0.5 }
        TextBlock { text: r##"a"#b"## }
        TextBlock { text: format!(r##"{} "# }}"##, level) }
        if level > 1 && r#"""# != "a" { TextBlock { text: r"\" } }
        TextBlock { text: "last" }
    },
}

#[component]
impl RawStrings {}

#[test]
fn a_raw_string_may_hold_any_quotes() {
    let view = RawStrings::new();
    assert_eq!(
        shown(&*view),
        [r#"a "quoted { text"#, r##"a"#b"##, r##"1 "# }"##, "last"]
    );
    view.set_level(2);
    assert_eq!(
        shown(&*view),
        [
            r#"a "quoted { text"#,
            r##"a"#b"##,
            r##"2 "# }"##,
            r"\",
            "last"
        ]
    );
}
