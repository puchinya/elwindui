//! Issue #468: what reads the value of an `if let`/`match` arm follows it, wherever it stands in
//! the arm, and an element of the arm may change that value while it enters or leaves.
#![cfg(feature = "backend-appkit")]
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use std::cell::RefCell;
use std::rc::Rc;

use elwindui::component;
use elwindui::core::environment::EnvironmentContext;
use elwindui::core::ui::{ControlTemplate, ControlTemplateContext, UIElementExt, ViewBuildContext};
use elwindui::ui::TextBlock;

#[elwindui::environment_key(name = arm_tag, value = String, default = "default".to_string())]
struct ArmTag;

#[elwindui::viewmodel]
mod models {
    use std::rc::Rc;
    pub struct Node {
        #[observable(default = String::new())]
        name: String,
        #[observable(default = None)]
        child: Option<Rc<Node>>,
    }
}

fn node(name: &str) -> Rc<Node> {
    let node = Node::new();
    node.set_name(name.to_string());
    node
}

fn texts(element: &Rc<dyn UIElementExt>) -> Vec<String> {
    if let Some(text) = element.as_any().downcast_ref::<TextBlock>() {
        return vec![text.text.borrow().to_string()];
    }
    element.visual_children().iter().flat_map(texts).collect()
}

fn shown(view: &(impl UIElementExt + ?Sized)) -> Vec<String> {
    view.visual_children().iter().flat_map(texts).collect()
}

type Hook = Rc<dyn Fn(&str)>;

thread_local! {
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
}

fn event(event: String) {
    LOG.with_borrow_mut(|log| log.push(event.clone()));
    let hook = HOOK.with_borrow(Clone::clone);
    if let Some(hook) = hook {
        hook(&event);
    }
}

fn on_event(hook: impl Fn(&str) + 'static) {
    LOG.take();
    HOOK.set(Some(Rc::new(hook)));
}

/// Shows its label and the tag of the scope around it.
#[component(inherits VerticalLayout)]
struct Label {
    #[prop(default = String::new())]
    l: String,
    #[environment(arm_tag)]
    tag: String,
    #[state(default = 0)]
    kept: i32,
    body: view! {
        on_mount { event(format!("+{l}")); }
        on_unmount { event(format!("-{l}")); }
        TextBlock { text: format!("{l}@{tag}{kept}") }
    },
}

#[component]
impl Label {}

/// Takes its label once.
#[component(inherits VerticalLayout)]
struct Fixed {
    #[param]
    l: String,
    body: view! { TextBlock { text: format!("fixed {l}") } },
}

#[component]
impl Fixed {}

#[component(inherits VerticalLayout)]
struct Nested {
    #[prop(default = Some("q".to_string()))]
    d: Option<String>,
    #[prop(default = vec![1, 2])]
    rows: Vec<i32>,
    #[prop(default = true)]
    b: bool,
    body: view! {
        if let Some(k) = d {
            VerticalLayout {
                Label { l: k }
                TextBlock { text: format!("p{k}") }
                TextBlock { text: k }
                Fixed { l: format!("{k}!") }
                HorizontalLayout { TextBlock { text: format!("h{k}") } Label { l: format!("{k}2") } }
                for row in rows { TextBlock { text: format!("{k}{row}") } }
                if b { VerticalLayout { Label { l: format!("{k}3") } } }
            }
        }
        match d {
            Some(j) => { ContentControl { VerticalLayout { TextBlock { text: format!("m{j}") } } } }
            None => { TextBlock { text: "none" } }
        }
    },
}

#[component]
impl Nested {}

fn nested(d: Option<&str>, rows: usize, b: bool, kept: i32) -> Vec<String> {
    let Some(k) = d else {
        return vec!["none".to_string()];
    };
    let mut all = vec![
        format!("{k}@default{kept}"),
        format!("p{k}"),
        k.to_string(),
        format!("fixed {k}!"),
        format!("h{k}"),
        format!("{k}2@default0"),
    ];
    all.extend((1..=rows).map(|row| format!("{k}{row}")));
    all.extend(b.then(|| format!("{k}3@default0")));
    all.push(format!("m{k}"));
    all
}

