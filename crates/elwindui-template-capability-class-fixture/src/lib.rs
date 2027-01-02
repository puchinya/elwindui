//! Issue #310 class-level compile fixture: the template-property capability is a `#[class]`
//! declaration (`capabilities(template_properties)`) queried through
//! `__elwindui_template_capabilities_<Type>!(@if_capability template_properties { .. })`, never a
//! comparison against the class name `Control`.
//!
//! Every assertion is a `const` evaluated by rustc, and this crate is a workspace member, so the
//! same fixtures are compiled by both `cargo check --workspace` and
//! `RUSTFLAGS="--cfg rust_analyzer" cargo check --workspace`. It declares its own class named
//! `Control` without the marker, so it lives apart from `elwindui-template-capability-fixture`,
//! whose generated components inherit the framework's `Control` by bare name.
//! `elwindui-template-capability-fixture` inherits these classes across a real crate boundary.

/// Evaluates to whether the template-capability macro `$query` of the crate at `$root` answers the
/// `template_properties` capability, at compile time.
#[macro_export]
macro_rules! has_template_capability {
    ($($root:ident)::+ => $query:ident) => {{
        #[allow(unused_mut, unused_assignments)]
        let mut declared = false;
        $($root::)+ $query!(@if_capability [$($root)::+] template_properties { declared = true; });
        declared
    }};
}

/// Generated macros of this crate are reached through a module, never by their crate-root path.
mod entrance {
    pub(crate) use crate::*;
}

/// Compile-time trait probes for [`has_template_property!`]/[`has_writable_template_property!`].
/// An inherent associated const shadows the trait fallback only when the bound is met. They are
/// top-level generic items keyed by a named `u64` constant, so no item or anonymous const is
/// declared inside an expression.
#[doc(hidden)]
pub mod probe {
    use elwindui::core::ui::{TemplateProperty, WritableTemplateProperty};
    use std::marker::PhantomData;

    pub struct Readable<T: ?Sized, const KEY: u64>(PhantomData<T>);
    pub struct Writable<T: ?Sized, const KEY: u64>(PhantomData<T>);

    pub trait ReadableFallback {
        const HAS: bool = false;
    }
    pub trait WritableFallback {
        const HAS: bool = false;
    }
    impl<T: ?Sized, const KEY: u64> ReadableFallback for Readable<T, KEY> {}
    impl<T: ?Sized, const KEY: u64> WritableFallback for Writable<T, KEY> {}

    impl<T: ?Sized + TemplateProperty<KEY>, const KEY: u64> Readable<T, KEY> {
        pub const HAS: bool = true;
    }
    impl<T: ?Sized + WritableTemplateProperty<KEY>, const KEY: u64> Writable<T, KEY> {
        pub const HAS: bool = true;
    }
}

/// Evaluates to whether `$ty: TemplateProperty<$key>` holds, at compile time. `$key` is a named
/// constant computed with [`template_property_key`].
#[macro_export]
macro_rules! has_template_property {
    ($ty:ty, $key:path) => {{
        use $crate::probe::ReadableFallback as _;
        $crate::probe::Readable::<$ty, $key>::HAS
    }};
}

/// Same as [`has_template_property!`], for `WritableTemplateProperty`.
#[macro_export]
macro_rules! has_writable_template_property {
    ($ty:ty, $key:path) => {{
        use $crate::probe::WritableFallback as _;
        $crate::probe::Writable::<$ty, $key>::HAS
    }};
}

/// The codegen's FNV-1a template-property key (`elwindui_codegen::template_property_key`).
pub const fn template_property_key(name: &str) -> u64 {
    let bytes = name.as_bytes();
    let mut hash = 0xcbf29ce484222325u64;
    let mut index = 0;
    while index < bytes.len() {
        hash ^= bytes[index] as u64;
        hash = hash.wrapping_mul(0x100000001b3);
        index += 1;
    }
    hash
}

// ---------------------------------------------------------------------------------------------
// Class declarations: the capability is the explicit marker, inherited along `inherits`.
// ---------------------------------------------------------------------------------------------

/// Named `Control`, but without the marker: the name alone grants nothing.
#[elwindui::class]
pub struct Control {}

#[elwindui::class]
impl Control {
    fn construct() -> Self {
        Self {}
    }
}

/// A root class with neither the marker nor a parent: the query discards its tokens.
#[elwindui::class(inherits = crate::Control)]
pub struct UnmarkedChild {}

#[elwindui::class]
impl UnmarkedChild {
    fn construct() -> Self {
        Self {
            base: crate::Control::construct(),
        }
    }
}

/// An independently named class carrying the marker.
#[elwindui::class(capabilities(template_properties))]
pub struct Templatable {}

#[elwindui::class]
impl Templatable {
    fn construct() -> Self {
        Self {}
    }
}

/// One same-crate hop below the marker.
#[elwindui::class(inherits = crate::Templatable)]
pub struct TemplatableChild {}

#[elwindui::class]
impl TemplatableChild {
    fn construct() -> Self {
        Self {
            base: crate::Templatable::construct(),
        }
    }
}

/// Two same-crate hops below the marker.
#[elwindui::class(inherits = crate::TemplatableChild)]
pub struct TemplatableGrandChild {}

#[elwindui::class]
impl TemplatableGrandChild {
    fn construct() -> Self {
        Self {
            base: crate::TemplatableChild::construct(),
        }
    }
}

const _: () = assert!(!has_template_capability!(
    entrance => __elwindui_template_capabilities_Control
));
const _: () = assert!(!has_template_capability!(
    entrance => __elwindui_template_capabilities_UnmarkedChild
));
const _: () = assert!(has_template_capability!(
    entrance => __elwindui_template_capabilities_Templatable
));
const _: () = assert!(has_template_capability!(
    entrance => __elwindui_template_capabilities_TemplatableChild
));
const _: () = assert!(has_template_capability!(
    entrance => __elwindui_template_capabilities_TemplatableGrandChild
));
// The framework's own `Control` declares the capability; its descendants inherit it, while a
// layout outside that chain does not.
const _: () = assert!(has_template_capability!(
    elwindui::core => __elwindui_template_capabilities_Control
));
const _: () = assert!(has_template_capability!(
    elwindui::core => __elwindui_template_capabilities_ContentControl
));
const _: () = assert!(!has_template_capability!(
    elwindui::core => __elwindui_template_capabilities_HorizontalLayout
));
const _: () = assert!(!has_template_capability!(
    elwindui::core => __elwindui_template_capabilities_UIElement
));
