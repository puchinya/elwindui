//! Issue #464: a value can be passed and read any number of times, in any order, and an `Option`,
//! a captured value and an arm binding can be passed on wherever the language allows them.
#![cfg(feature = "backend-appkit")]
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use std::rc::Rc;

use elwindui::component;
use elwindui::core::environment::EnvironmentContext;
use elwindui::core::graphics::Brush;
use elwindui::core::theme::{BrushStyle, PrimaryBrushEnvironment};
use elwindui::core::ui::{ControlTemplate, ControlTemplateContext, LayoutExt as _, UIElementExt};
use elwindui::ui::{TextBlock, VerticalLayout};

#[elwindui::viewmodel]
mod docs {
    pub struct Doc {
        #[observable(default = "title".to_string())]
        title: String,
        #[observable(default = false)]
        open: bool,
        #[observable(default = vec![1, 2])]
        lines: Vec<i32>,
    }
}

#[elwindui::viewmodel]
mod models {
    use super::Doc;
    use std::rc::Rc;
    pub struct Model {
        #[observable(default = "init".to_string())]
        label: String,
        #[observable(default = None)]
        selected: Option<Rc<Doc>>,
    }
}

/// The text of every `TextBlock` below `element`, in order.
fn texts(element: &Rc<dyn UIElementExt>) -> Vec<String> {
    if let Some(text) = element.as_any().downcast_ref::<TextBlock>() {
        return vec![text.text.borrow().to_string()];
    }
    element.visual_children().iter().flat_map(texts).collect()
}

fn shown(view: &impl UIElementExt) -> Vec<String> {
    view.visual_children().iter().flat_map(texts).collect()
}

#[component(inherits VerticalLayout)]
struct Labeled {
    #[bindable]
    model: Rc<Model>,
    #[prop(default = "-".to_string())]
    note: String,
    #[prop(default = None)]
    tail: Option<String>,
    body: view! {
        TextBlock { text: format!("{note}/{tail:?}/{}", model.label) }
    },
}

#[component]
impl Labeled {}

#[component(inherits VerticalLayout)]
struct PassThenRead {
    #[bindable]
    model: Rc<Model>,
    body: view! {
        Labeled { model: model, note: format!("n-{}", model.label) }
        Labeled { model: model }
        TextBlock { text: model.label }
    },
}

#[component]
impl PassThenRead {}

/// The composed base takes the value that the view goes on reading.
#[component(inherits crate::Labeled)]
struct RootPassThenRead {
    #[bindable]
    own: Rc<Model>,
    body: view! { model: own note: format!("n-{}", own.label) },
}

#[component]
impl RootPassThenRead {}

#[test]
fn an_input_is_passed_and_read_in_any_order() {
    let model = Model::new();
    let view = PassThenRead::new(model.clone());
    assert_eq!(shown(&*view), ["n-init/None/init", "-/None/init", "init"]);
    model.set_label("x".into());
    assert_eq!(shown(&*view), ["n-x/None/x", "-/None/x", "x"]);

    let model = Model::new();
    let view = RootPassThenRead::new(model.clone());
    assert_eq!(shown(&*view), ["n-init/None/init"]);
    model.set_label("x".into());
    assert_eq!(shown(&*view), ["n-x/None/x"]);
}

#[component(inherits VerticalLayout)]
struct Forwards {
    #[bindable]
    model: Rc<Model>,
    #[prop(default = Some("first".to_string()))]
    mine: Option<String>,
    #[prop(default = vec![1])]
    rows: Vec<i32>,
    body: view! {
        Labeled { model: model, tail: mine }
        for row in rows { Labeled { model: model, tail: mine } }
        Labeled { model: model, tail: "literal" }
        Labeled { model: model, tail: format!("f-{}", model.label) }
        Labeled { model: model, tail: None }
    },
}

#[component]
impl Forwards {}

#[component(inherits crate::Labeled)]
struct RootForwards {
    #[prop(default = Some("first".to_string()))]
    mine: Option<String>,
    body: view! { tail: mine },
}

#[component]
impl RootForwards {}

#[component(inherits Control)]
struct TemplateForwards {
    #[bindable]
    model: Rc<Model>,
    #[prop(default = Some("first".to_string()))]
    mine: Option<String>,
    template: template_view!(|control: Self| {
        VerticalLayout { Labeled { model: control.model, tail: control.mine } }
    }),
}

#[component]
impl TemplateForwards {}