#[test]
fn an_element_inside_another_follows_the_value_of_the_arm() {
    let view = Nested::new();
    assert_eq!(shown(&*view), nested(Some("q"), 2, true, 0));
    // The elements that can take a new value stay, with their own state.
    let layout = view.visual_children()[0].clone();
    let label = layout.visual_children()[0].clone();
    let label = label.as_any().downcast_ref::<Label>().expect("the label");
    label.set_kept(5);
    for k in ["w", "e"] {
        view.set_d(Some(k.to_string()));
        assert_eq!(shown(&*view), nested(Some(k), 2, true, 5));
    }
    assert!(Rc::ptr_eq(&layout, &view.visual_children()[0]));
    view.set_rows(vec![1]);
    view.set_b(false);
    view.set_d(Some("r".to_string()));
    assert_eq!(shown(&*view), nested(Some("r"), 1, false, 5));
    view.set_d(None);
    assert_eq!(shown(&*view), nested(None, 1, false, 0));
    view.set_b(true);
    view.set_d(Some("t".to_string()));
    assert_eq!(shown(&*view), nested(Some("t"), 1, true, 0));
}

// --- scopes --------------------------------------------------------------------------------------

#[component(inherits VerticalLayout)]
struct Deferred {
    #[prop(default = Some("q".to_string()))]
    d: Option<String>,
    body: view! {
        VerticalLayout {
            context_popup: view! {
                VerticalLayout {
                    if let Some(k) = d {
                        EnvironmentScope { arm_tag: k, Label { l: "a" } }
                        VerticalLayout { Label { l: k } }
                    } else {
                        TextBlock { text: "none" }
                    }
                    if let Some(j) = d { TextBlock { text: format!("{j}!") } } else { TextBlock { text: "no" } }
                }
            }
        }
    },
}

#[component]
impl Deferred {}

#[component(inherits Control)]
struct Host {
    #[prop(default = Some("q".to_string()))]
    d: Option<String>,
    template: template_view!(|t: Self| {
        VerticalLayout {
            if let Some(k) = t.d {
                EnvironmentScope { arm_tag: k, Label { l: "a" } for x in vec![1] { Label { l: format!("{x}") } } }
                VerticalLayout { Label { l: k } }
            } else {
                TextBlock { text: "none" }
            }
        }
    }),
}

#[component]
impl Host {}

#[test]
fn a_scope_of_an_arm_in_a_deferred_view_or_template_follows_it() {
    let changes = [Some("q"), Some("w"), None, None, Some("e")];
    let view = Deferred::new();
    let owner = view.visual_children()[0].clone();
    let popup = (owner.context_popup().expect("the popup"))
        .build(ViewBuildContext {
            owner: Rc::downgrade(&owner),
            environment: EnvironmentContext::root(),
        })
        .expect("the owner is alive");
    for d in changes {
        view.set_d(d.map(String::from));
        let expected = match d {
            Some(k) => vec![format!("a@{k}0"), format!("{k}@default0"), format!("{k}!")],
            None => vec!["none".to_string(), "no".to_string()],
        };
        assert_eq!(texts(&popup), expected);
    }

    let standalone: ControlTemplate<Host> = elwindui::template_view!(|t: Host| {
        VerticalLayout {
            if let Some(k) = t.d {
                EnvironmentScope { arm_tag: k, Label { l: "a" } Label { l: "1" } }
                VerticalLayout { Label { l: k } }
            } else {
                TextBlock { text: "none" }
            }
        }
    });
    let control = Host::new();
    assert!(control.apply_template());
    let root = standalone.__build(ControlTemplateContext {
        control: control.clone(),
        environment: EnvironmentContext::root(),
    });
    for d in changes {
        control.set_d(d.map(String::from));
        let expected = match d {
            Some(k) => vec![
                format!("a@{k}0"),
                format!("1@{k}0"),
                format!("{k}@default0"),
            ],
            None => vec!["none".to_string()],
        };
        assert_eq!(shown(&*control), expected);
        assert_eq!(shown(&*root), expected);
    }
}

