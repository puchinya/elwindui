//! Issue #464: a view reads an inherited `#[bindable]` as it reads one of its own.
#![cfg(feature = "backend-appkit")]
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use std::rc::Rc;

use elwindui::component;
use elwindui::core::environment::{EnvironmentContext, application_environment};
use elwindui::core::ui::{UIElementExt, ViewBuildContext};
use elwindui::ui::TextBlock;
use elwindui_external_component_fixture as external;
use elwindui_external_component_fixture::ExternalEntry;

#[elwindui::viewmodel]
mod items {
    pub struct Item {
        #[observable(default = "item".to_string())]
        name: String,
    }
}

#[elwindui::viewmodel]
mod models {
    use super::Item;
    use std::rc::Rc;
    pub struct Model {
        #[observable(default = "init".to_string())]
        label: String,
        #[observable(default = false)]
        open: bool,
        #[observable(default = vec![1])]
        lines: Vec<i32>,
        #[observable(default = Item::new())]
        item: Rc<Item>,
        #[observable(default = None)]
        selected: Option<Rc<Item>>,
    }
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

#[component(inherits VerticalLayout)]
struct Base {
    #[bindable]
    model: Rc<Model>,
    #[prop(default = "-".to_string())]
    note: String,
    body: view! { TextBlock { text: format!("{note}/{}", model.label) } },
}

#[component]
impl Base {}

#[component(inherits crate::Base)]
struct Reads {
    #[prop(default = vec![1, 2])]
    rows: Vec<i32>,
    body: view! {
        note: model.label
        TextBlock { text: model.label }
        TextBlock { text: format!("f-{}", model.label) }
        TextBlock { text: once!(model.label) }
        if model.open { TextBlock { text: format!("open-{}", model.label) } }
        match model.lines.len() {
            0 => { TextBlock { text: "empty" } }
            _ => { TextBlock { text: "lines" } }
        }
        for line in model.lines { TextBlock { text: format!("{line}-{}", model.label) } }
        TextBlock { text: model.item.name }
        if let Some(item) = model.selected { TextBlock { text: format!("s-{}", item.name) } }
    },
}

#[component]
impl Reads {}

#[test]
fn every_read_of_an_inherited_bindable_follows_it() {
    let model = Model::new();
    let view = Reads::new(model.clone());
    assert_eq!(
        shown(&*view),
        [
            "init/init",
            "init",
            "f-init",
            "init",
            "lines",
            "1-init",
            "item"
        ]
    );
    model.set_label("x".into());
    model.set_open(true);
    assert_eq!(
        shown(&*view),
        ["x/x", "x", "f-x", "init", "open-x", "lines", "1-x", "item"]
    );
    model.set_lines(vec![]);
    model.item().set_name("renamed".into());
    let item = Item::new();
    model.set_selected(Some(item.clone()));
    item.set_name("sel".into());
    assert_eq!(
        shown(&*view),
        [
            "x/x", "x", "f-x", "init", "open-x", "empty", "renamed", "s-sel"
        ]
    );
    model.set_item(item);
    model.set_open(false);
    assert_eq!(
        shown(&*view),
        ["x/x", "x", "f-x", "init", "empty", "sel", "s-sel"]
    );
}

/// A level without a view between the declaration and the read.
#[component(inherits crate::Base)]
struct Viewless {}

#[component]
impl Viewless {}

#[component(inherits crate::Viewless)]
struct AboveViewless {
    body: view! { note: format!("v-{}", model.label) TextBlock { text: model.label } },
}

#[component]
impl AboveViewless {}

/// Two levels read it.
#[component(inherits crate::Reads)]
struct TwoLevels {
    body: view! { TextBlock { text: format!("leaf-{}", model.label) } },
}

#[component]
impl TwoLevels {}

/// The middle level gives the base its model, so `model` is no input of what inherits it.
#[component(inherits crate::Base)]
struct SetsModel {
    #[bindable]
    source: Rc<Model>,
    body: view! { model: source },
}

#[component]
impl SetsModel {}

#[component(inherits crate::SetsModel)]
struct AboveSetsModel {
    body: view! { TextBlock { text: format!("{}={}", model.label, source.label) } },
}

#[component]
impl AboveSetsModel {}

/// Hand-written storage between the declaration and the read.
#[component(inherits crate::Base)]
#[constructor_inputs(model)]
pub struct HandWritten {}

#[component]
impl HandWritten {
    fn construct(model: Rc<Model>) -> Self {
        Self {
            base: Base::construct(model),
        }
    }
}

#[component(inherits crate::HandWritten)]
struct AboveHandWritten {
    body: view! { TextBlock { text: format!("h-{}", model.label) } },
}

#[component]
impl AboveHandWritten {}

#[test]
fn an_inherited_bindable_is_read_from_any_level() {
    let model = Model::new();
    let above = AboveViewless::new(model.clone());
    let two = TwoLevels::new(model.clone());
    let set = AboveSetsModel::new(model.clone());
    let hand = AboveHandWritten::new(model.clone());
    let last = |view: &TwoLevels| shown(view).pop();
    assert_eq!(shown(&*above), ["v-init/init", "init"]);
    assert_eq!(last(&two).as_deref(), Some("leaf-init"));
    assert_eq!(shown(&*set), ["-/init", "init=init"]);
    assert_eq!(shown(&*hand), ["-/init", "h-init"]);
    model.set_label("x".into());
    assert_eq!(shown(&*above), ["v-x/x", "x"]);
    assert_eq!(last(&two).as_deref(), Some("leaf-x"));
    assert_eq!(shown(&*set), ["-/x", "x=x"]);
    assert_eq!(shown(&*hand), ["-/x", "h-x"]);
}

/// An own field and a `for` item of the same name come first.
#[component(inherits crate::Base)]
struct Shadows {
    #[prop(default = vec![Item::new()])]
    items: Vec<Rc<Item>>,
    body: view! { for model in items { TextBlock { text: model.name } } },
}

#[component]
impl Shadows {}

#[test]
fn a_row_item_of_the_same_name_comes_first() {
    let model = Model::new();
    let view = Shadows::new(model.clone());
    view.items()[0].set_name("row".into());
    model.set_label("x".into());
    assert_eq!(shown(&*view), ["-/x", "row"]);
}

/// Handlers, hooks and settings use the inherited model too.
#[component(inherits crate::Base)]
struct Writes {
    body: view! {
        on_mount { model.set_label("mounted".to_string()); }
        TextArea { text <=> model.label }
        TextBlock { text: model.label }
    },
}

#[component]
impl Writes {}

#[component(inherits Control)]
struct TemplateBase {
    #[bindable]
    model: Rc<Model>,
    #[prop(default = "-".to_string())]
    title: String,
    template: template_view!(|control: Self| {
        TextBlock {
            text: control.model.label,
        }
    }),
}

#[component]
impl TemplateBase {}

#[component(inherits crate::TemplateBase)]
struct TemplateReads {
    body: view! { title: model.label },
    template: template_view!(|control: Self| {
        VerticalLayout {
            TextBlock { text: format!("t-{}", control.model.label) }
            if control.model.open { TextBlock { text: "open" } }
        }
    }),
}

#[component]
impl TemplateReads {}

#[test]
fn hooks_two_way_values_and_templates_use_it() {
    let model = Model::new();
    let view = Writes::new(model.clone());
    assert_eq!(model.label(), "mounted");
    assert_eq!(shown(&*view), ["-/mounted", "mounted"]);

    let model = Model::new();
    let view = TemplateReads::new(model.clone());
    {
        use elwindui::core::ui::ControlExt as _;
        view.apply_template();
    }
    assert_eq!(shown(&*view), ["t-init"]);
    model.set_label("x".into());
    model.set_open(true);
    assert_eq!(shown(&*view), ["t-x", "open"]);
    assert_eq!(view.title(), "x");
}

/// Reports each update of its text.
#[component(inherits VerticalLayout)]
struct Reports {
    #[param]
    tag: String,
    #[prop(default = String::new())]
    value: String,
    body: view! {
        on_update(value): { report(format!("{tag}={value}")); }
        TextBlock { text: value }
    },
}

#[component]
impl Reports {}

thread_local! {
    static REPORTS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(vec![]) };
}

