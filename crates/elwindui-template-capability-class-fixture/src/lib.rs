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

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

/// Evaluates to whether `$query` (a template-capability macro path) answers the
/// `template_properties` capability, at compile time.
#[macro_export]
macro_rules! has_template_capability {
    ($($query:ident)::+) => {{
        #[allow(unused_mut, unused_assignments)]
        let mut declared = false;
        $($query)::+!(@if_capability template_properties { declared = true; });
        declared
    }};
}

/// Evaluates to whether `$ty: TemplateProperty<template_property_key($name)>` holds, at compile
/// time. An inherent associated const shadows the trait fallback only when the bound is met.
#[macro_export]
macro_rules! has_template_property {
    ($ty:ty, $name:literal) => {{
        struct Probe<T>(::std::marker::PhantomData<T>);
        trait Fallback {
            const HAS: bool = false;
        }
        impl<T> Fallback for Probe<T> {}
        impl<T: ::elwindui::core::ui::TemplateProperty<{ $crate::template_property_key($name) }>>
            Probe<T>
        {
            #[allow(dead_code)]
            const HAS: bool = true;
        }
        <Probe<$ty>>::HAS
    }};
}

/// Same as [`has_template_property!`], for `WritableTemplateProperty`.
#[macro_export]
macro_rules! has_writable_template_property {
    ($ty:ty, $name:literal) => {{
        struct Probe<T>(::std::marker::PhantomData<T>);
        trait Fallback {
            const HAS: bool = false;
        }
        impl<T> Fallback for Probe<T> {}
        impl<
            T: ::elwindui::core::ui::WritableTemplateProperty<
                    { $crate::template_property_key($name) },
                >,
        > Probe<T>
        {
            #[allow(dead_code)]
            const HAS: bool = true;
        }
        <Probe<$ty>>::HAS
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
    crate::__elwindui_template_capabilities_Control
));
const _: () = assert!(!has_template_capability!(
    crate::__elwindui_template_capabilities_UnmarkedChild
));
const _: () = assert!(has_template_capability!(
    crate::__elwindui_template_capabilities_Templatable
));
const _: () = assert!(has_template_capability!(
    crate::__elwindui_template_capabilities_TemplatableChild
));
const _: () = assert!(has_template_capability!(
    crate::__elwindui_template_capabilities_TemplatableGrandChild
));
// The framework's own `Control` declares the capability; its descendants inherit it, while a
// layout outside that chain does not.
const _: () = assert!(has_template_capability!(
    elwindui::core::__elwindui_template_capabilities_Control
));
const _: () = assert!(has_template_capability!(
    elwindui::core::__elwindui_template_capabilities_ContentControl
));
const _: () = assert!(!has_template_capability!(
    elwindui::core::__elwindui_template_capabilities_HorizontalLayout
));
const _: () = assert!(!has_template_capability!(
    elwindui::core::__elwindui_template_capabilities_UIElement
));