// --- changes from inside the arm -----------------------------------------------------------------

#[component(inherits VerticalLayout)]
struct Entering {
    #[bindable]
    vm: Rc<Node>,
    #[prop(default = None)]
    d: Option<String>,
    body: view! {
        if let Some(c) = vm.child {
            Label { l: "a" }
            EnvironmentScope { arm_tag: c.name, Label { l: "b" } }
            Label { l: c.name }
            VerticalLayout { Label { l: "v" } Label { l: format!("{}!", c.name) } }
        }
        if let Some(k) = d { Label { l: "x" } Label { l: k } VerticalLayout { Label { l: format!("{k}{k}") } } }
        TextBlock { text: "end" }
    },
}

#[component]
impl Entering {}

/// Every element that entered has left, apart from those shown.
fn left_over() -> Vec<String> {
    let mut alive: Vec<String> = Vec::new();
    for event in LOG.take() {
        let name = event[1..].to_string();
        if event.starts_with('+') {
            alive.push(name);
        } else {
            let index = alive.iter().position(|entered| *entered == name);
            alive.remove(index.unwrap_or_else(|| panic!("`{name}` left without entering")));
        }
    }
    alive
}

#[test]
fn an_arm_may_change_its_value_while_it_is_built() {
    let vm = node("vm");
    let view = Entering::new(vm.clone());
    for closing in ["+a", "+b", "+n", "+v", "+n!"] {
        let target = vm.clone();
        on_event(move |event| {
            if event == closing {
                target.set_child(None);
            }
        });
        vm.set_child(Some(node("n")));
        assert_eq!(shown(&*view), ["end"], "{closing}");
        assert_eq!(left_over(), Vec::<String>::new(), "{closing}");
    }
    for changing in ["+a", "+b", "+n", "+v", "+n!"] {
        let target = vm.clone();
        on_event(move |event| {
            if event == changing {
                target.set_child(Some(node("m")));
            }
        });
        vm.set_child(Some(node("n")));
        let expected = [
            "a@default0",
            "b@m0",
            "m@default0",
            "v@default0",
            "m!@default0",
            "end",
        ];
        assert_eq!(shown(&*view), expected, "{changing}");
        on_event(|_| {});
        vm.set_child(None);
    }
    for changing in ["+x", "+1", "+11"] {
        for next in [None, Some("2")] {
            let target = Rc::downgrade(&view);
            on_event(move |event| {
                if event == changing {
                    let target = target.upgrade().expect("the view");
                    target.set_d(next.map(String::from));
                }
            });
            view.set_d(Some("1".to_string()));
            let expected: &[&str] = match next {
                Some(_) => &["x@default0", "2@default0", "22@default0", "end"],
                None => &["end"],
            };
            assert_eq!(shown(&*view), expected, "{changing} {next:?}");
            on_event(|_| {});
            view.set_d(None);
        }
    }
}

#[component(inherits Control)]
struct EnteringTemplate {
    #[bindable]
    vm: Rc<Node>,
    template: template_view!(|t: Self| {
        VerticalLayout {
            if let Some(c) = t.vm.child {
                Label { l: "a" }
                EnvironmentScope { arm_tag: c.name, Label { l: "b" } }
                VerticalLayout { Label { l: "v" } Label { l: c.name } }
            }
            ContentControl {
                if let Some(d) = t.vm.child {
                    VerticalLayout { Label { l: "w" } Label { l: format!("{}!", d.name) } }
                } else {
                    TextBlock { text: "off" }
                }
            }
        }
    }),
}

#[component]
impl EnteringTemplate {}