fn report(text: String) {
    REPORTS.with_borrow_mut(|reports| reports.push(text));
}

#[component(inherits VerticalLayout)]
struct ReportsBase {
    #[bindable]
    model: Rc<Model>,
    #[prop(default = "-".to_string())]
    outer: String,
    body: view! {
        Reports { tag: "base", value: model.label }
        TextBlock { text: outer }
    },
}

#[component]
impl ReportsBase {}

#[component(inherits crate::ReportsBase)]
struct ReportsLeaf {
    body: view! { outer: "inner" Reports { tag: "leaf", value: model.label } },
}

#[component]
impl ReportsLeaf {}

#[component(inherits VerticalLayout)]
struct UsesReportsLeaf {
    #[bindable]
    model: Rc<Model>,
    body: view! { ReportsLeaf { model: model, outer: "use" } },
}

#[component]
impl UsesReportsLeaf {}

#[test]
fn each_level_updates_once_and_leaves_an_outer_value() {
    let model = Model::new();
    let view = UsesReportsLeaf::new(model.clone());
    assert_eq!(shown(&*view), ["init", "use", "init"]);
    REPORTS.take();
    model.set_label("x".into());
    let mut reports = REPORTS.take();
    reports.sort();
    assert_eq!(reports, ["base=x", "leaf=x"]);
    assert_eq!(shown(&*view), ["x", "use", "x"]);
}

