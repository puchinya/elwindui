//! End-user facing facade crate. See docs/design/README.md.
//!
//! A consumer crate needs only `elwindui` itself in `[dependencies]` — `elwindui-macros`'
//! `#[component]`/`#[viewmodel]`/`#[dsl_enum]` proc-macros (backed by `elwindui-codegen`) emit
//! generated code that refers exclusively to `elwindui::core::..`/`elwindui::backend::..`/
//! `elwindui::i18n::..` (never `elwindui_core::..`/`elwindui_backend_*::..`/`elwindui_i18n::..`
//! directly), which resolve through the re-exports below regardless of how many crates deep
//! `elwindui` itself pulls them in from.

pub use elwindui_core as core;
pub use elwindui_core::visual_tree;
pub use elwindui_i18n as i18n;
#[doc(hidden)]
pub use elwindui_macros::__component_with_base_params;
// PR #312 Implementation Contract v3 (D3): the constructor ABI of each builtin written as a
// class-backed `#[component]`, re-exported at the facade root (one owner per type: the crate that
// defines the concrete type).
#[doc(hidden)]
pub use elwindui_core::{
    __elwindui_ctor_ApplicationMenu, __elwindui_ctor_Button, __elwindui_ctor_CheckBox,
    __elwindui_ctor_Dropdown, __elwindui_ctor_DropdownItem, __elwindui_ctor_Layout,
    __elwindui_ctor_Menu, __elwindui_ctor_MenuBar, __elwindui_ctor_MenuBarItem,
    __elwindui_ctor_MenuItem, __elwindui_ctor_NativeControl, __elwindui_ctor_PasswordBox,
    __elwindui_ctor_RadioButton, __elwindui_ctor_ScrollView, __elwindui_ctor_Slider,
    __elwindui_ctor_TabView, __elwindui_ctor_TabViewItem, __elwindui_ctor_TextArea,
    __elwindui_ctor_TextBox, __elwindui_ctor_ToggleSwitch, __elwindui_ctor_TrayIcon,
    __elwindui_ctor_VerticalLayout, __elwindui_ctor_Window,
};
/// `#[elwindui::component(inherits Base)] struct Name { ..fields.., body: view! { .. } }` — writes
/// a `component`+`view` pair (docs/specs/dsl_spec.md §3/§13) as a single ordinary Rust `struct`,
/// alongside `#[elwindui::viewmodel] mod foo { struct Foo { .. } impl Foo { .. } }` for the
/// viewmodel half (docs/design/runtime/state_management_design.md). `view!` is not a real macro (never invoked/expanded — see
/// `elwindui_macros::component`'s own doc comment); its tokens are read as DSL text.
/// `#[elwindui::dsl_enum] enum Name { A, B, C }` opts a plain user `enum` into the same
/// `match`/`if let` exhaustiveness checking a DSL-text `enum` always got — see
/// `elwindui_macros::dsl_enum`'s own doc comment.
pub use elwindui_macros::{
    class, component, dsl_enum, dsl_struct, environment_key, main, new, store, template_view,
    theme, viewmodel,
};
/// SVG loading (`load_svg_file`/`load_svg_bytes`/`load_svg_str`, `SvgLoader`) — backends never
/// depend on this crate directly, only on the `elwindui_core::graphics::VectorImage` it produces
/// (SVG読み込み・ベクター描画対応 実装指示書§1.5/§4.3).
#[cfg(feature = "svg")]
pub use elwindui_svg as svg;

/// Initializes the native UI runtime selected for the current operating system.
///
/// Call this once at the start of `main`, before creating a window. On Windows it activates the
/// Windows App SDK dynamic dependency required by WinUI 3 and Win2D; the other native backends
/// currently need no process-wide bootstrap.
#[derive(Debug, Clone)]
pub struct InitError(String);

impl std::fmt::Display for InitError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for InitError {}

#[cfg(all(target_os = "windows", feature = "backend-winui3"))]
pub fn init() -> Result<(), InitError> {
    elwindui_backend_winui3::init().map_err(|error| InitError(error.to_string()))
}

#[cfg(any(
    all(target_os = "macos", feature = "backend-appkit"),
    all(target_os = "linux", feature = "backend-gtk4"),
))]
pub fn init() -> Result<(), InitError> {
    #[cfg(all(target_os = "macos", feature = "backend-appkit"))]
    {
        elwindui_backend_appkit::init().map_err(|error| InitError(error.to_string()))
    }
    #[cfg(all(target_os = "linux", feature = "backend-gtk4"))]
    {
        elwindui_backend_gtk4::init().map_err(|error| InitError(error.to_string()))
    }
}

