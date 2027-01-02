//! What is reported for an `inherits` path that does not lead to a base (Issue #143).

mod base {
    #[elwindui::component(inherits VerticalLayout)]
    pub struct Listed {
        #[prop(default = 1)]
        level: i32,
    }

    #[elwindui::component]
    impl Listed {}
}

mod by_name {
    pub use crate::base::Listed;
}

// Re-exported by name, so without the modules beside it.
#[elwindui::class(inherits = crate::by_name::Listed)]
pub struct OverListed {}

#[elwindui::class]
impl OverListed {
    pub fn construct() -> Self {
        Self {
            base: crate::by_name::Listed::construct(),
        }
    }
}

// Another crate's, by a wrong path.
#[elwindui::component(inherits elwindui_external_component_fixture::missing::ExternalInheritMiddle)]
pub struct OverMissing {}

#[elwindui::component]
impl OverMissing {}

// Itself.
#[elwindui::component(inherits crate::Itself)]
pub struct Itself {
    #[prop(default = 1)]
    level: i32,
}

// Another crate's with its own name.
#[elwindui::component(inherits elwindui_external_component_fixture::ExternalInheritMiddle)]
pub struct ExternalInheritMiddle {
    #[prop(default = 1)]
    level: i32,
}

// The same, with its storage written out.
#[elwindui::component(inherits elwindui_external_component_fixture::ExternalRawMiddle)]
pub struct ExternalRawMiddle {
    extra: std::cell::Cell<i32>,
}

// Each other.
#[elwindui::component(inherits crate::Second)]
pub struct First {
    #[prop(default = 1)]
    level: i32,
}

#[elwindui::component(inherits crate::First)]
pub struct Second {
    #[prop(default = 1)]
    own: i32,
}

fn main() {}