#[test]
fn an_own_optional_string_is_passed_to_an_optional_string_property() {
    let view = Forwards::new(Model::new());
    let rest = [
        "-/Some(\"literal\")/init",
        "-/Some(\"f-init\")/init",
        "-/None/init",
    ];
    let expect = |tail: &str| {
        let mut all = vec![format!("-/{tail}/init"), format!("-/{tail}/init")];
        all.extend(rest.map(str::to_string));
        all
    };
    assert_eq!(shown(&*view), expect("Some(\"first\")"));
    view.set_mine(Some("second".into()));
    assert_eq!(shown(&*view), expect("Some(\"second\")"));
    view.set_mine(None);
    assert_eq!(shown(&*view), expect("None"));

    let view = RootForwards::new(Model::new());
    assert_eq!(shown(&*view), ["-/Some(\"first\")/init"]);
    view.set_mine(None);
    assert_eq!(shown(&*view), ["-/None/init"]);

    let view = TemplateForwards::new(Model::new());
    view.apply_template();
    assert_eq!(shown(&*view), ["-/Some(\"first\")/init"]);
    view.set_mine(None);
    assert_eq!(shown(&*view), ["-/None/init"]);
}

#[component(inherits VerticalLayout)]
struct Listing {
    #[param]
    model: Rc<Model>,
    #[prop(default = vec![])]
    items: Vec<i32>,
    body: view! { TextBlock { text: format!("{items:?}") } },
}

#[component]
impl Listing {}

#[component(inherits Control)]
struct Host {
    template: template_view!(|control: Self| { VerticalLayout {} }),
}

#[component]
impl Host {}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    First,
    Second,
}

#[component(inherits VerticalLayout)]
struct Settings {
    #[prop(default = Some(1))]
    limit: Option<i32>,
    #[prop(default = 0)]
    count: i32,
    #[prop(default = Mode::First)]
    mode: Mode,
    body: view! { TextBlock { text: format!("{limit:?}/{count}/{mode:?}") } },
}

#[component]
impl Settings {}

const COUNT: i32 = 7;
static NAME: &str = "name";

/// A constant, a static, an enum value and `None` are not captured values.
#[test]
fn a_template_uses_the_names_that_it_does_not_capture() {
    let template: ControlTemplate<Host> = elwindui::template_view!(|control: Host| {
        VerticalLayout {
            background: BrushStyle::Primary
            Settings { limit: None, count: COUNT, mode: Mode::Second }
            TextBlock { text: NAME }
        }
    });
    let control = Host::new();
    let root = template.__build(ControlTemplateContext {
        control: control.clone(),
        environment: EnvironmentContext::root(),
    });
    assert_eq!(texts(&root), ["None/7/Second", "name"]);
}

#[test]
fn a_template_is_built_repeatedly_from_the_values_it_captures() {
    let items = vec![1, 2];
    let model = Model::new();
    let brush = BrushStyle::Primary;
    let text = String::from("text");
    let template: ControlTemplate<Host> = elwindui::template_view!(|control: Host| {
        VerticalLayout {
            background: brush
            Listing { model: model, items: items }
            Listing { model: model, items: items }
            TextBlock { text: text }
        }
    });
    let environment = EnvironmentContext::root();
    let fill = |level: u8| Brush::Solid(elwindui::core::graphics::Color::rgb(level, level, level));
    environment.set::<PrimaryBrushEnvironment>(BrushStyle::Value(fill(1)));
    let build = || {
        let control = Host::new();
        let root = template.__build(ControlTemplateContext {
            control: control.clone(),
            environment: environment.clone(),
        });
        (control, root)
    };
    let background = |root: &Rc<dyn UIElementExt>| {
        let layout = root.as_any().downcast_ref::<VerticalLayout>();
        layout.expect("a VerticalLayout").background()
    };
    // A template follows the theme for as long as its control lives.
    let ((_first, first), (_second, second)) = (build(), build());
    for root in [&first, &second] {
        assert_eq!(texts(root), ["[1, 2]", "[1, 2]", "text"]);
        assert_eq!(background(root), Some(fill(1)));
    }
    environment.set::<PrimaryBrushEnvironment>(BrushStyle::Value(fill(2)));
    for root in [&first, &second] {
        assert_eq!(background(root), Some(fill(2)));
    }
}

#[component(inherits Control)]
struct BindingRegions {
    #[bindable]
    model: Rc<Model>,
    template: template_view!(|control: Self| {
        VerticalLayout {
            if let Some(doc) = control.model.selected {
                if doc.open { TextBlock { text: format!("if-{}", doc.title) } }
                VerticalLayout {
                    match doc.open {
                        true => { TextBlock { text: "match" } }
                        false => {}
                    }
                }
                ContentControl {
                    if doc.open { TextBlock { text: "open" } } else { TextBlock { text: "closed" } }
                }
                for line in doc.lines { TextBlock { text: format!("{line}") } }
            }
            match control.model.selected {
                Some(arm) => { if arm.open { TextBlock { text: "arm" } } }
                None => { TextBlock { text: "none" } }
            }
            TextBlock { text: control.model.label }
        }
    }),
}