#[test]
fn an_arm_of_a_template_may_change_its_value_while_it_is_built() {
    let vm = node("vm");
    let view = EnteringTemplate::new(vm.clone());
    assert!(view.apply_template());
    for changing in ["+a", "+b", "+v", "+n", "+w", "+n!"] {
        for next in [None, Some("m")] {
            let target = vm.clone();
            on_event(move |event| {
                if event == changing {
                    target.set_child(next.map(node));
                }
            });
            vm.set_child(Some(node("n")));
            let expected: &[&str] = match next {
                Some(_) => &[
                    "a@default0",
                    "b@m0",
                    "v@default0",
                    "m@default0",
                    "w@default0",
                    "m!@default0",
                ],
                None => &["off"],
            };
            assert_eq!(shown(&*view), expected, "{changing} {next:?}");
            HOOK.set(None);
            vm.set_child(None);
            // A label may leave under another name than it entered with.
            let log = LOG.take();
            let entered = log.iter().filter(|event| event.starts_with('+')).count();
            assert_eq!(entered * 2, log.len(), "{changing} {next:?}: {log:?}");
        }
    }
}

#[test]
fn an_arm_may_change_its_value_while_it_is_left() {
    let view = Entering::new(node("vm"));
    for leaving in ["-x", "-1"] {
        on_event(|_| {});
        view.set_d(Some("1".to_string()));
        let target = Rc::downgrade(&view);
        on_event(move |event| {
            if event == leaving {
                HOOK.set(None);
                let target = target.upgrade().expect("the view");
                target.set_d(Some("2".to_string()));
            }
        });
        view.set_d(None);
        assert_eq!(
            shown(&*view),
            ["x@default0", "2@default0", "22@default0", "end"],
            "{leaving}"
        );
        on_event(|_| {});
        view.set_d(None);
        assert_eq!(shown(&*view), ["end"]);
    }
}

#[component(inherits VerticalLayout)]
struct EnteringRows {
    #[bindable]
    vm: Rc<Node>,
    #[prop(default = vec!["1".to_string(), "2".to_string()])]
    xs: Vec<String>,
    body: view! {
        if let Some(c) = vm.child {
            Label { l: "a" }
            EnvironmentScope { arm_tag: c.name, for x in xs { Label { l: x } } }
            for y in xs { EnvironmentScope { arm_tag: c.name, Label { l: y } Label { l: c.name } } }
            VerticalLayout { for z in xs { Label { l: z } if c.name != "" { Label { l: c.name } } } }
        }
        for w in xs { Label { l: w } }
    },
}

#[component]
impl EnteringRows {}

fn entering_rows(child: Option<&str>, xs: &[&str]) -> Vec<String> {
    let mut all = Vec::new();
    if let Some(c) = child {
        all.push("a@default0".to_string());
        all.extend(xs.iter().map(|x| format!("{x}@{c}0")));
        all.extend(
            xs.iter()
                .flat_map(|y| [format!("{y}@{c}0"), format!("{c}@{c}0")]),
        );
        all.extend((xs.iter()).flat_map(|z| [format!("{z}@default0"), format!("{c}@default0")]));
    }
    all.extend(xs.iter().map(|w| format!("{w}@default0")));
    all
}

