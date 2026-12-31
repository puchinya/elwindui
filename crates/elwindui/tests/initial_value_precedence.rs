//! Issue #462: when several places give one property its initial value, the outermost wins: the use
//! site, then the most-derived class, down to the base. The order in which the names are written
//! does not matter.
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use elwindui::component;
use elwindui::core::environment::EnvironmentContext;
use elwindui::core::graphics::{Brush, Color};
use elwindui::core::theme::{BrushStyle, PrimaryBrushEnvironment};
use elwindui::core::ui::{LayoutExt as _, UIElementExt};
use elwindui::ui::TextBlock;
use elwindui_external_component_fixture::{ExternalOptionalBase, ExternalSummaryCard};
use std::rc::Rc;

fn text(element: &dyn UIElementExt) -> String {
    element
        .as_any()
        .downcast_ref::<TextBlock>()
        .expect("a TextBlock")
        .text
        .borrow()
        .to_string()
}

/// The text the innermost base's own view shows.
fn base_text(view: &impl elwindui::core::ui::LayoutExt) -> String {
    text(&*view.children().to_vec()[0])
}

fn template_text(control: &impl elwindui::core::ui::ControlExt) -> String {
    control.apply_template();
    text(&*control.__template_root().expect("the template is applied"))
}

#[component(inherits VerticalLayout)]
struct Base {
    #[prop(default = String::from("base"))]
    note: String,
    #[param(default = 1)]
    step: i32,
    body: view! { TextBlock { text: format!("{note}/{step}") } },
}

#[component]
impl Base {}

#[component(inherits crate::Base)]
struct Middle {
    #[prop(default = String::from("middle"))]
    memo: String,
    #[param(default = 2)]
    number: i32,
    body: view! { note: memo step: number },
}

#[component]
impl Middle {}

#[component(inherits crate::Base)]
struct MiddleOnce {
    #[prop(default = String::from("middle"))]
    memo: String,
    body: view! { note: once!(memo) step: 2 },
}

#[component]
impl MiddleOnce {}

#[component(inherits crate::Middle)]
struct LeafOnce {
    #[prop(default = String::from("leaf"))]
    own: String,
    #[param(default = 3)]
    count: i32,
    body: view! { note: once!(own) step: count },
}

#[component]
impl LeafOnce {}

#[component(inherits crate::Middle)]
struct LeafFollows {
    #[prop(default = String::from("leaf"))]
    own: String,
    body: view! { note: own },
}

#[component]
impl LeafFollows {}

#[component(inherits crate::Middle)]
struct LeafConstant {
    body: view! { note: "leaf" step: 3 },
}

#[component]
impl LeafConstant {}

#[component(inherits crate::MiddleOnce)]
struct LeafOnceOverOnce {
    #[prop(default = String::from("leaf"))]
    own: String,
    body: view! { note: once!(own) step: 3 },
}

#[component]
impl LeafOnceOverOnce {}

/// Three levels, the middle ones silent or setting only their own source.
#[component(inherits crate::LeafFollows)]
struct Deepest {
    body: view! { memo: "ignored" own: "deepest" },
}

#[component]
impl Deepest {}

#[test]
fn the_most_derived_class_wins() {
    assert_eq!(base_text(&*Middle::new()), "middle/2");
    assert_eq!(base_text(&*LeafOnce::new()), "leaf/3");
    assert_eq!(base_text(&*LeafFollows::new()), "leaf/2");
    assert_eq!(base_text(&*LeafConstant::new()), "leaf/3");
    assert_eq!(base_text(&*LeafOnceOverOnce::new()), "leaf/3");
    assert_eq!(base_text(&*Deepest::new()), "deepest/2");
    assert_eq!(
        base_text(&*elwindui::new!(LeafFollows(own: "given"))),
        "given/2"
    );
}

#[test]
fn a_later_change_of_a_source_is_applied() {
    let leaf = LeafFollows::new();
    leaf.set_own("changed".to_string());
    assert_eq!(base_text(&*leaf), "changed/2");

    let middle = Middle::new();
    middle.set_memo("changed".to_string());
    assert_eq!(base_text(&*middle), "changed/2");
}

#[component(inherits VerticalLayout)]
struct Users {
    #[prop(default = String::from("use"))]
    given: String,
    body: view! {
        Middle { note: "use" step: 9 }
        Middle { step: 9 memo: "use" }
        Middle { note: given }
        MiddleOnce { note: "use" step: 9 }
    },
}