/// A change made while the view is being built reaches what is already built.
#[component(inherits VerticalLayout)]
struct Changes {
    #[bindable]
    model: Rc<Model>,
    body: view! {
        on_mount { model.set_label("late".to_string()); model.set_open(true); }
        TextBlock { text: "changes" }
    },
}

#[component]
impl Changes {}

#[component(inherits crate::Base)]
struct BuildsChanges {
    body: view! {
        TextBlock { text: model.label }
        if model.open { TextBlock { text: "open" } }
        Changes { model: model }
    },
}

#[component]
impl BuildsChanges {}

#[test]
fn a_change_during_the_build_is_not_lost() {
    let view = BuildsChanges::new(Model::new());
    assert_eq!(shown(&*view), ["-/late", "late", "open", "changes"]);
}

#[test]
fn no_subscription_outlives_the_view() {
    let model = Model::new();
    let view = Reads::__new_unmounted(model.clone());
    ReadsExt::mount(&*view, application_environment());
    UIElementExt::unmount(&*view);
    let before = shown(&*view);
    model.set_label("x".into());
    model.set_open(true);
    assert_eq!(shown(&*view), before);

    drop(view);

    let view = Reads::new(model.clone());
    let weak = Rc::downgrade(&view);
    drop(view);
    assert!(weak.upgrade().is_none());
    model.set_label("y".into());
    let model_only = Rc::downgrade(&model);
    drop(model);
    assert!(model_only.upgrade().is_none());
}

#[component(inherits external::ExternalEntryCard)]
struct ReadsExternal {
    body: view! {
        title: entry.label
        TextBlock { text: format!("f-{}", entry.label) }
        if entry.open { TextBlock { text: entry.label } }
        for line in entry.lines { TextBlock { text: format!("{line}") } }
    },
}

#[component]
impl ReadsExternal {}

#[component(inherits crate::ReadsExternal)]
struct AboveReadsExternal {
    body: view! { TextBlock { text: entry.label } },
}

#[component]
impl AboveReadsExternal {}

/// The other crate's component sets `entry` itself.
#[component(inherits external::ExternalOwnEntryCard)]
struct AboveExternalSetsEntry {
    body: view! { TextBlock { text: format!("{}={}", entry.label, own_entry.label) } },
}

#[component]
impl AboveExternalSetsEntry {}

#[test]
fn a_bindable_of_another_crate_is_read_the_same_way() {
    let entry = ExternalEntry::new();
    let view = AboveReadsExternal::new(entry.clone(), None);
    assert_eq!(
        shown(&*view),
        ["init/None/1/init/None", "f-init", "1", "init"]
    );
    entry.set_label("x".into());
    entry.set_open(true);
    entry.set_lines(vec![2, 3]);
    assert_eq!(
        shown(&*view),
        ["x/None/1/x/None", "f-x", "x", "2", "3", "x"]
    );

    let view = AboveExternalSetsEntry::new(entry.clone());
    entry.set_label("y".into());
    assert_eq!(shown(&*view), ["y/Some(\"own\")/1/-/None", "y=y"]);
}

fn tap(element: &Rc<dyn UIElementExt>) {
    use elwindui::core::input::{KeyModifiers, RoutedEventArgs, TappedEventArgs};
    let args = TappedEventArgs {
        position: elwindui::core::base::Point { x: 0.0, y: 0.0 },
        modifiers: KeyModifiers::default(),
    };
    let routed = RoutedEventArgs::default();
    elwindui::core::ui::dispatch_routed(element, "on_tapped", &args, &routed);
}

#[component(inherits crate::Base)]
struct RowHandlers {
    body: view! {
        for line in model.lines {
            TextBlock {
                text: format!("{line}"),
                on_tapped: |_| { model.set_label(format!("tapped {line}")); }
            }
        }
    },
}

#[component]
impl RowHandlers {}

/// The middle component sets `model`, so `model` is no input of the leaf.
#[component(inherits crate::Base)]
struct SetsRowModel {
    #[bindable]
    source: Rc<Model>,
    body: view! { model: source },
}

#[component]
impl SetsRowModel {}

