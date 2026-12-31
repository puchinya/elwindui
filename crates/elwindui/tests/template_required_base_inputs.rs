//! Issue #462 (from #382): a component with a `template:` takes over its base's required
//! `#[param]`s and `#[bindable]`s as constructor inputs, as a component with a `body:` does.
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::component;
use elwindui::core::ui::UIElementExt;
use elwindui::ui::TextBlock;
use elwindui_external_component_fixture::RequiredExternalCardExt as _;
use std::rc::Rc;

#[elwindui::viewmodel]
mod labels {
    struct Labels {
        #[observable(default = "a".to_string())]
        label: String,
    }
}

fn template_text(view: &impl elwindui::core::ui::ControlExt) -> String {
    view.apply_template();
    let root: Rc<dyn UIElementExt> = view.__template_root().expect("the template is applied");
    root.as_any()
        .downcast_ref::<TextBlock>()
        .expect("the template root is a TextBlock")
        .text
        .borrow()
        .to_string()
}

#[component(inherits Control)]
struct Card {
    #[param]
    shell: String,
    #[prop(default = 1)]
    count: i32,
    template: template_view!(|card: Self| {
        TextBlock {
            text: format!("{}:{}", card.shell, card.count),
        }
    }),
}

#[component]
impl Card {}

#[component(inherits crate::Card)]
struct NamedCard {
    #[param]
    name: String,
    template: template_view!(|card: Self| {
        TextBlock {
            text: format!("{}/{}/{}", card.shell, card.name, card.count),
        }
    }),
}

#[component]
impl NamedCard {}

#[test]
fn a_template_component_takes_over_the_bases_required_param() {
    let card = NamedCard::new("shell".to_string(), "name".to_string());
    assert_eq!(template_text(&*card), "shell/name/1");
}

#[component(inherits Control)]
struct Bound {
    #[param]
    title: String,
    #[bindable]
    vm: Rc<Labels>,
    #[prop(default = String::new())]
    summary: String,
    template: template_view!(|bound: Self| {
        TextBlock {
            text: format!("{}:{}:{}", bound.title, bound.vm.label, bound.summary),
        }
    }),
}

#[component]
impl Bound {}

/// Mentions neither input; its template is its own.
#[component(inherits crate::Bound)]
struct Silent {
    #[param]
    extra: i32,
    template: template_view!(|silent: Self| {
        TextBlock {
            text: format!("extra {}", silent.extra),
        }
    }),
}

#[component]
impl Silent {}

#[component(inherits crate::Bound)]
struct Reader {
    template: template_view!(|reader: Self| {
        TextBlock {
            text: format!("{}+{}", reader.title, reader.vm.label),
        }
    }),
}

#[component]
impl Reader {}

/// Sets one input itself and names the other explicitly, from its settings.
#[component(inherits crate::Bound)]
struct Titled {
    body: view! {
        title: "fixed"
        vm: vm
        summary: "settings"
    },
    template: template_view!(|titled: Self| {
        TextBlock {
            text: format!("{}|{}|{}", titled.title, titled.vm.label, titled.summary),
        }
    }),
}

#[component]
impl Titled {}

/// Two template levels below the declaring one.
#[component(inherits crate::Silent)]
struct Leaf {
    #[param]
    last: bool,
    template: template_view!(|leaf: Self| {
        TextBlock {
            text: format!("{}/{}/{}", leaf.title, leaf.extra, leaf.last),
        }
    }),
}

#[component]
impl Leaf {}

#[component(inherits elwindui_external_component_fixture::RequiredExternalCard)]
struct ExternalCard {
    #[param]
    own: i32,
    template: template_view!(|card: Self| {
        TextBlock {
            text: format!("external {}", card.own),
        }
    }),
}

#[component]
impl ExternalCard {}

#[component(inherits crate::ExternalCard)]
struct ExternalLeaf {
    template: template_view!(|card: Self| { TextBlock { text: "leaf" } }),
}

#[component]
impl ExternalLeaf {}

#[component(inherits crate::Bound)]
struct FromOwnFields {
    #[param(default = String::from("default"))]
    heading: String,
    body: view! {
        title: "t"
        summary: heading
    },
    template: template_view!(|control: Self| {
        TextBlock {
            text: format!("{}:{}", control.title, control.summary),
        }
    }),
}

#[component]
impl FromOwnFields {}

#[component(inherits VerticalLayout)]
struct User {
    #[param]
    vm: Rc<Labels>,
    #[param]
    other: Rc<Labels>,
    body: view! {
        NamedCard { shell: "s", name: "n", count: 3 }
        Reader { title: "t", vm: vm }
        ExternalCard { title: "x", count: 2, optional: None, own: 5 }
        FromOwnFields { vm: other, heading: "given" }
    },
}