#[component]
impl Users {}

#[test]
fn a_use_site_wins_over_every_class() {
    let users = Users::new();
    let texts: Vec<String> = users
        .children()
        .to_vec()
        .iter()
        .map(|child| {
            let any = child.as_any();
            any.downcast_ref::<Middle>()
                .map(|middle| base_text(middle))
                .unwrap_or_else(|| base_text(any.downcast_ref::<MiddleOnce>().unwrap()))
        })
        .collect();
    assert_eq!(texts, ["use/9", "use/9", "use/2", "use/9"]);
    assert_eq!(
        base_text(&*elwindui::new!(Middle(memo: "new", number: 9))),
        "new/9"
    );
}

/// A later change of the field a value reads applies it again, over the outer initial value.
#[test]
fn a_later_change_replaces_an_outer_initial_value() {
    let leaf = LeafConstant::new();
    leaf.set_memo("changed".to_string());
    assert_eq!(base_text(&*leaf), "changed/3");

    let cards = Cards::new();
    let children = cards.children().to_vec();
    let card = |index: usize| children[index].as_any().downcast_ref::<Card>().unwrap();
    card(0).set_detail("changed".to_string());
    assert_eq!(template_text(card(0)), "h-changed");
    assert_eq!(template_text(card(6)), "use");
    cards.set_given("changed".to_string());
    assert_eq!(template_text(card(6)), "dh-changed");
}

fn gray(level: u8) -> Brush {
    Brush::Solid(Color::rgb(level, level, level))
}

/// A theme change resolves brushes only: it repeats no class's value, and no brush that a
/// more-derived class replaced.
#[test]
fn a_theme_change_keeps_the_winning_value() {
    let environment = EnvironmentContext::root();
    let middle = ThemedMiddle::__new_unmounted();
    ThemedMiddleExt::mount(&*middle, environment.clone());
    let leaf = Themed::__new_unmounted();
    ThemedExt::mount(&*leaf, environment.clone());
    let keeps = KeepsFirst::__new_unmounted();
    KeepsFirstExt::mount(&*keeps, environment.clone());
    keeps.set_own(BrushStyle::Value(gray(6)));
    assert_eq!(base_text(&*leaf), "leaf/4");
    assert_eq!(leaf.background(), Some(gray(9)));
    environment.set::<PrimaryBrushEnvironment>(BrushStyle::Value(gray(2)));
    assert_eq!(base_text(&*leaf), "leaf/4");
    assert_eq!(leaf.background(), Some(gray(9)));
    assert_eq!(middle.background(), Some(gray(2)));
    assert_eq!(keeps.background(), Some(gray(5)));
}

#[component(inherits crate::Base)]
struct ThemedMiddle {
    #[prop(default = String::from("middle"))]
    memo: String,
    body: view! { note: memo step: 4 background: BrushStyle::Primary },
}

#[component]
impl ThemedMiddle {}

#[component(inherits crate::ThemedMiddle)]
struct KeepsFirst {
    #[prop(default = BrushStyle::Value(gray(5)))]
    own: BrushStyle,
    body: view! { background: once!(own) },
}

#[component]
impl KeepsFirst {}

#[component(inherits crate::ThemedMiddle)]
struct Themed {
    #[param(default = BrushStyle::Value(gray(9)))]
    tint: BrushStyle,
    body: view! { note: "leaf" background: tint },
}

#[component]
impl Themed {}

#[component(inherits Control)]
struct SummaryBase {
    #[prop(default = String::from("base"))]
    summary: String,
    #[param(default = String::from("base"))]
    fixed: String,
    template: template_view!(|control: Self| {
        TextBlock {
            text: format!("{}/{}", control.summary, control.fixed),
        }
    }),
}

#[component]
impl SummaryBase {}

#[component(inherits crate::SummaryBase)]
struct Card {
    #[param(default = String::from("dh"))]
    heading: String,
    #[prop(default = String::from("dp"))]
    detail: String,
    body: view! { summary: format!("{heading}-{detail}") },
    template: template_view!(|control: Self| {
        TextBlock {
            text: format!("{}", control.summary),
        }
    }),
}

#[component]
impl Card {}

