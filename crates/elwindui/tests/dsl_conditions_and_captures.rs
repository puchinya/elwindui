//! Issue #466: an `if` takes any condition whose inputs are known, an expression is never cut where
//! the token printer wraps a line, a macro reads the template parent and owner paths, a template
//! reads the fields of a captured value, and `new!` takes `x.into()` for text.
#![cfg(feature = "backend-appkit")]
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use std::cell::RefCell;
use std::rc::Rc;

use elwindui::component;
use elwindui::core::environment::EnvironmentContext;
use elwindui::core::ui::{ControlTemplate, ControlTemplateContext, UIElementExt};
use elwindui::ui::TextBlock;
use elwindui_external_component_fixture as external;

#[elwindui::viewmodel]
mod models {
    pub struct Model {
        #[observable(default = 1)]
        count: i32,
        #[observable(default = "N".to_string())]
        name: String,
        #[observable(default = false)]
        busy: bool,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    View,
    Edit,
}

fn texts(element: &Rc<dyn UIElementExt>) -> Vec<String> {
    if let Some(text) = element.as_any().downcast_ref::<TextBlock>() {
        return vec![text.text.borrow().to_string()];
    }
    element.visual_children().iter().flat_map(texts).collect()
}

fn shown(view: &impl UIElementExt) -> Vec<String> {
    view.visual_children().iter().flat_map(texts).collect()
}

fn tap(element: &Rc<dyn UIElementExt>) {
    use elwindui::core::input::{KeyModifiers, RoutedEventArgs, TappedEventArgs};
    let args = TappedEventArgs {
        position: elwindui::core::base::Point { x: 0.0, y: 0.0 },
        modifiers: KeyModifiers::default(),
    };
    elwindui::core::ui::dispatch_routed(element, "on_tapped", &args, &RoutedEventArgs::default());
}

thread_local!(static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) });

fn logged() -> Vec<String> {
    LOG.with(|log| std::mem::take(&mut *log.borrow_mut()))
}

/// An opaque macro in statement and in expression position.
macro_rules! log {
    ($($value:expr),+) => {{ $(LOG.with(|log| log.borrow_mut().push($value.to_string()));)+ }};
}

// --- D: conditions -------------------------------------------------------------------------------

macro_rules! condition_test {
    ($test:ident, $component:ident, { $($condition:tt)+ }, |$view:ident, $model:ident| $change:block) => {
        #[component(inherits VerticalLayout)]
        struct $component {
            #[bindable]
            vm: Rc<Model>,
            #[prop(default = 1)]
            n: i32,
            #[prop(default = true)]
            on: bool,
            #[prop(default = false)]
            off: bool,
            #[prop(default = Mode::Edit)]
            mode: Mode,
            #[prop(default = "N".to_string())]
            label: String,
            body: view! {
                if $($condition)+ {
                    TextBlock { text: "yes" }
                } else {
                    TextBlock { text: "no" }
                }
            },
        }

        #[component]
        impl $component {}

        #[test]
        fn $test() {
            let $model = Model::new();
            let $view = $component::new($model.clone());
            assert_eq!(shown(&*$view), ["yes"]);
            $change
            assert_eq!(shown(&*$view), ["no"]);
        }
    };
}