#[component]
impl BindingRegions {}

#[test]
fn a_region_of_a_template_reads_the_binding_of_the_arm_around_it() {
    let model = Model::new();
    let view = BindingRegions::new(model.clone());
    view.apply_template();
    assert_eq!(shown(&*view), ["none", "init"]);
    let first = Doc::new();
    model.set_selected(Some(first.clone()));
    assert_eq!(shown(&*view), ["closed", "1", "2", "init"]);
    first.set_open(true);
    let open = |title: &str| {
        ["if-", "match", "open", "1", "2", "arm", "init"].map(|text| {
            if text == "if-" {
                format!("if-{title}")
            } else {
                text.into()
            }
        })
    };
    assert_eq!(shown(&*view), open("title"));

    let second = Doc::new();
    second.set_title("other".into());
    second.set_open(true);
    model.set_selected(Some(second.clone()));
    assert_eq!(shown(&*view), open("other"));
    first.set_open(false);
    assert_eq!(shown(&*view), open("other"));
    second.set_open(false);
    assert_eq!(shown(&*view), ["closed", "1", "2", "init"]);
    model.set_selected(None);
    assert_eq!(shown(&*view), ["none", "init"]);
}

/// One input of every kind, for `new!` of what inherits it.
#[component(inherits VerticalLayout)]
struct EveryInput {
    #[bindable]
    model: Rc<Model>,
    #[param]
    mark: Option<i32>,
    #[param]
    name: Option<String>,
    #[param(default = 1)]
    size: i32,
    #[param(default = None)]
    limit: Option<i32>,
    #[prop(default = "-".to_string())]
    note: String,
    #[prop(default = None)]
    tail: Option<String>,
    body: view! {
        TextBlock {
            text: format!("{}/{mark:?}/{name:?}/{size}/{limit:?}/{note}/{tail:?}", model.label)
        }
    },
}

#[component]
impl EveryInput {}

#[component(inherits crate::EveryInput)]
struct EveryInputCard {
    #[param]
    title: String,
    #[prop(default = "sub".to_string())]
    subtitle: String,
    body: view! { note: format!("{title}-{subtitle}") },
}

#[component]
impl EveryInputCard {}

#[component(inherits crate::EveryInputCard)]
struct EveryInputLeaf {
    body: view! { subtitle: "leaf" },
}

#[component]
impl EveryInputLeaf {}

#[test]
fn new_names_the_inputs_a_component_inherits() {
    let fill = Brush::Solid(elwindui::core::graphics::Color::rgb(1, 2, 3));
    let expected = fill.clone();
    let view = elwindui::new!(EveryInputCard(
        model: Model::new(), mark: 3, name: "n", title: "t", background: fill
    ));
    assert_eq!(
        shown(&*view),
        ["init/Some(3)/Some(\"n\")/1/None/t-sub/None"]
    );
    assert_eq!(view.background(), Some(expected));

    // The value given here wins over the one the card sets itself.
    let (mark, tail) = (Some(5), Some("tail".to_string()));
    let view = elwindui::new!(crate::EveryInputLeaf(
        tail: tail, note: "note", limit: mark, size: 2, title: "t",
        name: None, mark: mark, model: Model::new()
    ));
    assert_eq!(
        shown(&*view),
        ["init/Some(5)/None/2/Some(5)/note/Some(\"tail\")"]
    );

    let view = elwindui::new!(EveryInputLeaf(
        model: Model::new(), mark: None, name: Some("n".to_string()), title: "t", limit: Some(9)
    ));
    assert_eq!(
        shown(&*view),
        ["init/None/Some(\"n\")/1/Some(9)/t-leaf/None"]
    );
}

#[test]
fn new_evaluates_each_value_once_and_sets_it_before_the_mount() {
    let calls = std::cell::RefCell::new(Vec::new());
    let given = |name: &'static str| {
        calls.borrow_mut().push(name);
        name.to_string()
    };
    let view = elwindui::new!(EveryInputCard(
        model: Model::new(), mark: 1, name: Some(given("name")), title: given("title"),
        note: given("note"), subtitle: given("subtitle")
    ));
    calls.borrow_mut().sort_unstable();
    assert_eq!(*calls.borrow(), ["name", "note", "subtitle", "title"]);
    assert_eq!(
        shown(&*view),
        ["init/Some(1)/Some(\"name\")/1/None/note/None"]
    );
}

/// A base input of type `Option` is forwarded, set from an own field and set from a literal.
#[component(inherits VerticalLayout)]
struct OptionalInputs {
    #[param]
    text: Option<String>,
    #[param]
    number: Option<i32>,
    body: view! { TextBlock { text: format!("{text:?}/{number:?}") } },
}

