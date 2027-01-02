//! A class of this crate must be named from `crate` in `inherits` (Issue #143).

mod widgets {
    #[elwindui::class(inherits = elwindui::core::ui::UIElement)]
    pub struct Base {}

    #[elwindui::class]
    impl Base {
        pub fn construct() -> Self {
            Self {
                base: elwindui::core::ui::UIElement::construct(),
            }
        }
    }
}

use crate as me;
use elwindui_external_component_fixture as other;

#[elwindui::class(inherits = widgets::Base)]
pub struct Relative {}

#[elwindui::class]
impl Relative {
    pub fn construct() -> Self {
        Self {
            base: widgets::Base::construct(),
        }
    }
}

#[elwindui::class(inherits = me::widgets::Base)]
pub struct ByAlias {}

#[elwindui::class]
impl ByAlias {
    pub fn construct() -> Self {
        Self {
            base: widgets::Base::construct(),
        }
    }
}

// An alias of another crate is no error.
#[elwindui::class(inherits = other::ExternalInheritMiddle)]
pub struct OfOtherCrate {}

#[elwindui::class]
impl OfOtherCrate {
    pub fn construct() -> Self {
        Self {
            base: other::ExternalInheritMiddle::construct(),
        }
    }
}

fn main() {}