condition_test!(greater, Greater, { n > 0 }, |view, model| { view.set_n(0) });
condition_test!(equal, Equal, { n == 1 }, |view, model| { view.set_n(0) });
condition_test!(arithmetic, Arithmetic, { n * 2 - 1 <= 1 }, |view, model| {
    view.set_n(2)
});
condition_test!(not, Not, { !off }, |view, model| { view.set_off(true) });
condition_test!(and_left, AndLeft, { on && !off }, |view, model| {
    view.set_on(false)
});
condition_test!(and_right, AndRight, { on && !off }, |view, model| {
    view.set_off(true)
});
condition_test!(or, Or, { off || n != 0 }, |view, model| { view.set_n(0) });
condition_test!(
    enum_value,
    EnumValue,
    { mode == Mode::Edit },
    |view, model| { view.set_mode(Mode::View) }
);
condition_test!(text, Text, { label == "N" }, |view, model| {
    view.set_label(String::new())
});
condition_test!(
    path_greater,
    PathGreater,
    { vm.count > 0 },
    |view, model| { model.set_count(0) }
);
condition_test!(
    parenthesized,
    Parenthesized,
    { (vm.count == 1) },
    |view, model| { model.set_count(0) }
);
condition_test!(path_text, PathText, { vm.name == "N" }, |view, model| {
    model.set_name(String::new())
});
condition_test!(
    path_method,
    PathMethod,
    { !vm.name.is_empty() },
    |view, model| { model.set_name(String::new()) }
);
condition_test!(
    mixed_own,
    MixedOwn,
    { vm.count > 0 && !vm.busy && n == 1 },
    |view, model| { view.set_n(0) }
);
condition_test!(
    mixed_path,
    MixedPath,
    { vm.count > 0 && !vm.busy && n == 1 },
    |view, model| { model.set_busy(true) }
);

#[component(inherits VerticalLayout)]
struct Chained {
    #[bindable]
    vm: Rc<Model>,
    #[prop(default = 0)]
    n: i32,
    body: view! {
        for line in lines { TextBlock { text: line } }
        if n > 1 {
            TextBlock { text: "many" }
        } else if n == 1 {
            if vm.count > 1 { TextBlock { text: "one, counted" } } else { TextBlock { text: "one" } }
        } else {
            TextBlock { text: "none" }
        }
    },
    #[prop(default = vec!["first".to_string()])]
    lines: Vec<String>,
}

#[component]
impl Chained {}

#[test]
fn conditions_chain_and_nest_after_a_for() {
    let model = Model::new();
    let view = Chained::new(model.clone());
    assert_eq!(shown(&*view), ["first", "none"]);
    view.set_n(1);
    assert_eq!(shown(&*view), ["first", "one"]);
    model.set_count(2);
    assert_eq!(shown(&*view), ["first", "one, counted"]);
    view.set_n(2);
    assert_eq!(shown(&*view), ["first", "many"]);
}

#[test]
fn a_branch_is_kept_while_its_condition_keeps_its_result() {
    let model = Model::new();
    let view = Chained::new(model.clone());
    view.set_n(2);
    let kept = view.visual_children()[1].clone();
    view.set_n(3);
    assert!(Rc::ptr_eq(&kept, &view.visual_children()[1]));
}