#[component(inherits crate::SetsRowModel)]
struct RowHandlersAbove {
    body: view! {
        for line in model.lines {
            TextBlock {
                text: format!("{line}"),
                on_tapped: |_| { model.set_label(format!("tapped {line}")); }
            }
        }
    },
}

#[component]
impl RowHandlersAbove {}

#[component(inherits external::ExternalEntryCard)]
struct ExternalRowHandlers {
    body: view! {
        for line in entry.lines {
            TextBlock {
                text: format!("{line}"),
                on_tapped: |_| { entry.set_label(format!("tapped {line}")); }
            }
        }
    },
}

#[component]
impl ExternalRowHandlers {}

#[test]
fn a_row_handler_reads_an_inherited_bindable() {
    let model = Model::new();
    let view = RowHandlers::new(model.clone());
    tap(&view.visual_children()[1]);
    assert_eq!(model.label(), "tapped 1");

    let model = Model::new();
    let view = RowHandlersAbove::new(model.clone());
    model.set_lines(vec![1, 2]);
    tap(&view.visual_children()[2]);
    assert_eq!(model.label(), "tapped 2");

    let entry = ExternalEntry::new();
    let view = ExternalRowHandlers::new(entry.clone(), None);
    tap(&view.visual_children()[1]);
    assert_eq!(entry.label(), "tapped 1");
}

fn first_text(element: &Rc<dyn UIElementExt>) -> Rc<dyn UIElementExt> {
    if element.as_any().is::<TextBlock>() {
        return element.clone();
    }
    first_text(&element.visual_children()[0])
}

fn open_popup(element: &Rc<dyn UIElementExt>) -> Rc<dyn UIElementExt> {
    let popup = element.context_popup().expect("a declared popup");
    let context = ViewBuildContext {
        owner: Rc::downgrade(element),
        environment: EnvironmentContext::root(),
    };
    popup.build(context).expect("the owner is alive")
}

#[component(inherits crate::RowHandlersAbove)]
struct Popup {
    body: view! {
        TextBlock {
            text: "target",
            context_popup: view! {
                VerticalLayout {
                    TextBlock { text: model.label, on_tapped: |_| { model.set_open(true); } }
                    TextBlock { text: format!("f-{}-{note}", model.label) }
                    if model.open { TextBlock { text: "open" } }
                }
            }
        }
    },
}

#[component]
impl Popup {}

#[component(inherits external::ExternalEntryCard)]
struct ExternalPopup {
    body: view! {
        TextBlock {
            text: "target",
            context_popup: view! {
                VerticalLayout {
                    TextBlock { text: entry.label, on_tapped: |_| { note = "set".to_string(); } }
                    TextBlock { text: format!("f-{}", entry.label) }
                    TextBlock { text: note }
                    TextBlock { text: format!("{note}/{title}") }
                }
            }
        }
    },
}

#[component]
impl ExternalPopup {}

/// A popup follows what its component inherits, wherever that is declared.
#[test]
fn a_deferred_view_reads_what_its_component_inherits() {
    let model = Model::new();
    let view = Popup::new(model.clone());
    let popup = open_popup(view.visual_children().last().unwrap());
    assert_eq!(texts(&popup), ["init", "f-init--"]);
    tap(&first_text(&popup));
    model.set_label("x".into());
    assert_eq!(texts(&popup), ["x", "f-x--", "open"]);

    let entry = ExternalEntry::new();
    let view = ExternalPopup::new(entry.clone(), None);
    let popup = open_popup(view.visual_children().last().unwrap());
    assert_eq!(texts(&popup), ["init", "f-init", "card", "card/card"]);
    entry.set_label("x".into());
    tap(&first_text(&popup));
    assert_eq!(texts(&popup), ["x", "f-x", "set", "set/card"]);
}

/// The name of an inherited `#[bindable]` that the view neither reads nor passes on is free to use.
#[component(inherits crate::SetsRowModel)]
struct ReusesTheName {
    #[bindable]
    other: Rc<Model>,
    body: view! {
        if let Some(model) = other.selected { TextBlock { text: model.name } }
        for model in other.lines { TextBlock { text: format!("{model}") } }
    },
}

#[component]
impl ReusesTheName {}

#[test]
fn a_binding_may_take_the_name_of_an_unread_inherited_bindable() {
    let other = Model::new();
    let view = ReusesTheName::new(Model::new(), other.clone());
    assert_eq!(shown(&*view), ["-/init", "1"]);
    other.set_selected(Some(Item::new()));
    assert_eq!(shown(&*view), ["-/init", "item", "1"]);
}