#[component]
impl OptionalInputs {}

#[component(inherits crate::OptionalInputs)]
struct OptionalInputsForwarded {
    body: view! {},
}

#[component]
impl OptionalInputsForwarded {}

#[component(inherits crate::OptionalInputs)]
struct OptionalInputsSet {
    #[param]
    own_text: Option<String>,
    #[param]
    own_number: Option<i32>,
    body: view! {
        text: own_text number: own_number
        OptionalInputs { text: own_text, number: own_number }
        OptionalInputs { text: "literal", number: 1 }
    },
}

#[component]
impl OptionalInputsSet {}

#[test]
fn an_optional_constructor_input_reaches_the_base_as_it_is() {
    assert_eq!(
        shown(&*OptionalInputsForwarded::new(None, Some(1))),
        ["None/Some(1)"]
    );
    let view = OptionalInputsSet::new(Some("t".into()), None);
    let literal = "Some(\"literal\")/Some(1)";
    assert_eq!(
        shown(&*view),
        ["Some(\"t\")/None", "Some(\"t\")/None", literal]
    );
}

/// An optional text of a base takes plain text from the root and from a use site.
#[component(inherits crate::OptionalInputs)]
struct OptionalTextBase {
    #[prop(default = None)]
    tail: Option<String>,
    #[param(default = None)]
    fixed: Option<String>,
    body: view! {
        text: "text" number: None
        TextBlock { text: format!("{tail:?}/{fixed:?}") }
    },
}

#[component]
impl OptionalTextBase {}

#[component(inherits crate::OptionalTextBase)]
struct OptionalTextRoot {
    body: view! { tail: "root" fixed: "fixed" },
}

#[component]
impl OptionalTextRoot {}

#[component(inherits VerticalLayout)]
struct OptionalTextUses {
    #[prop(default = None)]
    mine: Option<String>,
    body: view! {
        OptionalTextRoot {}
        OptionalTextRoot { tail: "use" }
        OptionalTextRoot { tail: mine }
        OptionalTextRoot { tail: None }
    },
}

#[component]
impl OptionalTextUses {}

#[test]
fn an_inherited_optional_text_takes_text_and_optional_text() {
    let view = OptionalTextUses::new();
    let tails = |view: &OptionalTextUses| -> Vec<String> {
        let texts = shown(view).into_iter().skip(1).step_by(2);
        texts
            .map(|text| text.replace("/Some(\"fixed\")", ""))
            .collect()
    };
    assert_eq!(
        tails(&view),
        ["Some(\"root\")", "Some(\"use\")", "None", "None"]
    );
    view.set_mine(Some("mine".into()));
    assert_eq!(
        tails(&view),
        ["Some(\"root\")", "Some(\"use\")", "Some(\"mine\")", "None"]
    );
}

static LAZY_TITLE: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| "lazy".to_string());

#[derive(Clone, Copy, PartialEq)]
enum Level {
    Low,
}

impl Level {
    #[allow(clippy::inherent_to_string)]
    fn to_string(self) -> String {
        "low".to_string()
    }
}

#[component(inherits VerticalLayout)]
struct TextLikeValues {
    #[bindable]
    model: Rc<Model>,
    #[prop(default = Level::Low)]
    level: Level,
    body: view! {
        Labeled { model: model, tail: LAZY_TITLE }
        Labeled { model: model, tail: level }
        OptionalTextRoot { tail: LAZY_TITLE }
        OptionalTextRoot { tail: level }
    },
}

#[component]
impl TextLikeValues {}

/// Anything whose `to_string` a method call finds is text, for an own and for an inherited input.
#[test]
fn an_optional_text_takes_what_dereferences_or_converts_to_text() {
    let mut texts = shown(&*TextLikeValues::new(Model::new()));
    texts.retain(|text| text != "Some(\"text\")/None");
    assert_eq!(
        texts,
        [
            "-/Some(\"lazy\")/init",
            "-/Some(\"low\")/init",
            "Some(\"lazy\")/Some(\"fixed\")",
            "Some(\"low\")/Some(\"fixed\")"
        ]
    );
}

#[derive(Clone, Debug, PartialEq)]
struct Info {
    n: i32,
}

static INFO: Info = Info { n: 3 };

#[component(inherits VerticalLayout)]
struct ShowsInfo {
    #[param]
    info: Info,
    #[prop(default = "-".to_string())]
    note: String,
    body: view! { TextBlock { text: format!("{}{note}", info.n) } },
}

#[component]
impl ShowsInfo {}

#[component(inherits crate::ShowsInfo)]
struct ForwardsInfo {
    body: view! { note: format!("/{}", info.n) },
}