thread_local!(static READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

#[derive(Clone, Copy)]
pub struct Counted(i32);

impl PartialEq<i32> for Counted {
    fn eq(&self, other: &i32) -> bool {
        READS.with(|reads| reads.set(reads.get() + 1));
        self.0 == *other
    }
}

#[component(inherits VerticalLayout)]
struct Evaluated {
    #[prop(default = Counted(1))]
    value: Counted,
    #[prop(default = 0)]
    other: i32,
    body: view! {
        if value == 1 && other >= 0 { TextBlock { text: "yes" } }
        TextBlock { text: format!("{other}") }
    },
}

#[component]
impl Evaluated {}

#[test]
fn a_condition_is_evaluated_once_per_change() {
    let view = Evaluated::new();
    READS.with(|reads| reads.set(0));
    view.set_value(Counted(2));
    assert_eq!(READS.with(|reads| reads.get()), 1);
    assert_eq!(shown(&*view), ["0"]);
    view.set_other(1);
    assert_eq!(READS.with(|reads| reads.get()), 2);
}

/// Attributes and children that no `,` separates.
#[component(inherits VerticalLayout)]
struct WithoutCommas {
    #[prop(default = 1)]
    n: i32,
    #[prop(default = "t".to_string())]
    label: String,
    body: view! {
        spacing: 2.0
        TextBlock {
            text: label
            width: 10.0
            on_tapped: |_| { n = n + 1; }
        }
        TextBlock { text: "last" }
        if n > 1 { TextBlock { text: "tapped" } }
    },
}

#[component]
impl WithoutCommas {}

#[test]
fn members_need_no_comma_between_them() {
    let view = WithoutCommas::new();
    assert_eq!(shown(&*view), ["t", "last"]);
    tap(&view.visual_children()[0]);
    assert_eq!(shown(&*view), ["t", "last", "tapped"]);
}

#[component(inherits crate::Chained)]
struct Inheriting {
    body: view! {
        if vm.count > 1 && n > 0 { TextBlock { text: "derived" } }
    },
}

#[component]
impl Inheriting {}

#[test]
fn a_condition_reads_inherited_inputs() {
    let model = Model::new();
    let view = Inheriting::new(model.clone());
    assert!(!shown(&*view).contains(&"derived".to_string()));
    model.set_count(2);
    assert!(!shown(&*view).contains(&"derived".to_string()));
    view.set_n(1);
    assert!(shown(&*view).contains(&"derived".to_string()));
    model.set_count(1);
    assert!(!shown(&*view).contains(&"derived".to_string()));
}

#[test]
fn a_condition_does_not_keep_its_inputs_alive() {
    let model = Model::new();
    let weak = {
        let view = Chained::new(model.clone());
        Rc::downgrade(&view)
    };
    assert!(weak.upgrade().is_none());
    model.set_count(5);
}

#[elwindui::store]
mod limits {
    pub struct Limits {
        #[observable(default = 1)]
        max: i32,
    }
}

#[elwindui::environment_key(name = condition_level, value = i32, default = 1)]
pub struct ConditionLevel;

#[component(inherits VerticalLayout)]
struct Surroundings {
    #[environment(condition_level)]
    level: i32,
    body: view! {
        if level < Limits::instance().max || level == 9 {
            TextBlock { text: "yes" }
        } else {
            TextBlock { text: "no" }
        }
    },
}

#[component]
impl Surroundings {}

#[test]
fn a_condition_follows_the_environment_and_a_store() {
    let environment = EnvironmentContext::root();
    let view = Surroundings::__new_unmounted();
    view.mount(environment.clone());
    assert_eq!(shown(&*view), ["no"]);
    Limits::instance().set_max(2);
    assert_eq!(shown(&*view), ["yes"]);
    environment.set::<ConditionLevel>(5);
    assert_eq!(shown(&*view), ["no"]);
    environment.set::<ConditionLevel>(9);
    assert_eq!(shown(&*view), ["yes"]);
}

#[component(inherits VerticalLayout)]
struct Bound {
    #[prop(default = Some(3))]
    picked: Option<i32>,
    #[prop(default = 2)]
    n: i32,
    body: view! {
        if let Some(value) = picked {
            if value > n { TextBlock { text: "above" } } else { TextBlock { text: "below" } }
        }
    },
}

#[component]
impl Bound {}

#[test]
fn a_condition_reads_the_binding_of_the_arm_around_it() {
    let view = Bound::new();
    assert_eq!(shown(&*view), ["above"]);
    view.set_picked(Some(1));
    assert_eq!(shown(&*view), ["below"]);
    view.set_n(0);
    assert_eq!(shown(&*view), ["above"]);
}

#[component(inherits Control)]
struct Panel {
    #[bindable]
    vm: Rc<Model>,
    #[prop(default = 1)]
    n: i32,
    #[prop(default = false)]
    off: bool,
    template: template_view!(|control: Self| {
        VerticalLayout {
            if control.n == 1 && !control.off { TextBlock { text: "own" } }
            if control.vm.count > 0 || control.off { TextBlock { text: "path" } }
        }
    }),
}

#[component]
impl Panel {}

fn build<T: elwindui::core::ui::ControlExt + 'static>(
    template: &ControlTemplate<T>,
    control: &Rc<T>,
) -> Rc<dyn UIElementExt> {
    template.__build(ControlTemplateContext {
        control: control.clone(),
        environment: EnvironmentContext::root(),
    })
}