#[component]
impl User {}

#[test]
fn bindable_inputs_are_forwarded_and_followed() {
    let vm = Labels::new();
    let silent = Silent::new("t".to_string(), Rc::clone(&vm), 7);
    assert_eq!(template_text(&*silent), "extra 7");
    let reader = Reader::new("t".to_string(), Rc::clone(&vm));
    assert_eq!(template_text(&*reader), "t+a");
    let titled = Titled::new(Rc::clone(&vm));
    assert_eq!(template_text(&*titled), "fixed|a|settings");
    vm.set_label("b".to_string());
    assert_eq!(template_text(&*reader), "t+b");
    assert_eq!(template_text(&*titled), "fixed|b|settings");
}

#[test]
fn inputs_lead_in_base_first_order_through_several_levels() {
    let leaf = Leaf::new("t".to_string(), Labels::new(), 7, true);
    assert_eq!(template_text(&*leaf), "t/7/true");
}

#[test]
fn another_crates_inputs_are_forwarded_the_same_way() {
    let card = ExternalCard::new("x".to_string(), 2, None, 9);
    assert_eq!(template_text(&*card), "external 9");
    assert_eq!(card.base.title(), "x");
    assert_eq!(card.base.count(), 2);
    let leaf = ExternalLeaf::new("x".to_string(), 2, None, 9);
    assert_eq!(template_text(&*leaf), "leaf");
}

#[test]
fn a_view_constructs_them_from_named_values() {
    let user = User::new(Labels::new(), Labels::new());
    let children = elwindui::core::ui::LayoutExt::children(&*user).to_vec();
    assert_eq!(
        template_text(children[0].as_any().downcast_ref::<NamedCard>().unwrap()),
        "s/n/3"
    );
    assert_eq!(
        template_text(children[1].as_any().downcast_ref::<Reader>().unwrap()),
        "t+a"
    );
    assert_eq!(
        template_text(children[2].as_any().downcast_ref::<ExternalCard>().unwrap()),
        "external 5"
    );
}

#[test]
fn a_setting_passes_an_own_default_or_given_value() {
    let vm = Labels::new();
    let control = FromOwnFields::new(Rc::clone(&vm));
    assert_eq!(template_text(&*control), "t:default");
    let user = User::new(Labels::new(), vm);
    let children = elwindui::core::ui::LayoutExt::children(&*user).to_vec();
    assert_eq!(
        template_text(
            children[3]
                .as_any()
                .downcast_ref::<FromOwnFields>()
                .unwrap()
        ),
        "t:given"
    );
}

/// Settings on a builtin base, one through a computed field.
#[component(inherits Control)]
struct Extent {
    #[prop(default = 1.0)]
    half: f32,
    #[computed(expr = half * 2.0)]
    double: f32,
    #[param(default = 1.0)]
    tall: f32,
    body: view! {
        width: double
        height: tall
    },
    template: template_view!(|sized: Self| { TextBlock { text: "sized" } }),
}

#[component]
impl Extent {}

#[component(inherits VerticalLayout)]
struct ExtentUser {
    body: view! {
        Extent { half: 5.0, tall: 6.0 }
        Extent { width: 9.0 }
    },
}

#[component]
impl ExtentUser {}

#[test]
fn a_setting_follows_the_initial_value_of_the_field_it_reads() {
    let sized = elwindui::new!(Extent(half: 5.0, tall: 6.0));
    assert_eq!((sized.width(), sized.height()), (Some(10.0), Some(6.0)));
    let user = ExtentUser::new();
    let sizes: Vec<_> = elwindui::core::ui::LayoutExt::children(&*user)
        .to_vec()
        .iter()
        .map(|child| (child.width(), child.height()))
        .collect();
    // A use-site value still replaces a setting whose source it leaves alone.
    assert_eq!(sizes, [(Some(10.0), Some(6.0)), (Some(9.0), Some(1.0))]);
}

#[elwindui::viewmodel]
mod pages {
    use super::Labels;
    use std::rc::Rc;

    pub struct Page {
        #[observable(default = Labels::new())]
        labels: Rc<Labels>,
    }
}

/// A base's required input takes the first value of one that may change.
#[component(inherits crate::Bound)]
struct OnceBound {
    #[bindable]
    page: Rc<Page>,
    body: view! { title: "fixed" vm: once!(page.labels) },
    template: template_view!(|bound: Self| {
        TextBlock {
            text: format!("{}", bound.title),
        }
    }),
}

#[component]
impl OnceBound {}

#[test]
fn a_bindable_input_takes_a_first_value() {
    let page = Page::new();
    let bound = OnceBound::new(Rc::clone(&page));
    assert_eq!(template_text(&*bound), "fixed");
    assert!(Rc::ptr_eq(&bound.base.vm(), &page.labels()));
}
