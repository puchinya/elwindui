//! Issue #462: an element that a dynamic region builds may change what the view reads. The view
//! ends up with the latest value everywhere, whether that happens while the view is built or later.
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::component;
use elwindui::core::ui::{ControlExt as _, LayoutExt as _, UIElementExt};
use elwindui::ui::{TextBlock, VerticalLayout};
use std::cell::RefCell;
use std::rc::Rc;

thread_local! {
    static UPDATES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// The texts of the elements; a loader shows nothing.
fn shown(children: &[Rc<dyn UIElementExt>]) -> Vec<String> {
    children
        .iter()
        .flat_map(|child| {
            if let Some(block) = child.as_any().downcast_ref::<TextBlock>() {
                vec![block.text.borrow().to_string()]
            } else if let Some(show) = child.as_any().downcast_ref::<Show>() {
                shown(&show.children().to_vec())
            } else if let Some(layout) = child.as_any().downcast_ref::<VerticalLayout>() {
                shown(&layout.children().to_vec())
            } else {
                Vec::new()
            }
        })
        .collect()
}

#[elwindui::viewmodel]
mod models {
    pub struct Model {
        #[observable(default = "init".to_string())]
        label: String,
        #[observable(default = false)]
        on: bool,
        #[observable(default = vec![])]
        rows: Vec<i32>,
        #[observable(default = None)]
        extra: Option<i32>,
        #[observable(default = 0)]
        loads: i32,
        #[observable(default = 0)]
        stage: i32,
        #[observable(default = false)]
        first: bool,
        #[observable(default = false)]
        second: bool,
    }
}

#[component(inherits VerticalLayout)]
struct Show {
    #[prop(default = String::from("show"))]
    note: String,
    body: view! {
        on_update(note): { UPDATES.with_borrow_mut(|updates| updates.push(format!("{note}"))); }
        TextBlock { text: note }
    },
}

#[component]
impl Show {}

/// Changes the label every time one is built.
#[component(inherits VerticalLayout)]
struct Loader {
    #[bindable]
    model: Rc<Model>,
    #[param]
    by: i32,
    body: view! {
        on_mount { load(&self.model(), self.by()); }
    },
}

#[component]
impl Loader {}

fn load(model: &Rc<Model>, by: i32) {
    model.set_loads(model.loads() + by);
    model.set_label(format!("load{}", model.loads()));
}

#[component(inherits VerticalLayout)]
struct Page {
    #[bindable]
    model: Rc<Model>,
    #[param]
    shared: Rc<Model>,
    #[param]
    by: i32,
    body: view! {
        TextBlock { text: model.label }
        if model.on {
            VerticalLayout {
                Show { note: model.label }
                Loader { model: shared, by: by }
                Show { note: model.label }
            }
            Loader { model: shared, by: by }
        }
        for row in model.rows {
            Show { note: format!("{row}{}", model.label) }
            Loader { model: shared, by: by }
        }
        if let Some(value) = model.extra {
            Show { note: format!("{value}{}", model.label) }
            Loader { model: shared, by: by }
        }
    },
}

#[component]
impl Page {}

#[component(inherits Control)]
struct Templated {
    #[bindable]
    model: Rc<Model>,
    #[param]
    shared: Rc<Model>,
    #[param]
    by: i32,
    template: template_view!(|control: Self| {
        VerticalLayout {
            TextBlock { text: control.model.label }
            if control.model.on {
                VerticalLayout {
                    Show { note: control.model.label }
                    Loader { model: control.shared, by: control.by }
                    Show { note: control.model.label }
                }
                Loader { model: control.shared, by: control.by }
            }
            for row in control.model.rows {
                Show { note: format!("{row}{}", control.model.label) }
                Loader { model: control.shared, by: control.by }
            }
            if let Some(value) = control.model.extra {
                Show { note: format!("{value}{}", control.model.label) }
                Loader { model: control.shared, by: control.by }
            }
        }
    }),
}

#[component]
impl Templated {}

fn open_everything(model: &Rc<Model>) {
    model.set_on(true);
    model.set_rows(vec![1, 2]);
    model.set_extra(Some(7));
}

/// Two loaders in the branch, one in each row and one in the `if let`.
const EVERYTHING: [&str; 6] = ["load5", "load5", "load5", "1load5", "2load5", "7load5"];

/// `new` builds the view, and returns what shows it.
fn check<F: Fn() -> Vec<String>>(new: impl Fn(&Rc<Model>) -> F) {
    // Open from the start: the changes arrive while the view is built.
    let model = Model::new();
    open_everything(&model);
    let view = new(&model);
    assert_eq!(view(), EVERYTHING);
    model.set_label("later".into());
    assert_eq!(
        view(),
        ["later", "later", "later", "1later", "2later", "7later"]
    );

    // Opened afterwards, one region after another.
    let model = Model::new();
    let view = new(&model);
    model.set_on(true);
    assert_eq!(view(), ["load2", "load2", "load2"]);
    model.set_rows(vec![1, 2]);
    assert_eq!(view(), ["load4", "load4", "load4", "1load4", "2load4"]);
    model.set_extra(Some(7));
    assert_eq!(view(), EVERYTHING);
    model.set_on(false);
    assert_eq!(view(), ["load5", "1load5", "2load5", "7load5"]);
}

#[test]
fn a_view_shows_what_its_regions_changed() {
    check(|model| {
        let page = Page::new(model.clone(), model.clone(), 1);
        move || shown(&page.children().to_vec())
    });
}

#[test]
fn a_template_shows_what_its_regions_changed() {
    check(|model| {
        let control = Templated::new(model.clone(), model.clone(), 1);
        control.apply_template();
        move || shown(&[control.__template_root().expect("the template is applied")])
    });
}

/// Moves the model to stage `to`.
#[component(inherits VerticalLayout)]
struct Step {
    #[bindable]
    model: Rc<Model>,
    #[param]
    to: i32,
    body: view! {
        on_mount { step(&self.model(), self.to()); }
    },
}

#[component]
impl Step {}

fn step(model: &Rc<Model>, to: i32) {
    model.set_stage(to);
    model.set_first(to >= 1);
    model.set_second(to >= 2);
}

/// Each step opens the region before it.
#[component(inherits Control)]
struct ChainTemplate {
    #[bindable]
    model: Rc<Model>,
    #[param]
    shared: Rc<Model>,
    template: template_view!(|control: Self| {
        VerticalLayout {
            TextBlock { text: format!("{}", control.model.stage) }
            if control.model.second { Step { model: control.shared, to: 3 } }
            if control.model.first { Step { model: control.shared, to: 2 } }
            Step { model: control.shared, to: 1 }
        }
    }),
}

#[component]
impl ChainTemplate {}

#[test]
fn a_template_is_built_until_nothing_changes() {
    let model = Model::new();
    let control = ChainTemplate::new(model.clone(), model.clone());
    control.apply_template();
    let root = control.__template_root().expect("the template is applied");
    assert_eq!(shown(&[root]), ["3"]);
}

/// The base changes its own property in `on_mount`.
#[component(inherits VerticalLayout)]
struct SelfSetting {
    #[prop(default = String::from("default"))]
    note: String,
    body: view! {
        on_mount { self.set_note("own".to_string()); }
        Show { note: note }
    },
}

#[component]
impl SelfSetting {}

#[component(inherits crate::SelfSetting)]
struct SelfSettingLeaf {
    body: view! { Show { note: note } },
}

#[component]
impl SelfSettingLeaf {}

#[test]
fn a_change_the_live_subscription_applied_is_not_applied_again() {
    UPDATES.take();
    let leaf = SelfSettingLeaf::new();
    assert_eq!(shown(&leaf.children().to_vec()), ["own", "own"]);
    assert_eq!(UPDATES.take(), ["own", "own"], "one update for each Show");
}

/// Every row it builds makes the model produce new rows.
#[component(inherits VerticalLayout)]
struct Renewing {
    #[bindable]
    model: Rc<Model>,
    body: view! {
        on_mount { renew(&self.model()); }
    },
}

#[component]
impl Renewing {}

fn renew(model: &Rc<Model>) {
    model.set_rows(vec![]);
    model.set_rows(vec![1]);
}

#[component(inherits VerticalLayout)]
struct Endless {
    #[bindable]
    model: Rc<Model>,
    #[param]
    shared: Rc<Model>,
    body: view! {
        for row in model.rows { Renewing { model: shared } }
    },
}

#[component]
impl Endless {}

#[test]
#[should_panic(expected = "a view never settles")]
fn a_view_that_never_settles_says_so() {
    let model = Model::new();
    let _view = Endless::new(model.clone(), model.clone());
    model.set_rows(vec![1]);
}

/// Gives its base a value of its own, and opens a region that changes that value.
#[component(inherits crate::Show)]
struct Middle {
    #[bindable]
    model: Rc<Model>,
    #[param]
    shared: Rc<Model>,
    body: view! {
        note: format!("middle-{}", model.label)
        if model.on { Loader { model: shared, by: 1 } }
    },
}

#[component]
impl Middle {}

#[component(inherits crate::Middle)]
struct Leaf {
    #[bindable]
    own: Rc<Model>,
    body: view! { note: format!("leaf-{}", own.label) },
}

#[component]
impl Leaf {}

#[component(inherits VerticalLayout)]
struct Outer {
    #[bindable]
    own: Rc<Model>,
    #[param]
    model: Rc<Model>,
    #[param]
    shared: Rc<Model>,
    body: view! {
        Middle { note: format!("use-{}", own.label), model: model, shared: shared }
    },
}

#[component]
impl Outer {}

#[test]
fn an_outer_value_that_changes_with_the_inner_one_stays_in_effect() {
    let model = Model::new();
    let leaf = Leaf::new(model.clone(), model.clone(), model.clone());
    model.set_label("plain".into());
    assert_eq!(leaf.note(), "leaf-plain");
    model.set_on(true);
    assert_eq!(leaf.note(), "leaf-load1");

    let model = Model::new();
    let outer = Outer::new(model.clone(), model.clone(), model.clone());
    let note = || {
        let children = outer.children().to_vec();
        let middle = children[0].as_any().downcast_ref::<Middle>();
        middle.expect("a Middle").note()
    };
    model.set_label("plain".into());
    assert_eq!(note(), "use-plain");
    model.set_on(true);
    assert_eq!(note(), "use-load1");
}

type Close = Rc<dyn Fn()>;

thread_local! {
    static CLOSE: RefCell<Option<Close>> = const { RefCell::new(None) };
    static MOUNTS: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
}

fn note_mount(event: &'static str) {
    MOUNTS.with_borrow_mut(|mounts| mounts.push(event));
}

/// Ends the view that holds it as soon as it is mounted.
#[component(inherits VerticalLayout)]
struct Closer {
    body: view! {
        on_mount {
            note_mount("+closer");
            let close = CLOSE.take();
            if let Some(close) = close { close(); }
        }
        on_unmount { note_mount("-closer"); }
    },
}

#[component]
impl Closer {}

#[component(inherits VerticalLayout)]
struct Counted {
    body: view! {
        on_mount { note_mount("+counted"); }
        on_unmount { note_mount("-counted"); }
    },
}

#[component]
impl Counted {}

#[component(inherits VerticalLayout)]
struct Closing {
    #[bindable]
    model: Rc<Model>,
    body: view! {
        if model.on { Closer {} Counted {} }
        if model.on { Counted {} }
        if model.first { Counted {} }
    },
}

#[component]
impl Closing {}

#[component(inherits Control)]
struct ClosingTemplate {
    #[bindable]
    model: Rc<Model>,
    template: template_view!(|control: Self| {
        VerticalLayout {
            if control.model.on { Closer {} Counted {} }
            if control.model.on { Counted {} }
            if control.model.first { Counted {} }
        }
    }),
}

#[component]
impl ClosingTemplate {}

#[component(inherits Control)]
struct ClosingContent {
    #[bindable]
    model: Rc<Model>,
    template: template_view!(|control: Self| {
        VerticalLayout {
            ContentControl {
                if control.model.on { Closer {} } else { VerticalLayout {} }
            }
            if control.model.first { Counted {} }
        }
    }),
}

#[component]
impl ClosingContent {}

/// What a refresh mounts and unmounts when one of the elements it builds ends the view.
fn closed_while_refreshed(model: &Rc<Model>, view: Rc<dyn UIElementExt>) -> Vec<&'static str> {
    let changed = Rc::clone(model);
    CLOSE.set(Some(Rc::new(move || {
        changed.set_first(true);
        elwindui::core::ui::unmount_subtree(&view);
    })));
    model.set_on(true);
    let mut mounts = MOUNTS.take();
    mounts.sort_unstable();
    mounts
}

#[test]
fn a_view_that_ends_while_it_is_refreshed_leaves_nothing_mounted() {
    // The region being built is finished, and unmounted; nothing after it is built.
    let expected = ["+closer", "+counted", "-closer", "-counted"];
    let model = Model::new();
    let view = Closing::new(model.clone());
    assert_eq!(closed_while_refreshed(&model, view), expected);

    let model = Model::new();
    let view = ClosingTemplate::new(model.clone());
    view.apply_template();
    assert_eq!(closed_while_refreshed(&model, view), expected);

    let model = Model::new();
    let view = ClosingContent::new(model.clone());
    view.apply_template();
    assert_eq!(closed_while_refreshed(&model, view), ["+closer", "-closer"]);
}