#[test]
fn template_conditions_follow_the_parent() {
    let model = Model::new();
    let panel = Panel::new(model.clone());
    panel.apply_template();
    let replaced: ControlTemplate<Panel> = elwindui::template_view!(|control: Panel| {
        VerticalLayout {
            if control.n == 1 && !control.off { TextBlock { text: "own" } }
            if control.vm.count > 0 || control.off { TextBlock { text: "path" } }
        }
    });
    let root = build(&replaced, &panel);
    let both = || (shown(&*panel), texts(&root));
    let expect = |expected: &[&str]| {
        let (default, replaced) = both();
        assert_eq!(default, expected);
        assert_eq!(replaced, expected);
    };
    expect(&["own", "path"]);
    model.set_count(0);
    expect(&["own"]);
    panel.set_off(true);
    expect(&["path"]);
    panel.set_off(false);
    panel.set_n(2);
    expect(&[]);
}

/// Builds `template` and mounts it as the presentation of `control`.
fn install<T: elwindui::core::ui::ControlExt + 'static>(
    template: &ControlTemplate<T>,
    control: &Rc<T>,
) -> Rc<dyn UIElementExt> {
    control.__prepare_template_presentation();
    let root = build(template, control);
    control.__set_template_root(root.clone());
    root
}

#[derive(Clone)]
struct Named {
    name: String,
}

/// The token printer wraps a long line between any two tokens. The padding stands inside each
/// expression, so that the wrap moves through all of it.
#[test]
fn an_expression_is_not_cut_where_a_line_wraps() {
    let panel = Panel::new(Model::new());
    macro_rules! check {
        ($($pad:literal)+) => {
            $({
                let wide = 0;
                let template: ControlTemplate<Panel> = elwindui::template_view!(|control: Panel| {
                    VerticalLayout {
                        for line in [1] { TextBlock { text: format!("{line}") } }
                        if $pad.len() < 999 && wide + 1 > 0 || Mode::Edit == Mode::View {
                            TextBlock { text: "if" }
                        }
                        TextBlock {
                            text: $pad.replace("x", "").to_uppercase() + Named { name: "n".to_string() }.name.as_str()
                                + format!("{:?}", Mode::Edit).as_str() + "q",
                            width: 10.0
                        }
                        TextBlock {
                            text: "t",
                            on_tapped: |_| if $pad.len() > 999 { log!("then") } else if wide as i64 == 1 { log!("other") } else { log!("else") },
                            width: 10.0
                        }
                    }
                });
                let root = build(&template, &panel);
                assert_eq!(texts(&root), ["1", "if", "nEditq", "t"]);
                logged();
                tap(&root.visual_children()[3]);
                assert_eq!(logged(), ["else"]);
            })+
        };
    }
    check!("" "xx" "xxxx" "xxxxxx" "xxxxxxxx" "xxxxxxxxxx" "xxxxxxxxxxxx" "xxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx");
}

// --- C: macros -----------------------------------------------------------------------------------

struct Holder {
    control: i32,
}

#[component(inherits Control)]
struct Logging {
    #[bindable]
    vm: Rc<Model>,
    #[prop(default = "P".to_string())]
    p: String,
    template: template_view!(|control: Self| {
        on_mount { log!(control.p()); }
        VerticalLayout {
            TextBlock {
                text: control.p,
                on_tapped: |_| {
                    let holder = Holder { control: 7 };
                    log!(control.p(), holder.control, control.vm.name);
                    let _unit = log!(control.p());
                    assert!(!control.p().is_empty(), "{}", control.p());
                }
            }
        }
    }),
}

#[component]
impl Logging {}