#[cfg(all(target_os = "macos", feature = "backend-appkit"))]
pub use elwindui_backend_appkit as backend;
#[cfg(all(target_os = "linux", feature = "backend-gtk4"))]
pub use elwindui_backend_gtk4 as backend;
#[cfg(all(target_os = "windows", feature = "backend-winui3"))]
pub use elwindui_backend_winui3 as backend;

#[cfg(all(target_os = "macos", not(feature = "backend-appkit")))]
compile_error!("elwindui on macOS requires the `backend-appkit` feature");
#[cfg(all(target_os = "windows", not(feature = "backend-winui3")))]
compile_error!("elwindui on Windows requires the `backend-winui3` feature");
#[cfg(all(target_os = "linux", not(feature = "backend-gtk4")))]
compile_error!("elwindui on Linux requires the `backend-gtk4` feature");
#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
compile_error!("elwindui supports only macOS, Windows, and Linux");

/// `elwindui_core::ui`(共通トレイト/仮想 builtin)と、有効化中バックエンドの
/// ネイティブ builtin 実装(`Window`/`Button`等)を1つの名前空間にまとめたもの。
/// `elwindui-backend-appkit`/`elwindui-backend-winui3`はいずれも`native_ui`モジュール(非公開)の
/// 内容をクレートルート直下に再エクスポートしている(各クレートの`src/lib.rs`参照)ため、
/// ここではそのクレートルートを丸ごとglobする。
///
/// Typed template-parent writes are capability-gated.  A generated component's computed field is
/// readable through `TemplateProperty<KEY>` but does not receive
/// `WritableTemplateProperty<KEY>`:
///
/// ```compile_fail
/// use elwindui::{component, template_view};
/// use elwindui::ui::{Control, TextArea};
///
/// #[component(inherits Control)]
/// struct ReadOnlyTwoWayProbe { // CF9
///     #[prop(default = String::from("source"))]
///     source: String,
///
///     #[computed(expr = source.clone())]
///     read_only_value: String,
///
///     template: template_view!(|probe: Self| {
///         TextArea {
///             text <=> probe.read_only_value
///         }
///     }),
/// }
///
/// #[component]
/// impl ReadOnlyTwoWayProbe {}
///
/// fn main() {}
/// ```
///
/// The target is declared in the lambda-style header; the old headerless and inferred forms are
/// rejected:
///
/// ```compile_fail
/// use elwindui::template_view;
/// use elwindui::ui::TextBlock;
///
/// fn main() {
///     let _ = template_view!({ TextBlock { text: "missing target" } }); // CF1
/// }
/// ```
///
/// ```compile_fail
/// use elwindui::template_view;
/// use elwindui::ui::TextBlock;
///
/// fn main() {
///     let _ = template_view!(|control| { TextBlock { text: "missing type" } }); // CF2
/// }
/// ```
///
/// The header has exactly one identifier and one target type:
///
/// ```compile_fail
/// use elwindui::template_view;
/// use elwindui::ui::{Control, TextBlock};
///
/// fn main() {
///     let _ = template_view!(|first: Control, second: Control| { // CF3
///         TextBlock { text: "two parameters" }
///     });
/// }
/// ```
///
/// ```compile_fail
/// use elwindui::template_view;
/// use elwindui::ui::{Control, TextBlock};
///
/// fn main() {
///     let _ = template_view!(|(control,): Control| { // CF4
///         TextBlock { text: "destructured parameter" }
///     });
/// }
/// ```
///
/// `Self` is reserved for a component's default `template:` pseudo-field, while that field must
/// use `Self` rather than a concrete component type:
///
/// ```compile_fail
/// use elwindui::template_view;
/// use elwindui::core::ui::{Control, ControlTemplate, TextBlock};
///
/// fn standalone_template() -> ControlTemplate<Control> { // CF5
///     template_view!(|control: Self| { TextBlock { text: "standalone Self" } })
/// }
///
/// fn main() {}
/// ```
///
/// ```compile_fail
/// use elwindui::{component, template_view};
/// use elwindui::ui::{Control, TextBlock};
///
/// #[component(inherits Control)]
/// struct ConcreteDefaultTargetProbe { // CF6
///     template: template_view!(|control: Control| {
///         TextBlock { text: "concrete component target" }
///     }),
/// }
///
/// #[component]
/// impl ConcreteDefaultTargetProbe {}
///
/// fn main() {}
/// ```
///
/// The former marker attribute is not part of the public API:
///
/// ```compile_fail
/// #[elwindui::control_template] // CF7
/// fn removed_control_template_api() {}
///
/// fn main() {}
/// ```
///
/// Only the alias declared in the header is reserved inside the template body:
///
/// ```compile_fail
/// use elwindui::{component, template_view};
/// use elwindui::ui::{Control, TextBlock};
///
/// #[component(inherits Control)]
/// struct AliasShadowProbe { // CF8
///     template: template_view!(|control: Self| {
///         let control = TextBlock {};
///         TextBlock { text: "shadowed alias" }
///     }),
/// }
///
/// #[component]
/// impl AliasShadowProbe {}
///
/// fn main() {}
/// ```
///
/// An event setter against the same computed field is rejected before runtime as well:
///
/// ```compile_fail
/// use elwindui::{component, template_view};
/// use elwindui::ui::{Control, TextBlock};
///
/// #[component(inherits Control)]
/// struct ReadOnlyEventWriteProbe { // CF10
///     #[prop(default = String::from("source"))]
///     source: String,
///
///     #[computed(expr = source.clone())]
///     read_only_value: String,
///
///     template: template_view!(|probe: Self| {
///         TextBlock {
///             text: probe.read_only_value,
///             on_tapped: |_event| {
///                 probe
///                     .set_read_only_value(String::from("illegal"));
///             }
///         }
///     }),
/// }
///
/// #[component]
/// impl ReadOnlyEventWriteProbe {}
///
/// fn main() {}
/// ```
///
/// A template without a typed property-parent access remains valid for any `ControlExt` target:
///
/// ```
/// use elwindui::template_view;
/// use elwindui::core::ui::{Control, ControlTemplate, TextBlock};
///
/// fn main() {
///     let _: ControlTemplate<Control> = template_view!(|control: Control| {
///         TextBlock { text: "framework target" }
///     });
/// }
/// ```
///
/// A target that is not a valid `ControlExt` target is rejected at the public boundary:
///
/// ```compile_fail
/// use elwindui::template_view;
/// use elwindui::core::ui::{ControlTemplate, TextBlock};
///
/// fn main() {
///     let _: ControlTemplate<String> = template_view!(|value: String| { // CF11
///         TextBlock { text: "invalid target" }
///     });
/// }
/// ```
///
/// External generated-component shapes keep their writable surface at the defining crate. A
/// computed field is readable, but it is not an external construction property:
///
/// ```compile_fail
/// use elwindui::component;
/// use elwindui::ui::VerticalLayout;
///
/// #[component(inherits VerticalLayout)]
/// struct ExternalComputedWriteProbe {
///     body: view! {
///         elwindui_external_component_fixture::ExternalShapeProbe {
///             computed_value: 7
///         }
///     },
/// }
///
/// #[component]
/// impl ExternalComputedWriteProbe {}
///
/// fn main() {}
/// ```
///
/// A computed field also cannot be used as an external two-way target, even when the binding
/// source has the matching `usize` type:
///
/// ```compile_fail
/// use elwindui::component;
/// use elwindui::ui::VerticalLayout;
///
/// #[component(inherits VerticalLayout)]
/// struct ExternalComputedTwoWayProbe {
///     #[prop(default = 0)]
///     value: usize,
///
///     body: view! {
///         elwindui_external_component_fixture::ExternalShapeProbe {
///             computed_value <=> value
///         }
///     },
/// }
///
/// #[component]
/// impl ExternalComputedTwoWayProbe {}
///
/// fn main() {}
/// ```
///
/// Private state is likewise not writable through a qualified external component path:
///
/// ```compile_fail
/// use elwindui::component;
/// use elwindui::ui::VerticalLayout;
///
/// #[component(inherits VerticalLayout)]
/// struct ExternalStateWriteProbe {
///     body: view! {
///         elwindui_external_component_fixture::ExternalShapeProbe {
///             private_state: "illegal"
///         }
///     },
/// }
///
/// #[component]
/// impl ExternalStateWriteProbe {}
///
/// fn main() {}
/// ```
///
/// Inherited generated `Vec<Rc<T>>` content is a separate capability boundary: the current
/// dynamic-child host is generated for content declared directly by the target component. An
/// inherited external content owner therefore fails statically until that capability is addressed
/// by [follow-up Issue #194](https://github.com/puchinya/elwindui/issues/194); no non-reactive
/// forwarding bridge is synthesized:
///
/// ```compile_fail
/// use elwindui::{component, template_view};
/// use elwindui::ui::Control;
///
/// #[component(inherits Control)]
/// struct InheritedExternalVecContentProbe {
///     #[prop(default = Vec::new())]
///     labels: Vec<String>,
///
///     template: template_view!(|probe: Self| {
///         elwindui_external_component_fixture::DerivedExternalTabs {
///             for label in labels {
///                 elwindui_external_component_fixture::ExternalProbeItem {
///                     title: label
///                 }
///             }
///         }
///     }),
/// }
///
/// #[component]
/// impl InheritedExternalVecContentProbe {}
///
/// fn main() {}
/// ```
///
/// A deferred view (`view! { .. }` written as an attribute value, e.g. `context_popup: view! {
/// .. }`) may only be assigned to a property declared `ViewFactory`/`Option<ViewFactory>` — on a
/// same-crate `#[elwindui::component]`-declared type this is caught by static DSL validation, but
/// a real builtin (`TextBlock`, every other type re-exported here) has no such local type
/// information for the validator to check against, so this is instead enforced by a generated
/// compile-time assertion reaching all the way into the real builtin's own declared property type
/// (PR #165 review remediation, A4; `docs/specs/dsl_spec.md` rule 37):
///
/// ```compile_fail
/// #[elwindui::component]
/// struct InvalidDeferredViewTarget {
///     body: view! {
///         TextBlock {
///             // `text` is declared `String`, not `ViewFactory`/`Option<ViewFactory>` — this
///             // must fail to compile, not silently coerce or panic at runtime.
///             text: view! {
///                 TextBlock { text: "nope" }
///             },
///         }
///     },
/// }
///
/// #[elwindui::component]
/// impl InvalidDeferredViewTarget {}
/// ```
///
/// while the matching `context_popup` assignment (a real `ViewFactory`-typed builtin property)
/// compiles: see `crates/elwindui/tests/context_menu_and_popup.rs`'s many
/// `declarative_context_popup_*` tests.
pub mod ui {
    #[cfg(all(target_os = "macos", feature = "backend-appkit"))]
    pub use elwindui_backend_appkit::*;
    #[cfg(all(target_os = "linux", feature = "backend-gtk4"))]
    pub use elwindui_backend_gtk4::*;
    #[cfg(all(target_os = "windows", feature = "backend-winui3"))]
    pub use elwindui_backend_winui3::*;
    pub use elwindui_core::ui::*;
}