/// The same from a row, also when the value comes back before the view is refreshed.
#[test]
fn a_row_may_change_the_arm_and_the_collection_it_is_built_from() {
    let vm = node("vm");
    let view = EnteringRows::new(vm.clone());
    let balanced = |what: &str| {
        let log = LOG.take();
        let entered = log.iter().filter(|event| event.starts_with('+')).count();
        assert_eq!(entered * 2, log.len(), "{what}: {log:?}");
    };
    for changing in ["+a", "+1", "+2", "+n"] {
        for at in 0..5 {
            for values in [
                vec![None],
                vec![Some("m")],
                vec![None, Some("m")],
                vec![Some("m"), None],
            ] {
                view.set_xs(Vec::new());
                let (target, last) = (vm.clone(), *values.last().expect("a value"));
                let what = format!("{changing} {at} {values:?}");
                let count = std::cell::Cell::new(0);
                on_event(move |event| {
                    if event == changing && count.replace(count.get() + 1) == at {
                        values
                            .iter()
                            .for_each(|value| target.set_child(value.map(node)));
                    }
                });
                view.set_xs(vec!["1".to_string(), "2".to_string()]);
                vm.set_child(Some(node("n")));
                let child = vm.child().map(|child| child.name());
                let expected = entering_rows(child.as_deref(), &["1", "2"]);
                assert!(
                    child.as_deref() == Some("n") || child.as_deref() == last,
                    "{what}"
                );
                assert_eq!(shown(&*view), expected, "{what}");
                HOOK.set(None);
                vm.set_child(None);
                view.set_xs(Vec::new());
                balanced(&what);
            }
        }
    }
    for at in ["+1", "+2"] {
        let target = Rc::downgrade(&view);
        on_event(move |event| {
            if event == at {
                let target = target.upgrade().expect("the view");
                target.set_xs(vec!["3".to_string()]);
            }
        });
        view.set_xs(vec!["1".to_string(), "2".to_string()]);
        assert_eq!(shown(&*view), ["3@default0"]);
        HOOK.set(None);
        view.set_xs(Vec::new());
        balanced(at);
    }
}

// --- receivers -----------------------------------------------------------------------------------

/// Takes its owner once.
#[component(inherits VerticalLayout)]
struct Owned {
    #[bindable]
    it: Rc<Node>,
    body: view! { TextBlock { text: format!("owned {}", it.name) } },
}

#[component]
impl Owned {}

#[component(inherits VerticalLayout)]
struct Receivers {
    #[bindable]
    vm: Rc<Node>,
    #[prop(default = Some("q".to_string()))]
    d: Option<String>,
    body: view! {
        if let Some(c) = vm.child { EnvironmentScope { arm_tag: c.name, VerticalLayout { Owned { it: c } } } }
        if let Some(k) = d { EnvironmentScope { arm_tag: k, VerticalLayout { Fixed { l: k } Label { l: "s" } } } }
        if let Some(e) = vm.child {
            Fixed { l: e.name }
            VerticalLayout { Fixed { l: format!("<{}>", e.name) } }
            for x in vec![1] { Fixed { l: format!("{x}{}", e.name) } }
        }
        if let Some(j) = d {
            for x in vec![1, 2] { Fixed { l: format!("{j}{x}") } ContentControl { Fixed { l: format!("{x}{j}") } } }
        }
        if let Some(h) = d {
            TabView {
                TabViewItem { header: format!("{h}!"), TextBlock { text: "c" } }
                TabViewItem { header: h, TextBlock { text: h } }
            }
        }
    },
}

#[component]
impl Receivers {}

#[component(inherits Control)]
struct ReceiversInTemplate {
    #[bindable]
    vm: Rc<Node>,
    template: template_view!(|t: Self| {
        VerticalLayout {
            if let Some(c) = t.vm.child {
                EnvironmentScope { arm_tag: c.name, VerticalLayout { Owned { it: c } Fixed { l: c.name } } }
                if let Some(g) = c.child { TextBlock { text: g.name } Owned { it: g } } else { TextBlock { text: "no" } }
            }
        }
    }),
}

#[component]
impl ReceiversInTemplate {}

fn headers(element: &Rc<dyn UIElementExt>) -> Vec<String> {
    use elwindui::core::ui::TabViewExt;
    let header = |item: &Rc<dyn elwindui::core::ui::TabViewItemExt>| {
        let item = item.as_any().downcast_ref::<elwindui::ui::TabViewItem>();
        item.expect("a tab").header()
    };
    if let Some(tabs) = element.as_any().downcast_ref::<elwindui::ui::TabView>() {
        let items = tabs.children().to_vec();
        return items.iter().map(header).collect();
    }
    element.visual_children().iter().flat_map(headers).collect()
}