#[test]
fn a_macro_reads_the_template_parent() {
    let model = Model::new();
    let control = Logging::new(model.clone());
    control.apply_template();
    control.set_p("Q".to_string());
    model.set_name("M".to_string());
    logged();
    let root = control.visual_children()[0].clone();
    tap(&root.visual_children()[0]);
    assert_eq!(logged(), ["Q", "7", "M", "Q"]);

    let replaced: ControlTemplate<Logging> = elwindui::template_view!(|control: Logging| {
        on_mount { log!(control.p()); }
        VerticalLayout {
            TextBlock {
                text: "t",
                on_tapped: |_| {
                    log!(control.p(), control.vm.name);
                    for control_name in [control.p()] { log!(control_name); }
                }
            }
        }
    });
    let root = install(&replaced, &control);
    assert_eq!(logged(), ["Q"]);
    tap(&root.visual_children()[0]);
    assert_eq!(logged(), ["Q", "M", "Q"]);
}

#[test]
fn a_macro_does_not_keep_the_control_alive() {
    let replaced: ControlTemplate<Logging> = elwindui::template_view!(|control: Logging| {
        on_mount { log!(control.p()); }
        VerticalLayout {
            TextBlock { text: "t", on_tapped: |_| { log!(control.p()); } }
        }
    });
    let (default, built, root) = {
        let control = Logging::new(Model::new());
        control.apply_template();
        let other = Logging::new(Model::new());
        let root = build(&replaced, &other);
        (Rc::downgrade(&control), Rc::downgrade(&other), root)
    };
    assert!(default.upgrade().is_none());
    assert!(built.upgrade().is_none());
    logged();
    tap(&root.visual_children()[0]);
    assert!(logged().is_empty());
}

#[component(inherits Control)]
struct Hooks {
    #[bindable]
    vm: Rc<Model>,
    #[prop(default = "P".to_string())]
    p: String,
    template: template_view!(|control: Self| {
        on_mount {
            let read = Rc::downgrade(&control).upgrade().unwrap().p();
            log!("mount", read, control.p());
            log!(control.p, control.vm.name);
        }
        on_unmount { log!("unmount", control.p()); }
        on_update(p) { log!("update", control.p()); }
        TextBlock { text: "t" }
    }),
}

#[component]
impl Hooks {}

#[test]
fn every_template_hook_reads_the_parent() {
    let check = |control: Rc<Hooks>, unmounted: Rc<dyn UIElementExt>| {
        assert_eq!(logged(), ["mount", "P", "P", "P", "N"]);
        control.set_p("Q".to_string());
        assert_eq!(logged(), ["update", "Q"]);
        elwindui::core::ui::unmount_subtree(&unmounted);
        assert_eq!(logged(), ["unmount", "Q"]);
    };
    logged();
    let control = Hooks::new(Model::new());
    control.apply_template();
    check(control.clone(), control);
    let replaced: ControlTemplate<Hooks> = elwindui::template_view!(|control: Hooks| {
        on_mount {
            let read = control.p();
            log!("mount", read, control.p());
            log!(control.p, control.vm.name);
        }
        on_unmount { log!("unmount", control.p()); }
        on_update(p) { log!("update", control.p()); }
        TextBlock { text: "t" }
    });
    let control = Hooks::__new_unmounted(Model::new());
    let root = install(&replaced, &control);
    check(control, root);
}

#[component(inherits VerticalLayout)]
struct StatementMacro {
    #[bindable]
    vm: Rc<Model>,
    body: view! {
        TextBlock {
            text: "t",
            on_tapped: |_| {
                log!(vm.name);
                let vm = Holder { control: 3 };
                log!(vm.control);
            }
        }
    },
}

#[component]
impl StatementMacro {}

#[test]
fn a_statement_macro_reads_an_owner_path_unless_a_local_hides_it() {
    let model = Model::new();
    let view = StatementMacro::new(model.clone());
    model.set_name("M".to_string());
    logged();
    tap(&view.visual_children()[0]);
    assert_eq!(logged(), ["M", "3"]);
}

#[derive(Clone)]
struct Plain {
    name: &'static str,
}