#[component]
impl ForwardsInfo {}

#[component(inherits crate::ShowsInfo)]
struct RenamesInfo {
    #[param]
    own: Info,
    body: view! {
        info: own note: format!("/{}", own.n)
        ShowsInfo { info: own }
        ForwardsInfo { info: own }
    },
}

#[component]
impl RenamesInfo {}

/// A type is not taken for a `Copy` one because of its name.
#[test]
fn a_struct_is_passed_and_read_in_any_order() {
    assert_eq!(
        shown(&*RenamesInfo::new(Info { n: 1 })),
        ["1/1", "1-", "1/1"]
    );
}

/// A hand-written component, whose input is a reference to a type that is `Clone`.
#[component(inherits elwindui::core::ui::VerticalLayout)]
#[constructor_inputs(info)]
pub struct KeepsReference {
    info: &'static Info,
}

#[component]
impl KeepsReference {
    fn construct(info: &'static Info) -> Self {
        Self {
            base: VerticalLayout::construct(),
            info,
        }
    }
}

#[component(inherits VerticalLayout)]
struct Calls {
    #[param]
    function: fn(i32) -> i32,
    #[computed(expr = function(2).to_string())]
    result: String,
    body: view! { TextBlock { text: result } },
}

#[component]
impl Calls {}

fn twice(value: i32) -> i32 {
    value * 2
}

fn build(template: &ControlTemplate<Host>) -> (Rc<Host>, Rc<dyn UIElementExt>) {
    let control = Host::new();
    let root = template.__build(ControlTemplateContext {
        control: control.clone(),
        environment: EnvironmentContext::root(),
    });
    (control, root)
}

#[test]
fn a_captured_value_keeps_its_type() {
    let info: &'static Info = &INFO;
    let template: ControlTemplate<Host> = elwindui::template_view!(|control: Host| {
        VerticalLayout {
            crate::KeepsReference { info: info }
            Calls { function: twice }
        }
    });
    for (_control, root) in [build(&template), build(&template)] {
        assert_eq!(texts(&root), ["4"]);
        let children = root.visual_children();
        let kept = children[0].as_any().downcast_ref::<KeepsReference>();
        assert!(std::ptr::eq(kept.unwrap().info, &INFO));
    }
}

#[test]
fn a_captured_value_may_share_its_name_with_a_binding_elsewhere() {
    let model = Model::new();
    let (item, items, doc) = (vec![1], vec![5, 6], "doc".to_string());
    let template: ControlTemplate<Host> = elwindui::template_view!(|control: Host| {
        VerticalLayout {
            Listing { model: model, items: item }
            for item in items { TextBlock { text: format!("{item}") } }
            TextBlock {
                text: doc,
                on_tapped: |doc| { let _ = doc.position; }
            }
        }
    });
    for (_control, root) in [build(&template), build(&template)] {
        assert_eq!(texts(&root), ["[1]", "5", "6", "doc"]);
    }
}

#[test]
fn new_takes_text_for_an_optional_text_of_its_own() {
    let tail = |view: Rc<Labeled>| shown(&*view).remove(0);
    let own = "own".to_string();
    assert_eq!(
        tail(elwindui::new!(Labeled(model: Model::new(), tail: "x"))),
        "-/Some(\"x\")/init"
    );
    assert_eq!(
        tail(elwindui::new!(
            Labeled(model: Model::new(), tail: format!("f-{own}"))
        )),
        "-/Some(\"f-own\")/init"
    );
    // Any other value has the declared type, which may decide what it is.
    assert_eq!(
        tail(elwindui::new!(Labeled(model: Model::new(), tail: own.into()))),
        "-/Some(\"own\")/init"
    );
    assert_eq!(
        tail(elwindui::new!(
            Labeled(model: Model::new(), tail: Default::default())
        )),
        "-/None/init"
    );
    let view = elwindui::new!(OptionalInputs(text: "text", number: None));
    assert_eq!(shown(&*view), ["Some(\"text\")/None"]);
}

pub trait Named {
    fn name(&self) -> String;
}

impl Named for Info {
    fn name(&self) -> String {
        format!("info {}", self.n)
    }
}

fn name_of(named: Option<Rc<dyn Named>>) -> String {
    format!("{:?}", named.map(|named| named.name()))
}

#[component(inherits VerticalLayout)]
struct OptionalKinds {
    #[param]
    id: String,
    #[param(default = None)]
    text: Option<String>,
    #[param(default = None)]
    list: Option<Vec<i32>>,
    #[param(default = None)]
    named: Option<Rc<dyn Named>>,
    #[param(default = None)]
    number: Option<i64>,
    #[computed(expr = name_of(named.clone()))]
    name: String,
    body: view! {
        TextBlock {
            text: format!("{id} {text:?} {list:?} {name} {number:?}")
        }
    },
}

