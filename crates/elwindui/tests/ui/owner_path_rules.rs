// Issue #138: `docs/specs/dsl_spec.md` §13 rules 12/13 for Observable owner paths — an unknown
// store property, a two-way target that is read-only or optional-chained, a `#[param]` reading a
// store, and an arm binding shadowing a field are compile errors.
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]
#![allow(unexpected_cfgs)]

#[elwindui::store]
mod rules_store {
    pub struct RulesStore {
        #[observable(default = 0i32)]
        count: i32,

        #[computed(expr = count * 2)]
        doubled: i32,
    }
}

#[elwindui::viewmodel]
mod rules_document {
    pub struct RulesDocument {
        #[observable(default = String::new())]
        title: String,
    }
}

#[elwindui::viewmodel]
mod rules_shell {
    pub struct RulesShell {
        #[observable(default = None)]
        selected: Option<std::rc::Rc<RulesDocument>>,
    }
}

#[elwindui::component(inherits VerticalLayout)]
struct UnknownStoreProperty {
    body: view! {
        TextBlock { text: format!("{}", RulesStore::instance().missing) }
    },
}

#[elwindui::component]
impl UnknownStoreProperty {}

#[elwindui::component(inherits VerticalLayout)]
struct ReadOnlyTwoWay {
    body: view! {
        TextBox { text <=> RulesStore::instance().doubled }
    },
}

#[elwindui::component]
impl ReadOnlyTwoWay {}

#[elwindui::component(inherits VerticalLayout)]
struct OptionalTwoWay {
    #[bindable]
    shell: std::rc::Rc<RulesShell>,

    body: view! {
        TextBox { text <=> shell.selected?.title }
    },
}

#[elwindui::component]
impl OptionalTwoWay {}

#[elwindui::component(inherits VerticalLayout)]
struct ParamReadsStore {
    #[param(default = RulesStore::instance().count)]
    initial: i32,

    body: view! {
        TextBlock { text: "param" }
    },
}

#[elwindui::component]
impl ParamReadsStore {}

#[elwindui::component(inherits VerticalLayout)]
struct ShadowingBinding {
    #[bindable]
    shell: std::rc::Rc<RulesShell>,

    body: view! {
        VerticalLayout {
            if let Some(shell) = shell.selected {
                TextBlock { text: shell.title }
            }
        }
    },
}

#[elwindui::component]
impl ShadowingBinding {}

#[elwindui::component(inherits VerticalLayout)]
struct UnsupportedArmPattern {
    #[bindable]
    shell: std::rc::Rc<RulesShell>,

    body: view! {
        VerticalLayout {
            match shell.selected {
                Some(ref doc) => TextBlock { text: "ref" },
                None => TextBlock { text: "none" },
            }
        }
    },
}

#[elwindui::component]
impl UnsupportedArmPattern {}

#[elwindui::component(inherits VerticalLayout)]
struct PlainBindingTwoWay {
    #[bindable]
    shell: std::rc::Rc<RulesShell>,

    body: view! {
        VerticalLayout {
            if let Some(doc) = shell.selected {
                TextBox { text <=> doc }
            }
        }
    },
}

#[elwindui::component]
impl PlainBindingTwoWay {}

#[elwindui::environment_key(name = rules_scope_key, value = i32, default = 0)]
pub struct RulesScopeKey;

#[elwindui::component(inherits VerticalLayout)]
struct RulesDocumentEditor {
    #[bindable]
    document: std::rc::Rc<RulesDocument>,

    body: view! {
        TextBlock { text: document.title }
    },
}

#[elwindui::component]
impl RulesDocumentEditor {}

#[elwindui::component(inherits VerticalLayout)]
struct ReceiverInsideEnvironmentScope {
    #[bindable]
    shell: std::rc::Rc<RulesShell>,

    body: view! {
        VerticalLayout {
            EnvironmentScope {
                rules_scope_key: 1

                VerticalLayout {
                    if let Some(doc) = shell.selected {
                        RulesDocumentEditor { document: doc }
                    }
                }
            }
        }
    },
}

#[elwindui::component]
impl ReceiverInsideEnvironmentScope {}

fn main() {}
