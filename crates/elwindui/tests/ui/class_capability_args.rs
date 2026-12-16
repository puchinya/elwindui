// Issue #310: `capabilities(..)` accepts only known capabilities, each at most once, in a single
// argument. Every misuse is a compile error, never a silent fallback.
#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]
#![allow(unexpected_cfgs)]

#[elwindui::class(capabilities(templates))]
pub struct UnknownCapability {}

#[elwindui::class(capabilities(template_properties, template_properties))]
pub struct RepeatedCapability {}

#[elwindui::class(capabilities(template_properties), capabilities(template_properties))]
pub struct RepeatedCapabilitiesArgument {}

#[elwindui::class(capabilities())]
pub struct EmptyCapabilities {}

fn main() {}