#[component]
impl OptionalKinds {}

/// Hand-written, so `new!` sets what it inherits through the class chain.
#[component(inherits crate::OptionalKinds)]
#[constructor_inputs(id)]
pub struct HandWrittenKinds {}

#[component]
impl HandWrittenKinds {
    fn construct(id: String) -> Self {
        Self {
            base: OptionalKinds::construct(id),
        }
    }
}

#[component(inherits crate::OptionalKinds)]
struct GeneratedKinds {
    body: view! {},
}

#[component]
impl GeneratedKinds {}

#[test]
fn an_inherited_optional_input_takes_a_plain_value_and_an_option() {
    let (text, list, number) = ("s", [1, 2], 4);
    let named = Rc::new(Info { n: 7 });
    // What is hand-written builds its own content, so the values are read directly.
    let inputs = |view: &HandWrittenKinds| {
        let (text, list) = (view.text(), view.list());
        format!(
            "{text:?} {list:?} {} {:?}",
            name_of(view.named()),
            view.number()
        )
    };
    let plain = "Some(\"s\") Some([1, 2]) Some(\"info 7\") Some(4)";
    let view = elwindui::new!(HandWrittenKinds(
        id: "i", text: text, list: list, named: named, number: number
    ));
    assert_eq!(inputs(&view), plain);

    let text = Some("s".to_string());
    let list = Some(vec![1, 2]);
    let named: Option<Rc<dyn Named>> = Some(Rc::new(Info { n: 7 }));
    let number = Some(4);
    let view = elwindui::new!(HandWrittenKinds(
        id: "i", text: text.clone(), list: list.clone(), named: named, number: number
    ));
    assert_eq!(inputs(&view), plain);

    let view = elwindui::new!(HandWrittenKinds(id: "i", text: LAZY_TITLE, number: None));
    assert_eq!(inputs(&view), "Some(\"lazy\") None None None");

    let (as_str, items) = ("s", [1, 2]);
    let view = elwindui::new!(GeneratedKinds(id: "i", text: as_str, list: items, number: 4));
    assert_eq!(shown(&*view), ["i Some(\"s\") Some([1, 2]) None Some(4)"]);
    let view = elwindui::new!(GeneratedKinds(id: "i", text: text, list: list, number: number));
    assert_eq!(shown(&*view), ["i Some(\"s\") Some([1, 2]) None Some(4)"]);
}

#[component(inherits VerticalLayout)]
struct VariantArms {
    #[bindable]
    model: Rc<Model>,
    body: view! {
        TextBlock {
            text: format!("{shown}", shown = model.label),
            on_tapped: |_| {
                model.set_selected(None);
                let names = ["a", "b"];
                assert!(names.iter().all(|shown| !shown.is_empty()));
            }
        }
        Labeled { model: model, tail: None }
        match model.selected {
            Some(shown) => { TextBlock { text: shown.title } }
            None => { TextBlock { text: "none" } }
        }
    },
}

#[component]
impl VariantArms {}

/// `None` is no binding, and neither is a name that belongs to a macro's own argument.
#[test]
fn a_name_that_is_no_read_of_the_binding_is_accepted_beside_the_arm() {
    let model = Model::new();
    let view = VariantArms::new(model.clone());
    assert_eq!(shown(&*view), ["init", "-/None/init", "none"]);
    model.set_selected(Some(Doc::new()));
    assert_eq!(shown(&*view), ["init", "-/None/init", "title"]);
}

#[test]
fn a_row_and_a_condition_of_a_template_read_a_captured_value() {
    let (items, label) = (vec![1, 2], "L".to_string());
    let given = Some("given".to_string());
    let template: ControlTemplate<Host> = elwindui::template_view!(|control: Host| {
        VerticalLayout {
            for item in items { TextBlock { text: format!("{item}{label}") } }
            if matches!(given, Some(_)) { TextBlock { text: label } }
        }
    });
    for (_control, root) in [build(&template), build(&template)] {
        assert_eq!(texts(&root), ["1L", "2L", "L"]);
    }
}