#[test]
fn a_fixed_input_takes_the_new_value_of_the_arm_anywhere() {
    let vm = node("vm");
    let view = Receivers::new(vm.clone());
    let template = ReceiversInTemplate::new(vm.clone());
    assert!(template.apply_template());
    for (c, k) in [
        (Some("a"), Some("q")),
        (Some("b"), Some("w")),
        (None, None),
        (Some("d"), Some("e")),
    ] {
        vm.set_child(c.map(node));
        view.set_d(k.map(String::from));
        let mut expected = Vec::new();
        expected.extend(c.map(|c| format!("owned {c}")));
        expected.extend(
            k.iter()
                .flat_map(|k| [format!("fixed {k}"), format!("s@{k}0")]),
        );
        expected.extend(c.iter().flat_map(|c| {
            ["{}", "<{}>", "1{}"].map(|text| format!("fixed {}", text.replace("{}", c)))
        }));
        expected.extend(
            k.iter()
                .flat_map(|k| [1, 2].map(|x| [format!("fixed {k}{x}"), format!("fixed {x}{k}")]))
                .flatten(),
        );
        let all: Vec<_> = shown(&*view).into_iter().take(expected.len()).collect();
        assert_eq!(all, expected);
        let expected: Vec<String> = k
            .iter()
            .flat_map(|k| [format!("{k}!"), k.to_string()])
            .collect();
        let root: Rc<dyn UIElementExt> = view.clone();
        assert_eq!(headers(&root), expected);

        let in_template = |child: Option<&str>| {
            let Some(c) = c else { return Vec::new() };
            let mut all = vec![format!("owned {c}"), format!("fixed {c}")];
            match child {
                Some(g) => all.extend([g.to_string(), format!("owned {g}")]),
                None => all.push("no".to_string()),
            }
            all
        };
        assert_eq!(shown(&*template), in_template(None));
        if let Some(child) = vm.child() {
            for g in [Some("x"), Some("y"), None] {
                child.set_child(g.map(node));
                assert_eq!(shown(&*template), in_template(g));
            }
        }
    }
}

// --- rows that change what they are built from ------------------------------------------------------

#[component(inherits VerticalLayout)]
struct ChangingRows {
    #[prop(default = None)]
    d: Option<String>,
    #[prop(default = true)]
    b: bool,
    #[prop(default = Vec::new())]
    xs: Vec<String>,
    #[prop(default = Vec::new())]
    items: Vec<Rc<Node>>,
    body: view! {
        for x in xs {
            if let Some(k) = d { Label { l: k } Label { l: x } }
            VerticalLayout { if b { Label { l: "b" } Label { l: x } } else { Label { l: "n" } } }
            VerticalLayout { for y in xs { Label { l: format!("{x}{y}") } } }
        }
        for it in items {
            if let Some(g) = it.child { Label { l: g.name } } else { Label { l: "none" } }
            TextBlock { text: format!("{}", it.child.is_some()) }
            EnvironmentScope { arm_tag: it.name, Label { l: "i" } }
        }
    },
}

#[component]
impl ChangingRows {}

type Change = fn(&ChangingRows, &Rc<Node>);

/// What a row reads may change while the row, or an arm in it, is built.
#[test]
fn a_row_shows_what_its_own_elements_change() {
    let changes: [Change; 6] = [
        |view, _| view.set_d(None),
        |view, _| view.set_d(Some("q".to_string())),
        |view, _| view.set_b(!view.b()),
        |view, _| view.set_xs(vec!["3".to_string()]),
        |_, item| item.set_child(Some(node("new"))),
        |_, item| {
            item.set_child(None);
            item.set_name("renamed".to_string());
        },
    ];
    for (number, change) in changes.into_iter().enumerate() {
        for at in 0..24 {
            LOG.take();
            let view = ChangingRows::new();
            let item = node("item");
            item.set_child(Some(node("old")));
            let (weak, target) = (Rc::downgrade(&view), item.clone());
            let count = std::cell::Cell::new(0);
            on_event(move |_| {
                if count.replace(count.get() + 1) == at {
                    let Some(view) = weak.upgrade() else { return };
                    change(&view, &target);
                }
            });
            view.set_xs(vec!["1".to_string(), "2".to_string()]);
            view.set_items(vec![item.clone()]);
            view.set_d(Some("a".to_string()));
            view.set_b(false);
            HOOK.set(None);
            let log = LOG.take();
            let entered = log.iter().filter(|event| event.starts_with('+')).count();
            let left = log.len() - entered;

            let fresh = ChangingRows::new();
            fresh.set_xs(view.xs());
            fresh.set_d(view.d());
            fresh.set_b(view.b());
            fresh.set_items(view.items());
            let what = format!("change {number} at {at}: {log:?}");
            assert_eq!(shown(&*view), shown(&*fresh), "{what}");
            let labels = shown(&*view)
                .iter()
                .filter(|text| text.contains('@'))
                .count();
            assert_eq!(entered - left, labels, "{what}");
        }
    }
    LOG.take();
}