/// What the operating system says once, when a value is made from it: a `#[param]` may use these
/// functions as its default. See docs/specs/dsl_spec.md §8.
pub mod env {
    /// The language the user prefers most, as a BCP 47 tag such as `ja-JP`. `en-US` if the system
    /// does not tell.
    pub fn locale() -> String {
        preferred_language().map_or_else(|| "en-US".to_string(), |(language, _)| language)
    }

    /// The direction that language is written in: `"ltr"` or `"rtl"`.
    pub fn direction() -> &'static str {
        match preferred_language() {
            Some((_, true)) => "rtl",
            _ => "ltr",
        }
    }

    #[cfg(all(target_os = "macos", feature = "backend-appkit"))]
    use elwindui_backend_appkit::env::preferred_language;
    #[cfg(all(target_os = "windows", feature = "backend-winui3"))]
    use elwindui_backend_winui3::env::preferred_language;

    #[cfg(not(any(
        all(target_os = "macos", feature = "backend-appkit"),
        all(target_os = "windows", feature = "backend-winui3")
    )))]
    fn preferred_language() -> Option<(String, bool)> {
        None
    }
}

/// `platform::file_dialog` etc. See docs/specs/platform_spec.md.
#[cfg(all(target_os = "macos", feature = "backend-appkit"))]
pub mod platform {
    pub use elwindui_backend_appkit::platform::file_dialog;
}