/// Only a value that the input itself gives a type is taken as the plain one.
#[test]
fn an_inherited_optional_input_takes_an_expression_with_a_closure_or_an_undecided_type() {
    let (some, list, flag, small) = (Some(3_i64), Some(vec![1]), true, 4_i32);
    let view = elwindui::new!(GeneratedKinds(
        id: "i",
        number: some.map(|n| n + 1),
        list: list.clone().map(|list| list)
    ));
    assert_eq!(shown(&*view), ["i None Some([1]) None Some(4)"]);
    let view = elwindui::new!(HandWrittenKinds(id: "i", number: flag.then(|| 4)));
    assert_eq!(view.number(), Some(4));
    let view = elwindui::new!(GeneratedKinds(
        id: "i",
        number: if flag { [1, 4].into_iter().filter(|n| *n > 1).max() } else { None }
    ));
    assert_eq!(view.number(), Some(4));

    let view = elwindui::new!(HandWrittenKinds(id: "i", number: small.into()));
    assert_eq!(view.number(), Some(4));
    let view = elwindui::new!(GeneratedKinds(id: "i", number: "4".parse().unwrap()));
    assert_eq!(view.number(), Some(4));
    let view = elwindui::new!(HandWrittenKinds(id: "i", number: [1_i64, 3].iter().sum()));
    assert_eq!(view.number(), Some(4));
}

fn tap(element: &Rc<dyn UIElementExt>) {
    use elwindui::core::input::{KeyModifiers, RoutedEventArgs, TappedEventArgs};
    let args = TappedEventArgs {
        position: elwindui::core::base::Point { x: 0.0, y: 0.0 },
        modifiers: KeyModifiers::default(),
    };
    elwindui::core::ui::dispatch_routed(element, "on_tapped", &args, &RoutedEventArgs::default());
}

/// Each handler has its own copy of a captured value, in a row too.
#[test]
fn handlers_and_elements_of_a_template_read_the_same_captured_value() {
    let log = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let seen = Rc::clone(&log);
    let (name, items) = ("N".to_string(), vec![1, 2]);
    let template: ControlTemplate<Host> = elwindui::template_view!(|control: Host| {
        VerticalLayout {
            TextBlock {
                text: "a",
                on_tapped: |_| {
                    log.borrow_mut().push(format!("a{name}"));
                }
            }
            TextBlock { text: name, on_tapped: |_| { log.borrow_mut().push(format!("b{name}")); } }
            for item in items {
                TextBlock {
                    text: format!("{item}{name}"),
                    on_tapped: |_| { log.borrow_mut().push(format!("{item}{name}")); }
                }
            }
        }
    });
    for (_control, root) in [build(&template), build(&template)] {
        assert_eq!(texts(&root), ["a", "N", "1N", "2N"]);
        root.visual_children().iter().for_each(tap);
        assert_eq!(seen.take(), ["aN", "bN", "1N", "2N"]);
    }
}

/// The only handler of the template is in a row, and nothing else needs the refresh.
#[test]
fn a_row_of_a_template_may_hold_its_only_handler() {
    let items = vec![1, 2];
    let template: ControlTemplate<Host> = elwindui::template_view!(|control: Host| {
        VerticalLayout {
            for item in items { TextBlock { text: format!("{item}"), on_tapped: |_| {} } }
        }
    });
    let (_control, root) = build(&template);
    assert_eq!(texts(&root), ["1", "2"]);
    root.visual_children().iter().for_each(tap);
}

#[test]
fn a_lifecycle_hook_of_a_template_reads_a_captured_value_beside_its_elements() {
    let name = "N".to_string();
    let log = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let seen = Rc::clone(&log);
    let template: ControlTemplate<Host> = elwindui::template_view!(|control: Host| {
        on_mount { log.borrow_mut().push(format!("mount {name}")); }
        on_unmount { log.borrow_mut().push(format!("unmount {name}")); }
        VerticalLayout {
            TextBlock { text: name, on_tapped: |_| { log.borrow_mut().push(name.clone()); } }
        }
    });
    let (_control, root) = build(&template);
    assert_eq!(texts(&root), ["N"]);
    tap(&root.visual_children()[0]);
    assert_eq!(seen.take(), ["N"]);
}

fn number_of(info: &'static Info) -> i32 {
    info.n
}

struct NotClone {
    n: i32,
}

/// A captured reference stays one in a handler and a hook, and a macro that only borrows asks for
/// no `Clone`.
#[test]
fn a_handler_and_a_hook_of_a_template_keep_the_type_of_a_captured_value() {
    let log = Rc::new(std::cell::RefCell::new(Vec::<i32>::new()));
    let seen = Rc::clone(&log);
    let info: &'static Info = &INFO;
    let plain = NotClone { n: 5 };
    let template: ControlTemplate<Host> = elwindui::template_view!(|control: Host| {
        on_mount { log.borrow_mut().push(number_of(info)); assert_eq!(number_of(info), 3); }
        VerticalLayout {
            TextBlock {
                text: "a",
                on_tapped: |_| {
                    assert_eq!(number_of(info), 3);
                    assert_eq!(plain.n, 5);
                    log.borrow_mut().push(number_of(info));
                }
            }
        }
    });
    let (_control, root) = build(&template);
    tap(&root.visual_children()[0]);
    assert_eq!(seen.take(), [3]);
}