macro_rules! bind {
    ($name:ident => $value:expr) => {{
        let $name = 5;
        log!($value)
    }};
}

#[component(inherits VerticalLayout)]
struct Binding {
    #[bindable]
    vm: Rc<Model>,
    body: view! {
        TextBlock {
            text: "t",
            on_tapped: |_| {
                let rows = [Plain { name: "row" }];
                log!(rows.iter().map(|vm| vm.name).collect::<String>(), vm.name);
                log!({ let vm = rows[0].clone(); vm.name });
                log!(match rows.first() { Some(vm) => vm.name, None => "none" });
                assert!(matches!(rows.first(), Some(vm) if vm.name == "row"));
                bind!(vm => vm + 1);
                fn read(vm: &Plain) { log!(vm.name); }
                read(&rows[0]);
                macro_rules! name_of { ($vm:expr) => { log!($vm.name) }; }
                name_of!(rows[0]);
                let _unit = log!(rows.iter().map(|vm| vm.name).collect::<String>());
            }
        }
    },
}

#[component]
impl Binding {}

#[test]
fn a_macro_keeps_the_names_it_binds() {
    let view = Binding::new(Model::new());
    logged();
    tap(&view.visual_children()[0]);
    assert_eq!(
        logged(),
        ["row", "N", "row", "row", "6", "row", "row", "row"]
    );
}

#[derive(Clone)]
struct Row {
    count: i32,
}

/// Arguments that are not plain Rust.
macro_rules! table {
    ($($key:expr => $value:expr),* $(,)?) => { vec![$(format!("{}={}", $key, $value)),*].join(" ") };
}
macro_rules! check {
    ($value:expr, $pattern:pat if $guard:expr) => {
        match $value {
            $pattern => $guard,
            _ => false,
        }
    };
}
macro_rules! object {
    ({ $($key:literal : $value:expr),* }) => { vec![$(format!("{}={}", $key, $value)),*].join(" ") };
}

macro_rules! pick {
    ($name:ident => $first:expr => $second:expr) => {{
        let $name = Row { count: 9 };
        $first + $second
    }};
}
macro_rules! regex_matches {
    ($left:expr, $right:expr) => {
        $left == $right
    };
}

/// Not a store.
struct Config {
    max: i32,
}

impl Config {
    fn instance() -> &'static Config {
        &Config { max: 3 }
    }
}

fn same(value: i32) -> i32 {
    value
}

#[component(inherits VerticalLayout)]
struct OwnGrammar {
    #[bindable]
    vm: Rc<Model>,
    body: view! {
        TextBlock {
            text: "t",
            on_tapped: |_| {
                let rows = [Row { count: 9 }, Row { count: 9 }];
                log!(table!(1 => rows.iter().fold(0, |acc, vm| acc + vm.count), 2 => vm.count));
                log!(check!(rows.first(), Some(vm) if vm.count == 9));
                log!(table!(1 => { let (a, vm) = (1, rows[0].clone()); a + vm.count }, 2 => vm.count));
                log!(table!(1 => vm.count > 5 || vm.count > 0, 2 => 1 | vm.count));
                log!(table!(same(vm.count) => vm.name, format!("{}", vm.name) => vm.count));
                log!(object!({ "k": vm.count, "r": rows.iter().map(|vm| vm.count).sum::<i32>() }));
                log!((0..vm.count).len(), Row { count: vm.count }.count);
                fn limit() -> i32 { std::convert::identity(dbg!(Limits::instance().max)) + Limits::instance().max() }
                log!(pick!(vm => vm.count => vm.count), regex_matches!(vm.name, vm.name));
                log!(Config::instance().max, Limits::instance().max.get() == Limits::instance().max());
                fn config() { log!(Config::instance().max); }
                config();
                log!(limit() == Limits::instance().max() * 2);
            }
        }
        if let Some(acc) = Some(5) { TextBlock { text: format!("{acc}") } }
    },
}

#[component]
impl OwnGrammar {}