#[component(inherits crate::Card)]
struct SettingFirst {
    #[param(default = String::from("lh"))]
    own: String,
    body: view! { summary: "leaf" heading: own detail: "d" },
    template: template_view!(|control: Self| {
        TextBlock {
            text: format!("{}", control.summary),
        }
    }),
}

#[component]
impl SettingFirst {}

#[component(inherits crate::Card)]
struct SettingLast {
    body: view! { heading: "h" detail: "d" summary: "leaf" },
    template: template_view!(|control: Self| {
        TextBlock {
            text: format!("{}", control.summary),
        }
    }),
}

#[component]
impl SettingLast {}

#[component(inherits crate::Card)]
struct OnlySources {
    body: view! { heading: "h" detail: "d" },
    template: template_view!(|control: Self| {
        TextBlock {
            text: format!("{}", control.summary),
        }
    }),
}

#[component]
impl OnlySources {}

#[component(inherits VerticalLayout)]
struct Cards {
    #[prop(default = String::from("g"))]
    given: String,
    body: view! {
        Card { summary: "use" heading: "h" }
        Card { heading: "h" summary: "use" }
        Card { heading: "h" }
        Card { summary: "use" detail: "d" }
        Card { detail: "d" summary: "use" }
        Card { detail: "d" }
        Card { summary: "use" detail: given }
    },
}

#[component]
impl Cards {}

#[component(inherits VerticalLayout)]
struct ExternalCards {
    body: view! {
        elwindui_external_component_fixture::ExternalSummaryCard {
            summary: "use", heading: "h", height: 9.0, tall: 5.0
        }
        elwindui_external_component_fixture::ExternalSummaryCard {
            tall: 5.0, height: 9.0, heading: "h", summary: "use"
        }
        elwindui_external_component_fixture::ExternalSummaryCard { tall: 5.0, heading: "h" }
    },
}

#[component]
impl ExternalCards {}

#[test]
fn a_template_components_settings_follow_the_same_order() {
    assert_eq!(template_text(&*Card::new()), "dh-dp");
    assert_eq!(template_text(&*SettingFirst::new()), "leaf");
    assert_eq!(template_text(&*SettingLast::new()), "leaf");
    assert_eq!(template_text(&*OnlySources::new()), "h-d");
    assert_eq!(
        template_text(&*elwindui::new!(SettingFirst(own: "x"))),
        "leaf"
    );

    let texts: Vec<String> = Cards::new()
        .children()
        .to_vec()
        .iter()
        .map(|card| template_text(card.as_any().downcast_ref::<Card>().unwrap()))
        .collect();
    assert_eq!(texts, ["use", "use", "h-dp", "use", "use", "dh-d", "use"]);

    let cards: Vec<(String, Option<f32>)> = ExternalCards::new()
        .children()
        .to_vec()
        .iter()
        .map(|card| {
            (
                template_text(card.as_any().downcast_ref::<ExternalSummaryCard>().unwrap()),
                card.height(),
            )
        })
        .collect();
    assert_eq!(
        cards,
        [
            ("use".to_string(), Some(9.0)),
            ("use".to_string(), Some(9.0)),
            ("h".to_string(), Some(5.0)),
        ]
    );
}

#[elwindui::environment_key(name = card_label, value = String, default = "no label".to_string())]
pub struct CardLabelKey;

#[elwindui::environment_key(name = card_height, value = f32, default = 1.0)]
pub struct CardHeightKey;

/// Settings over an environment field, whose value exists only at mount.
#[component(inherits crate::SummaryBase)]
struct FromEnvironment {
    #[environment(card_label)]
    label: String,
    #[computed(expr = format!("[{label}]"))]
    shown: String,
    body: view! { summary: once!(shown) fixed: once!(label) },
    template: template_view!(|control: Self| {
        TextBlock {
            text: format!("{}/{}", control.summary, control.fixed),
        }
    }),
}

#[component]
impl FromEnvironment {}

#[component(inherits crate::FromEnvironment)]
struct OverEnvironment {
    body: view! { summary: "leaf" },
    template: template_view!(|control: Self| {
        TextBlock {
            text: format!("{}/{}", control.summary, control.fixed),
        }
    }),
}

#[component]
impl OverEnvironment {}

/// The field it reads gets its first value only at mount, which is no later change.
#[component(inherits crate::FollowsEnvironment)]
struct OverFollowing {
    body: view! { summary: "leaf" detail: "d" },
    template: template_view!(|control: Self| {
        TextBlock {
            text: format!("{}", control.summary),
        }
    }),
}