#[component(inherits VerticalLayout)]
struct TwoBindings {
    #[bindable]
    vm: Rc<Node>,
    #[prop(default = None)]
    d: Option<String>,
    #[prop(default = None)]
    e: Option<String>,
    body: view! {
        if let Some(c) = vm.child {
            if let Some(g) = c.child { Fixed { l: format!("{}{}", c.name, g.name) } }
        }
        for x in vec![1, 2] {
            if let Some(h) = vm.child { if let Some(i) = h.child { Fixed { l: format!("{x}{}{}", h.name, i.name) } } }
        }
        if let Some(j) = d { for y in vec![1] { if let Some(k) = e { Fixed { l: format!("{y}{j}{k}") } } } }
    },
}

#[component]
impl TwoBindings {}

#[test]
fn a_fixed_input_follows_every_binding_it_reads() {
    let shared = node("s");
    let parent = |name: &str| {
        let parent = node(name);
        parent.set_child(Some(shared.clone()));
        parent
    };
    let vm = node("vm");
    let view = TwoBindings::new(vm.clone());
    view.set_e(Some("e".to_string()));
    for name in ["a", "b"] {
        vm.set_child(Some(parent(name)));
        view.set_d(Some(name.to_string()));
        let expected = [
            format!("fixed {name}s"),
            format!("fixed 1{name}s"),
            format!("fixed 2{name}s"),
            format!("fixed 1{name}e"),
        ];
        assert_eq!(shown(&*view), expected);
    }
}

/// An item that is in the collection twice has two rows.
#[test]
fn an_item_may_be_there_twice() {
    let view = ChangingRows::new();
    let (a, b) = (node("a"), node("b"));
    view.set_items(vec![a.clone(), b.clone()]);
    view.set_items(vec![a.clone(), a.clone(), b, a]);
    let scopes: Vec<_> = shown(&*view)
        .into_iter()
        .filter(|text| text.starts_with("i@"))
        .collect();
    assert_eq!(scopes, ["i@a0", "i@a0", "i@b0", "i@a0"]);
    LOG.take();
}

#[component(inherits VerticalLayout)]
struct SingleContents {
    #[bindable]
    vm: Rc<Node>,
    #[prop(default = None)]
    d: Option<String>,
    #[prop(default = true)]
    b: bool,
    #[prop(default = vec![1])]
    xs: Vec<i32>,
    body: view! {
        if let Some(c) = vm.child {
            for x in xs {
                ContentControl {
                    if b { Fixed { l: format!("{x}{}", c.name) } } else { Fixed { l: "no" } }
                }
            }
        }
        for x in xs {
            ContentControl {
                if let Some(e) = vm.child {
                    if let Some(k) = d { Fixed { l: format!("{}{k}", e.name) } } else { Fixed { l: "-" } }
                } else {
                    Fixed { l: format!("{x}none") }
                }
            }
            ContentControl { if let Some(q) = d { Label { l: q } } else { Label { l: "n" } } }
        }
    },
}

#[component]
impl SingleContents {}