#[test]
fn a_macro_with_its_own_grammar_keeps_the_scopes() {
    let model = Model::new();
    model.set_count(1);
    let view = OwnGrammar::new(model);
    logged();
    tap(&view.visual_children()[0]);
    assert_eq!(
        logged(),
        [
            "1=18 2=1",
            "true",
            "1=10 2=1",
            "1=true 2=1",
            "1=N N=1",
            "k=1 r=18",
            "1",
            "1",
            "18",
            "true",
            "3",
            "true",
            "3",
            "true"
        ]
    );
}

#[test]
fn a_macro_keeps_its_own_name_of_the_template_parent() {
    let control = Logging::new(Model::new());
    let template: ControlTemplate<Logging> = elwindui::template_view!(|control: Logging| {
        VerticalLayout {
            TextBlock {
                text: "t",
                on_tapped: |_| {
                    log!({ let control = 3; control }, control.p());
                    log!([1].iter().map(|control| control + 1).sum::<i32>(), control.p, control.vm.name);
                    bind!(control => control + 1);
                }
            }
        }
    });
    let root = build(&template, &control);
    logged();
    tap(&root.visual_children()[0]);
    assert_eq!(logged(), ["3", "P", "2", "P", "N", "6"]);
}

// --- B: captured values --------------------------------------------------------------------------

#[derive(Clone)]
struct Theme {
    on: bool,
    name: String,
    lines: Vec<i32>,
    inner: Inner,
}

#[derive(Clone)]
struct Inner {
    label: String,
}

fn theme() -> Theme {
    Theme {
        on: true,
        name: "name".to_string(),
        lines: vec![1, 2],
        inner: Inner {
            label: "inner".to_string(),
        },
    }
}

#[test]
fn a_template_reads_the_fields_of_a_captured_value() {
    let panel = Panel::new(Model::new());
    macro_rules! check {
        ($value:expr) => {{
            let theme = $value;
            let template: ControlTemplate<Panel> = elwindui::template_view!(|control: Panel| {
                VerticalLayout {
                    if theme.on { TextBlock { text: theme.name } }
                    for line in theme.lines { TextBlock { text: format!("{line}") } }
                    TextBlock { text: theme.inner.label, on_tapped: |_| { log!(theme.name); } }
                }
            });
            for _ in 0..2 {
                let root = build(&template, &panel);
                assert_eq!(texts(&root), ["name", "1", "2", "inner"]);
                logged();
                tap(root.visual_children().last().unwrap());
                assert_eq!(logged(), ["name"]);
            }
        }};
    }
    let leaked: &'static Theme = Box::leak(Box::new(theme()));
    check!(leaked);
    check!(Rc::new(theme()));
    check!(theme());
}

#[test]
fn a_template_reads_a_captured_tuple() {
    let panel = Panel::new(Model::new());
    let pair = (true, "second".to_string(), (1, 2));
    let template: ControlTemplate<Panel> = elwindui::template_view!(|control: Panel| {
        VerticalLayout {
            if pair.0 && pair.2.1 > 1 { TextBlock { text: pair.1 } }
        }
    });
    for _ in 0..2 {
        assert_eq!(texts(&build(&template, &panel)), ["second"]);
    }
}

#[test]
fn an_item_and_the_parent_hide_a_captured_value_of_the_same_name() {
    let panel = Panel::new(Model::new());
    let docs = vec![Model::new()];
    let doc = theme();
    let control = theme();
    let _ = &control.name;
    let template: ControlTemplate<Panel> = elwindui::template_view!(|control: Panel| {
        VerticalLayout {
            for doc in docs { TextBlock { text: doc.name } }
            TextBlock { text: doc.name }
            TextBlock { text: format!("{}", control.n) }
        }
    });
    assert_eq!(texts(&build(&template, &panel)), ["N", "name", "1"]);
}

// --- A: `into()` ---------------------------------------------------------------------------------