#[component]
impl OverFollowing {}

#[component(inherits crate::SummaryBase)]
struct FollowsEnvironment {
    #[environment(card_label)]
    label: String,
    #[prop(default = String::from("detail"))]
    detail: String,
    body: view! { summary: format!("{label}-{detail}") },
    template: template_view!(|control: Self| {
        TextBlock {
            text: format!("{}", control.summary),
        }
    }),
}

#[component]
impl FollowsEnvironment {}

/// The same over a builtin base.
#[component(inherits Control)]
struct SizedByEnvironment {
    #[environment(card_height)]
    tall: f32,
    body: view! { height: once!(tall) },
    template: template_view!(|control: Self| { TextBlock { text: "t" } }),
}

#[component]
impl SizedByEnvironment {}

#[test]
fn a_once_setting_takes_the_environment_value_at_mount() {
    let environment = EnvironmentContext::root();
    environment.set::<CardLabelKey>("env".to_string());
    let card = FromEnvironment::__new_unmounted();
    FromEnvironmentExt::mount(&*card, environment.clone());
    assert_eq!(template_text(&*card), "[env]/env");
    environment.set::<CardLabelKey>("later".to_string());
    assert_eq!(template_text(&*card), "[env]/env");

    let over = OverEnvironment::__new_unmounted();
    OverEnvironmentExt::mount(&*over, environment.clone());
    assert_eq!(template_text(&*over), "leaf/later");

    let over = OverFollowing::__new_unmounted();
    OverFollowingExt::mount(&*over, environment.clone());
    assert_eq!(template_text(&*over), "leaf");
    environment.set::<CardLabelKey>("changed".to_string());
    assert_eq!(template_text(&*over), "changed-d");

    environment.set::<CardHeightKey>(5.0);
    let sized = SizedByEnvironment::__new_unmounted();
    SizedByEnvironmentExt::mount(&*sized, environment.clone());
    assert_eq!(sized.height(), Some(5.0));
}

#[component(inherits VerticalLayout)]
struct Hinted {
    #[param(default = None)]
    hint: Option<String>,
    body: view! { TextBlock { text: format!("{hint:?}") } },
}

#[component]
impl Hinted {}

#[component(inherits crate::Hinted)]
struct PassesOption {
    #[param(default = Some(String::from("d")))]
    own: Option<String>,
    body: view! { hint: own },
}

#[component]
impl PassesOption {}

#[component(inherits crate::Hinted)]
struct PassesPlain {
    #[param(default = String::from("d"))]
    own: String,
    body: view! { hint: own },
}

#[component]
impl PassesPlain {}

#[component(inherits elwindui_external_component_fixture::ExternalOptionalBase)]
struct LocalOptional {
    body: view! { TextBlock { text: "local" } },
}

#[component]
impl LocalOptional {}

#[component(inherits VerticalLayout)]
struct OptionUsers {
    #[param(default = Some(String::from("u")))]
    own: Option<String>,
    #[param(default = String::from("p"))]
    plain: String,
    body: view! {
        Hinted { hint: own }
        LocalOptional { label: own }
        elwindui_external_component_fixture::ExternalOptionalBase { label: own }
        elwindui_external_component_fixture::ExternalOptionalBase { label: plain }
        Hinted { hint: plain }
    },
}

#[component]
impl OptionUsers {}

#[test]
fn an_own_option_field_is_passed_as_it_is() {
    use elwindui_external_component_fixture::ExternalOptionalBaseExt as _;
    assert_eq!(base_text(&*PassesOption::new()), "Some(\"d\")");
    assert_eq!(base_text(&*elwindui::new!(PassesOption(own: None))), "None");
    assert_eq!(base_text(&*PassesPlain::new()), "Some(\"d\")");

    let children: Vec<Rc<dyn UIElementExt>> = OptionUsers::new().children().to_vec();
    assert_eq!(
        base_text(children[0].as_any().downcast_ref::<Hinted>().unwrap()),
        "Some(\"u\")"
    );
    let expected = Some("u".to_string());
    let local = children[1].as_any().downcast_ref::<LocalOptional>();
    assert_eq!(local.unwrap().base.label(), expected);
    let external = children[2].as_any().downcast_ref::<ExternalOptionalBase>();
    assert_eq!(external.unwrap().label(), expected);
    let plain = children[3].as_any().downcast_ref::<ExternalOptionalBase>();
    assert_eq!(plain.unwrap().label(), Some("p".to_string()));
    assert_eq!(
        base_text(children[4].as_any().downcast_ref::<Hinted>().unwrap()),
        "Some(\"p\")"
    );
}