struct Shop {
    left: Option<i64>,
}

impl Shop {
    fn product(&self) -> Option<i64> {
        self.left
    }
}

fn compute(step: impl Fn(i64) -> i64) -> Option<i64> {
    Some(step(3))
}

/// The author's own method or function gives its value a type, whatever it is called.
#[test]
fn an_inherited_optional_input_takes_an_option_from_a_method_of_any_name() {
    let shop = Shop { left: Some(4) };
    let view = elwindui::new!(GeneratedKinds(id: "i", number: shop.product()));
    assert_eq!(view.number(), Some(4));
    let view = elwindui::new!(HandWrittenKinds(id: "i", number: compute(|n| n + 1)));
    assert_eq!(view.number(), Some(4));
}

/// The copies that a branch, a row and an element make keep the type too.
#[test]
fn a_captured_reference_stays_one_in_a_branch_and_a_row() {
    let log = Rc::new(std::cell::RefCell::new(Vec::<i32>::new()));
    let seen = Rc::clone(&log);
    let info: &'static Info = &INFO;
    let plain = NotClone { n: 5 };
    let (shown, items, five) = (true, vec![1, 2], matches!(plain, NotClone { n: 5 }));
    let template: ControlTemplate<Host> = elwindui::template_view!(|control: Host| {
        VerticalLayout {
            TextBlock { text: number_of(info).to_string() }
            if shown {
                TextBlock { text: "a", on_tapped: |_| { log.borrow_mut().push(number_of(info)); } }
            }
            for item in items {
                TextBlock {
                    text: format!("{item}"),
                    on_tapped: |_| { log.borrow_mut().push(item + number_of(info)); }
                }
            }
            if five { TextBlock { text: "five" } }
        }
    });
    let (_control, root) = build(&template);
    assert_eq!(texts(&root), ["3", "a", "1", "2", "five"]);
    root.visual_children().iter().for_each(tap);
    assert_eq!(seen.take(), [3, 4, 5]);
}

impl Shop {
    fn shop(&self) -> &Shop {
        self
    }
}

#[test]
fn an_inherited_optional_input_tells_an_undecided_type_from_a_method_of_the_author() {
    let (own, flag, small, text) = (Shop { left: Some(4) }, true, 4_i32, "4");
    let view = elwindui::new!(GeneratedKinds(id: "i", number: own.shop().product()));
    assert_eq!(view.number(), Some(4));
    let view = elwindui::new!(HandWrittenKinds(id: "i", number: [&own][0].product()));
    assert_eq!(view.number(), Some(4));

    let view = elwindui::new!(HandWrittenKinds(id: "i", number: text.parse().ok().unwrap()));
    assert_eq!(view.number(), Some(4));
    let view = elwindui::new!(GeneratedKinds(id: "i", number: { [1_i64, 3].iter().sum() }));
    assert_eq!(view.number(), Some(4));
    let view = elwindui::new!(HandWrittenKinds(id: "i", number: (1..4).map(i64::from).sum()));
    assert_eq!(view.number(), Some(6));
    let held = [1_i64, 3].into_iter();
    let view = elwindui::new!(HandWrittenKinds(id: "i", number: held.clone().sum()));
    assert_eq!(view.number(), Some(4));
    let view = elwindui::new!(HandWrittenKinds(id: "i", number: From::from(small)));
    assert_eq!(view.number(), Some(4));
    let view = elwindui::new!(GeneratedKinds(
        id: "i",
        number: if flag { small.into() } else { 5 }
    ));
    assert_eq!(view.number(), Some(4));
    let (low, high) = (
        std::collections::BTreeSet::from([1_i64, 2, 3]),
        std::collections::BTreeSet::from([2_i64]),
    );
    let view = elwindui::new!(HandWrittenKinds(id: "i", number: low.difference(&high).sum()));
    assert_eq!(view.number(), Some(4));
    let view = elwindui::new!(GeneratedKinds(id: "i", number: low.range(3..).sum()));
    assert_eq!(view.number(), Some(3));
    // A branch without a value decides nothing.
    let view = elwindui::new!(HandWrittenKinds(
        id: "i",
        number: if flag { low.iter().sum() } else { panic!("no") }
    ));
    assert_eq!(view.number(), Some(6));
    let view = elwindui::new!(GeneratedKinds(
        id: "i",
        number: match flag { true => { let add = 1; low.iter().map(|n| n + add).sum() } _ => unreachable!() }
    ));
    assert_eq!(view.number(), Some(9));
    // A branch with a type of its own decides.
    let view = elwindui::new!(HandWrittenKinds(
        id: "i",
        number: if flag { own.left } else { None.into() }
    ));
    assert_eq!(view.number(), Some(4));
}