#[component(inherits VerticalLayout)]
struct Inputs {
    #[param]
    id: String,
    #[param(default = None)]
    hint: Option<String>,
    #[param(default = None)]
    size: Option<i64>,
    #[prop(default = None)]
    note: Option<String>,
    #[prop(default = String::new())]
    label: String,
    body: view! { TextBlock { text: id } },
}

#[component]
impl Inputs {}

#[component(inherits crate::Inputs)]
struct Derived {
    body: view! {},
}

#[component]
impl Derived {}

#[component(inherits crate::Inputs)]
#[constructor_inputs(id)]
pub struct Handwritten {}

#[component]
impl Handwritten {
    fn construct(id: String) -> Self {
        Self {
            base: Inputs::construct(id),
        }
    }
}

/// A `parse` of the author's own, which returns text that is not a `String`.
struct Source;

impl Source {
    fn parse(&self) -> Result<&'static str, ()> {
        Ok("parsed")
    }
}

struct Name(&'static str);

impl From<Name> for String {
    fn from(name: Name) -> String {
        name.0.to_string()
    }
}

#[test]
fn new_gives_into_the_type_of_a_text_input() {
    fn some(value: &str) -> Option<String> {
        Some(value.to_string())
    }
    let parsed = elwindui::new!(Inputs(id: Source.parse().unwrap()));
    assert_eq!(parsed.id(), "parsed");
    let parsed = elwindui::new!(Derived(id: Source.parse().unwrap()));
    assert_eq!(parsed.id(), "parsed");
    let first = true;
    let own = elwindui::new!(Inputs(id: "i".into(), label: Name("l").into()));
    assert_eq!((own.id(), own.label()), ("i".to_string(), "l".to_string()));

    macro_rules! check {
        ($component:ident) => {{
            let view = elwindui::new!($component(
                id: if first { "i".into() } else { "j".into() },
                hint: match first { true => "h".into(), false => "-".into() },
                size: 4i32.into(),
                note: "n".into(),
                label: Name("l").into()
            ));
            assert_eq!(view.id(), "i");
            assert_eq!(view.hint(), some("h"));
            assert_eq!(view.size(), Some(4));
            assert_eq!(view.note(), some("n"));
            assert_eq!(view.label(), "l");
            let view = elwindui::new!($component(
                id: "i",
                hint: if first { "h".into() } else { "-" },
                note: if first { Name("n").into() } else { panic!("no note") }
            ));
            assert_eq!((view.hint(), view.note()), (some("h"), some("n")));
            let view = elwindui::new!($component(id: "i", hint: None, note: Some("n".into())));
            assert_eq!((view.hint(), view.note()), (None, some("n")));
        }};
    }
    check!(Derived);
    check!(Handwritten);
}

#[test]
fn new_gives_into_the_type_of_an_external_text_input() {
    let base = elwindui::new!(external::ExternalDefaultsBase(title: "t".into(), note: "n".into()));
    assert_eq!(shown(&*base), ["t:false:1n"]);
    let middle = elwindui::new!(external::ExternalRequiredMiddle(
        title: "t".into(), count: 1usize, suffix: Name("s").into()
    ));
    assert_eq!(shown(&*middle), ["t:1", "ts"]);
}

// --- What stays after an unmount -------------------------------------------------------------------

#[test]
fn a_condition_ends_with_its_view() {
    let view = Evaluated::new();
    let node: Rc<dyn UIElementExt> = view.clone();
    elwindui::core::ui::unmount_subtree(&node);
    READS.with(|reads| reads.set(0));
    view.set_value(Counted(2));
    view.set_other(3);
    assert_eq!(READS.with(|reads| reads.get()), 0);

    let model = Model::new();
    let mixed = MixedPath::new(model.clone());
    let node: Rc<dyn UIElementExt> = mixed.clone();
    elwindui::core::ui::unmount_subtree(&node);
    let released = Rc::downgrade(&mixed);
    drop((mixed, node));
    assert!(released.upgrade().is_none());
    model.set_count(7);
}