/// See the `backend-appkit` `platform` module above. WinUI3 verification state is recorded in
/// `docs/status/backend_status.md`.
#[cfg(all(target_os = "windows", feature = "backend-winui3"))]
pub mod platform {
    pub use elwindui_backend_winui3::platform::file_dialog;
}

/// `application::run(startup)` initializes the native GUI loop and invokes `startup` on its UI
/// thread; `application::exit()` cleanly closes retained tray icons and windows and exits the loop;
/// `application::set_activation_policy(policy)` / `activation_policy()` controls Dock / switcher
/// presence for tray-resident apps. All must be called from the UI thread.
#[cfg(all(target_os = "macos", feature = "backend-appkit"))]
pub mod application {
    pub use elwindui_backend_appkit::application::{
        ActivationPolicy, activation_policy, exit, run, set_activation_policy,
    };
}

/// See the `backend-appkit` `application` module above. WinUI3 verification state is recorded in
/// `docs/status/backend_status.md`.
#[cfg(all(target_os = "windows", feature = "backend-winui3"))]
pub mod application {
    pub use elwindui_backend_winui3::application::{
        ActivationPolicy, activation_policy, exit, run, set_activation_policy,
    };
}

#[cfg(all(target_os = "linux", feature = "backend-gtk4"))]
pub mod application {
    pub use elwindui_backend_gtk4::application::{
        ActivationPolicy, activation_policy, exit, run, set_activation_policy,
    };
}