/// Its template reads a property of the base as a plain path.
#[component(inherits crate::SummaryBase)]
struct ReadsInherited {
    #[prop(default = 0)]
    own: i32,
    template: template_view!(|control: Self| {
        TextBlock {
            text: control.summary,
        }
    }),
}

#[component]
impl ReadsInherited {}

#[component(inherits VerticalLayout)]
struct SetsInherited {
    body: view! { ReadsInherited { summary: "use" own: 1 } },
}

#[component]
impl SetsInherited {}

#[test]
fn a_use_site_sets_a_property_the_template_reads_from_its_base() {
    let children = SetsInherited::new().children().to_vec();
    let reader = children[0].as_any().downcast_ref::<ReadsInherited>();
    assert_eq!(template_text(reader.unwrap()), "use");
}

#[elwindui::viewmodel]
mod models {
    pub struct Model {
        #[observable(default = String::from("initial"))]
        label: String,
    }
}

/// Writes the model it shares with its siblings while the view is still being built.
#[component(inherits VerticalLayout)]
struct Loader {
    #[bindable]
    model: Rc<Model>,
    body: view! {
        on_mount { self.model().set_label("loaded".to_string()); }
    },
}

#[component]
impl Loader {}

#[component(inherits VerticalLayout)]
struct Page {
    #[bindable]
    model: Rc<Model>,
    #[param]
    shared: Rc<Model>,
    body: view! {
        Base { note: model.label }
        elwindui_external_component_fixture::ExternalSummaryCard { summary: model.label }
        Card { summary: "use" detail: model.label }
        Card { detail: model.label }
        Loader { model: shared }
    },
}

#[component]
impl Page {}

/// Its root passes the value to the base, which has already built its view.
#[component(inherits crate::Base)]
struct LoadingRoot {
    #[bindable]
    model: Rc<Model>,
    #[param]
    shared: Rc<Model>,
    body: view! {
        note: model.label
        Loader { model: shared }
    },
}

#[component]
impl LoadingRoot {}

#[component(inherits crate::SummaryBase)]
struct LoadingTemplate {
    #[bindable]
    model: Rc<Model>,
    #[param]
    shared: Rc<Model>,
    template: template_view!(|control: Self| {
        VerticalLayout {
            Base { note: control.model.label }
            Card { summary: "use" detail: control.model.label }
            Loader { model: control.shared }
        }
    }),
}

#[component]
impl LoadingTemplate {}

#[test]
fn a_value_changed_while_the_view_is_built_arrives() {
    let model = Model::new();
    let page = Page::new(Rc::clone(&model), Rc::clone(&model));
    let children = page.children().to_vec();
    let card = |index: usize| children[index].as_any().downcast_ref::<Card>().unwrap();
    assert_eq!(
        base_text(children[0].as_any().downcast_ref::<Base>().unwrap()),
        "loaded/1"
    );
    let external = children[1].as_any().downcast_ref::<ExternalSummaryCard>();
    assert_eq!(template_text(external.unwrap()), "loaded");
    assert_eq!(template_text(card(2)), "use", "still an initial value");
    assert_eq!(template_text(card(3)), "dh-loaded");
    model.set_label("later".to_string());
    assert_eq!(template_text(card(2)), "dh-later");

    let model = Model::new();
    let root = LoadingRoot::new(Rc::clone(&model), Rc::clone(&model));
    assert_eq!(base_text(&*root), "loaded/1");
    model.set_label("later".to_string());
    assert_eq!(base_text(&*root), "later/1");

    let model = Model::new();
    let control = LoadingTemplate::new(Rc::clone(&model), model);
    control.apply_template();
    let root = elwindui::core::ui::ControlExt::__template_root(&*control).unwrap();
    let children = root
        .as_any()
        .downcast_ref::<elwindui::ui::VerticalLayout>()
        .unwrap()
        .children()
        .to_vec();
    assert_eq!(
        base_text(children[0].as_any().downcast_ref::<Base>().unwrap()),
        "loaded/1"
    );
    let card = children[1].as_any().downcast_ref::<Card>().unwrap();
    assert_eq!(template_text(card), "use");
}