/// The arm around a single content in a row may close.
#[test]
fn a_single_content_in_a_row_follows_the_arms_around_it() {
    let vm = node("vm");
    let view = SingleContents::new(vm.clone());
    for name in ["a", "b"] {
        vm.set_child(Some(node(name)));
        view.set_d(Some("k".to_string()));
        let expected = [
            format!("fixed 1{name}"),
            format!("fixed {name}k"),
            "k@default0".to_string(),
        ];
        assert_eq!(shown(&*view), expected);
        vm.set_child(None);
        assert_eq!(shown(&*view), ["fixed 1none", "k@default0"]);
        view.set_d(None);
        assert_eq!(shown(&*view), ["fixed 1none", "n@default0"]);
    }
    LOG.take();
}

/// The content of a single-content host may remove the row it enters.
#[test]
fn a_single_content_that_removes_its_row_is_unmounted() {
    for trigger in ["+a", "-n"] {
        let view = SingleContents::new(node("vm"));
        let weak = Rc::downgrade(&view);
        on_event(move |event| {
            if event == trigger {
                weak.upgrade().unwrap().set_xs(Vec::new());
            }
        });
        view.set_d(Some("a".to_string()));
        HOOK.set(None);
        let log = LOG.take();
        assert!(shown(&*view).is_empty(), "{trigger}");
        for label in ["a", "n"] {
            let count = |sign| {
                log.iter()
                    .filter(|e| **e == format!("{sign}{label}"))
                    .count()
            };
            // "n" entered before the log was started.
            let entered = count('+') + usize::from(label == "n");
            assert_eq!(entered, count('-'), "{trigger}: {log:?}");
        }
    }
}

#[component(inherits VerticalLayout)]
struct ElseReceivers {
    #[bindable]
    vm: Rc<Node>,
    body: view! {
        if let Some(c) = vm.child {
            if let Some(g) = c.child { Fixed { l: g.name } } else { Fixed { l: c.name } }
        }
        if let Some(e) = vm.child {
            match e.child { Some(f) => { Fixed { l: f.name } } None => { Fixed { l: e.name } } }
        }
        if let Some(h) = vm.child {
            ContentControl {
                if let Some(i) = h.child { Fixed { l: i.name } } else { Fixed { l: h.name } }
            }
        }
    },
}

#[component]
impl ElseReceivers {}

#[test]
fn a_fixed_input_of_an_else_arm_follows_the_arm_around_it() {
    let vm = node("vm");
    let view = ElseReceivers::new(vm.clone());
    for name in ["a", "b", "c"] {
        vm.set_child(Some(node(name)));
        assert_eq!(shown(&*view), vec![format!("fixed {name}"); 3]);
    }
}

#[component(inherits VerticalLayout)]
struct LeavingContents {
    #[prop(default = None)]
    d: Option<String>,
    #[prop(default = true)]
    b: bool,
    #[prop(default = vec![1, 2])]
    xs: Vec<i32>,
    body: view! {
        for x in xs {
            if b {
                ContentControl {
                    if let Some(k) = d { Label { l: k } } else { Label { l: format!("{x}") } }
                }
            } else {
                Label { l: "n" }
            }
        }
    },
}

#[component]
impl LeavingContents {}

/// The collection may change while an arm of a row is built and the arm it replaces is updated.
#[test]
fn a_row_removed_during_its_own_update_unmounts_everything() {
    let view = LeavingContents::new();
    let weak = Rc::downgrade(&view);
    let built = std::cell::Cell::new(0);
    on_event(move |event| {
        let view = weak.upgrade().unwrap();
        if event == "+n" && built.replace(built.get() + 1) == 1 {
            view.set_d(Some("d".to_string()));
        } else if event == "-2" {
            view.set_xs(vec![5, 6]);
        }
    });
    view.set_b(false);
    HOOK.set(None);
    let log = LOG.take();
    assert_eq!(shown(&*view), ["n@default0", "n@default0"]);
    let entered = log.iter().filter(|event| event.starts_with('+')).count();
    // The labels "1" and "2" entered before the log was started.
    assert_eq!(2 + entered - (log.len() - entered), 2, "{log:?}");
}
