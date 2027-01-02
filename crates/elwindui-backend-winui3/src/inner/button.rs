//! The XAML `Button` and its click handler.

use crate::bindings::Microsoft::UI::Xaml::Controls::{Button as XamlButton, Control};
use crate::bindings::Microsoft::UI::Xaml::Input::{
    KeyboardAccelerator, KeyboardAcceleratorInvokedEventArgs,
};
use crate::bindings::Microsoft::UI::Xaml::Media::Brush;
use crate::bindings::Microsoft::UI::Xaml::{Application, RoutedEventHandler, Style};
use crate::ffi::{AnyView, UiCallbackRegistryOwner, invoke_ui_event_callback};
use elwindui_core::ui::ButtonRole;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use windows::Foundation::PropertyValue;
use windows::Foundation::TypedEventHandler;
use windows::System::VirtualKey;
use windows::core::{HSTRING, Interface};

/// Raw `XamlButton` + click wiring — composed by `native_ui::WinUi3ButtonPeer`.
///
/// Every native callback is registered through `callbacks`, so [`InnerButton::dispose`] (or the
/// final drop) removes them from the UI-thread callback registry. The click slot itself is
/// replaced with `None` on dispose, so a delegate that races with teardown is a no-op.
pub(crate) struct InnerButton {
    handle: AnyView,
    xaml: XamlButton,
    on_click: Rc<RefCell<Option<Rc<dyn Fn()>>>>,
    callbacks: UiCallbackRegistryOwner,
    /// Registry id of the current Enter accelerator's callback, released whenever the
    /// accelerator is replaced or removed so toggling `is_default` never accumulates entries.
    default_accelerator_callback: Cell<Option<usize>>,
}

impl InnerButton {
    pub(crate) fn new() -> Self {
        let xaml = XamlButton::new().expect("Button::new");
        let handle = AnyView::from(xaml.clone());
        let this = Self {
            handle,
            xaml,
            on_click: Rc::new(RefCell::new(None)),
            callbacks: UiCallbackRegistryOwner::default(),
            default_accelerator_callback: Cell::new(None),
        };
        {
            let callback_id = this.callbacks.register_event(this.click_dispatcher());
            let _ = this.xaml.Click(&RoutedEventHandler::new(move |_, _| {
                invoke_ui_event_callback(callback_id);
                Ok(())
            }));
        }
        this
    }

    pub(crate) fn handle(&self) -> AnyView {
        self.handle.clone()
    }

    pub(crate) fn set_enabled(&self, enabled: bool) {
        let _ = self.xaml.SetIsEnabled(enabled);
    }

    pub(crate) fn set_on_click(&self, callback: Option<Box<dyn Fn()>>) {
        *self.on_click.borrow_mut() = callback.map(Rc::from);
    }

    /// Removes the click callback and every callback-registry entry this button owns.
    /// Idempotent.
    pub(crate) fn dispose(&self) {
        self.on_click.borrow_mut().take();
        self.default_accelerator_callback.take();
        self.callbacks.clear();
    }

    /// A registry callback that runs the current click callback. The callback is cloned out of
    /// its slot before it runs, so it may replace itself or dispose this button reentrantly.
    fn click_dispatcher(&self) -> Rc<dyn Fn()> {
        let slot = self.on_click.clone();
        Rc::new(move || {
            let callback = slot.borrow().clone();
            if let Some(callback) = callback {
                callback();
            }
        })
    }

    pub(crate) fn set_text(&self, text: &str) {
        if let Ok(value) = PropertyValue::CreateString(&HSTRING::from(text)) {
            let _ = self.xaml.SetContent(&value);
        }
    }

    /// Applies a `ButtonRole`'s native emphasis, always resetting the previous role's treatment
    /// first so switching roles at runtime can't leave a stale style behind.
    ///
    /// Asymmetric with AppKit, and honestly so:
    ///
    /// - `Primary` maps to the real Fluent `AccentButtonStyle`, looked up from the application
    ///   resources — the direct counterpart of AppKit's accent `bezelColor`.
    /// - `Destructive` has **no** WinUI 3 built-in equivalent of AppKit's `hasDestructiveAction`.
    ///   Fluent expects destructive intent to be carried by wording and confirmation, not by a
    ///   stock red button style. Rather than invent one, this clears the style and sets the
    ///   foreground to the system critical brush, which is the closest honest approximation.
    ///   Recorded as a known gap in `docs/status/control_status.md`, the same way
    ///   `PasswordBox::reveal_enabled`'s reverse asymmetry already is.
    pub(crate) fn set_role(&self, role: ButtonRole) {
        let style = match role {
            ButtonRole::Primary => lookup_resource::<Style>("AccentButtonStyle"),
            ButtonRole::Normal | ButtonRole::Destructive => None,
        };
        let _ = self.xaml.SetStyle(style.as_ref());

        if role == ButtonRole::Destructive {
            let foreground = lookup_resource::<Brush>("SystemFillColorCriticalBrush");
            let _ = self.xaml.SetForeground(foreground.as_ref());
        } else if let Ok(control) = self.xaml.clone().cast::<Control>() {
            // `SetForeground(None)` creates a local null DependencyProperty value and therefore
            // hides AccentButtonStyle's own foreground. Clear the local value so the active
            // Fluent style supplies a readable theme-aware label color.
            let _ = crate::render::clear_control_foreground(&control);
        }
    }

    /// Makes this the window's default button, so Enter activates it.
    ///
    /// WinUI 3's `Button` has no `IsDefault` (that lives on `ContentDialog`'s buttons only), so
    /// this uses the general mechanism: an `Enter` `KeyboardAccelerator`. The accelerator is added
    /// once and removed when unset, rather than accumulating one per call. The replaced
    /// accelerator's registry callback is released at the same time.
    pub(crate) fn set_is_default(&self, is_default: bool) {
        let Ok(accelerators) = self.xaml.KeyboardAccelerators() else {
            return;
        };
        let _ = accelerators.Clear();
        if let Some(previous) = self.default_accelerator_callback.take() {
            self.callbacks.unregister_event(previous);
        }
        if !is_default {
            return;
        }
        if let Ok(accelerator) = KeyboardAccelerator::new() {
            let _ = accelerator.SetKey(VirtualKey::Enter);
            let callback_id = self.callbacks.register_event(self.click_dispatcher());
            self.default_accelerator_callback.set(Some(callback_id));
            let _ = accelerator.Invoked(&TypedEventHandler::<
                KeyboardAccelerator,
                KeyboardAcceleratorInvokedEventArgs,
            >::new(move |_, args| {
                invoke_ui_event_callback(callback_id);
                if let Some(args) = args.cloned() {
                    let _ = args.SetHandled(true);
                }
                Ok(())
            }));
            let _ = accelerators.Append(&accelerator);
        }
    }
}

/// Resolves a Fluent theme resource by key from `Application.Current.Resources`.
///
/// Returns `None` rather than panicking when the key is missing or has another type: the Fluent
/// resource dictionary is only fully populated once `XamlControlsResources` is merged in, and a
/// button that renders unstyled is a far better failure than one that aborts the app.
fn lookup_resource<T: Interface>(key: &str) -> Option<T> {
    let resources = Application::Current().ok()?.Resources().ok()?;
    let key = PropertyValue::CreateString(&HSTRING::from(key)).ok()?;
    let value = resources.Lookup(&key).ok()?;
    value.cast::<T>().ok()
}

/// Windows-only hosted-XAML regression tests. The `AnyView::measure`/`arrange` `Width`/`Height`
/// stickiness case below needs a real `Application`; the text-style and Window lifecycle checks
/// intentionally share that one application instance because WinUI 3 cannot be started twice in
/// one test process.
/// bug — see that method's own doc comment and `docs/design/backends/winui3_backend_design.md`'s "`AnyView::
/// measure` resets `Width`/`Height` to `NaN`..." section for the full root cause. Needs a real,
/// fully-hosted `Application` (via `crate::application::run`/the C++/WinRT shim) — not just COM/
/// Bootstrap `init()` — because `Button`'s default style/template only resolves once `Application.
/// Resources` actually has `XamlControlsResources` merged in; without that, `Button::new()` would
/// either fail outright or always measure at 0 regardless of this bug, defeating the test.
#[cfg(test)]
mod hosted_xaml_regression_tests {
    use super::*;
    use crate::bindings::Microsoft;
    use crate::bindings::Microsoft::UI::Xaml::Controls::{
        Canvas, Control, TextBlock, TextBox as XamlTextBox, ToolTip as XamlToolTip, ToolTipService,
    };
    use crate::bindings::Microsoft::UI::Xaml::Media::{
        FontFamily as XamlFontFamily, SolidColorBrush,
    };
    use crate::bindings::Microsoft::UI::Xaml::Window as XamlWindow;
    use crate::bindings::winui_text::{FontStretch as XamlFontStretch, FontStyle as XamlFontStyle};
    use crate::inner::InnerWindow;
    use crate::render::{
        WinUi3TextBackend, apply_cascaded_text_style_to_control, apply_text_style_to_control,
        apply_text_style_to_text_block, apply_text_style_to_text_block_with_foreground,
    };
    use elwindui_core::base::{Rect, Size as CoreSize};
    use elwindui_core::graphics::{
        Brush, CascadedTextStyle, Color, ComputedTextStyle, FontFamily, FontStretch, FontStyle,
        FontWeight, TextBackend, TextMeasureRequest, TextWrapping,
    };
    use elwindui_core::ui::{
        ButtonExt, LayoutExt, UIElement, UIElementExt, VerticalLayout, VerticalLayoutExt, WindowExt,
    };
    use std::cell::{Cell, RefCell};
    use std::rc::{Rc, Weak};
    use windows::Foundation::IPropertyValue;
    use windows::Foundation::TypedEventHandler;
    use windows::core::{HSTRING, Interface};

    thread_local! {
        static TEST_CALLBACK_OWNERS: RefCell<Vec<crate::ffi::UiCallbackRegistryOwner>> = const { RefCell::new(Vec::new()) };
        static GETTING_FOCUS_PROBE: Cell<Option<crate::bindings::Microsoft::UI::Xaml::FocusState>> = const { Cell::new(None) };
    }

    #[elwindui_macros::class(inherits = elwindui_core::ui::UIElement)]
    struct ReentrantMeasureProbe {
        reentered: Cell<bool>,
        self_weak: RefCell<Weak<dyn ReentrantMeasureProbeExt>>,
    }

    #[elwindui_macros::class]
    impl ReentrantMeasureProbe {
        #[overrides]
        fn measure_override(&self, _available: CoreSize) -> CoreSize {
            if !self.reentered.replace(true) {
                if let Some(probe) = self.self_weak.borrow().upgrade() {
                    let element: Rc<dyn UIElementExt> = probe;
                    element.invalidate_measure();
                }
            }
            CoreSize {
                width: 160.0,
                height: 48.0,
            }
        }

        fn construct() -> Self {
            Self {
                base: UIElement::construct(),
                reentered: Cell::new(false),
                self_weak: RefCell::new(__self_weak.clone()),
            }
        }
    }

    /// Issue #350 live clip regression results (see `run_live_clip_regression`).
    #[derive(Clone, Debug, Default)]
    struct LiveClipResult {
        focused_before: bool,
        partial_clip: Option<(f32, f32, f32, f32)>,
        partial_tab_stop: bool,
        partial_same_element: bool,
        hidden_clip: Option<(f32, f32, f32, f32)>,
        hidden_hit_test_visible: bool,
        hidden_tab_stop: bool,
        hidden_xaml_focused: bool,
        hidden_core_focused: bool,
        hidden_same_element: bool,
        restored_clip: Option<(f32, f32, f32, f32)>,
        restored_hit_test_visible: bool,
        restored_tab_stop: bool,
        restored_same_element: bool,
    }

    thread_local! {
        static LIVE_CLIP_RESULT: RefCell<Option<LiveClipResult>> = const { RefCell::new(None) };
    }

    /// Issue #350: the focused native TextBox of the live focus-regression host, under its root
    /// made a `clip_to_bounds` container. Partly clipped, its XAML `UIElement.Clip` is the visible
    /// local rect (XAML input outside it is checked by real clicks in
    /// `tests/e2e/tabview-native-custom.md`, because `FindElementsInHostCoordinates` reports no
    /// element at all in this test process). Fully clipped (the CustomTabView non-selected page
    /// shape), it releases XAML and Core focus, hit testing and tab stop while staying the same
    /// parented element, and regains input once unclipped. Runs synchronously so the global
    /// relayout history used by the later scheduler probes sees none of it.
    fn run_live_clip_regression(
        host: &crate::host::TreeHost,
        text_box: &Rc<elwindui_core::ui::TextBox>,
    ) -> LiveClipResult {
        use crate::host::native_clip_tests::projected_native;
        let root = host.hosted_tree_for_test().expect("focus host tree");
        let owner = text_box.render_group_id();
        let core_focused = || {
            host.focus_tracker_for_test()
                .focused()
                .is_some_and(|focused| focused.render_group_id() == owner)
        };
        let mut result = LiveClipResult::default();
        let original = projected_native(host, owner).element;
        result.focused_before = projected_native(host, owner).xaml_focused && core_focused();

        root.set_clip_to_bounds(Some(true));
        root.set_height(12.0);
        root.flush_interactive_relayout();
        let partial = projected_native(host, owner);
        result.partial_clip = partial.clip;
        result.partial_tab_stop = partial.tab_stop;
        result.partial_same_element = partial.element == original;

        root.set_height(0.0);
        root.flush_interactive_relayout();
        let hidden = projected_native(host, owner);
        result.hidden_clip = hidden.clip;
        result.hidden_hit_test_visible = hidden.hit_test_visible;
        result.hidden_tab_stop = hidden.tab_stop;
        result.hidden_xaml_focused = hidden.xaml_focused;
        result.hidden_core_focused = core_focused();
        result.hidden_same_element = hidden.element == original;

        root.set_height(120.0);
        root.set_clip_to_bounds(None);
        root.flush_interactive_relayout();
        let restored = projected_native(host, owner);
        result.restored_clip = restored.clip;
        result.restored_hit_test_visible = restored.hit_test_visible;
        result.restored_tab_stop = restored.tab_stop;
        result.restored_same_element = restored.element == original;
        result
    }

    fn enqueue_test_callback(callback: Rc<dyn Fn()>) {
        let owner = crate::ffi::UiCallbackRegistryOwner::default();
        let callback_id = owner.register_one_shot_event(callback);
        TEST_CALLBACK_OWNERS.with(|owners| owners.borrow_mut().push(owner));
        let queue = Microsoft::UI::Dispatching::DispatcherQueue::GetForCurrentThread()
            .expect("DispatcherQueue::GetForCurrentThread");
        let handler = Microsoft::UI::Dispatching::DispatcherQueueHandler::new(move || {
            invoke_ui_event_callback(callback_id);
            Ok(())
        });
        let _ = queue.TryEnqueue(&handler);
    }

    #[derive(Clone, Debug, Default)]
    struct ProgrammaticFocusRegressionResult {
        non_tab_stop_returned: bool,
        non_tab_stop_core_unfocused: bool,
        non_tab_stop_native_unfocused: bool,
        pointer_native_focus_returned: bool,
        pointer_native_loaded: bool,
        pointer_focus_core_pointer: bool,
        pointer_focus_native_focused: bool,
        pointer_focus_got_count: usize,
        pointer_focus_lost_count: usize,
        pointer_same_target_returned: bool,
        pointer_same_target_core_pointer: bool,
        pointer_same_target_got_count: usize,
        pointer_same_target_lost_count: usize,
        first_focus_returned: bool,
        first_focus_core_programmatic: bool,
        getting_focus_observed: bool,
        getting_focus_programmatic: bool,
        first_focus_event_count: usize,
        second_focus_returned: bool,
        second_focus_event_count: usize,
    }

    fn native_batch_root(count: usize) -> (Rc<dyn UIElementExt>, Vec<AnyView>) {
        let root = VerticalLayout::new();
        root.set_spacing(4.0);
        let mut views = Vec::with_capacity(count);
        for index in 0..count {
            let button = elwindui_core::ui::Button::new();
            button.set_text(&format!("Loaded batch button {index}"));
            views.push(crate::native_ui::__IntoAnyView::into_any_view(&button));
            root.children().add(button);
        }
        (root, views)
    }

    fn readiness_measure_pass_count(history: &[crate::host::RelayoutRealizationRecord]) -> usize {
        // This hosted session now contains the focus-correlation TreeHost as well as the
        // readiness probe. Select the probe's most recently-created host id before counting its
        // own InteractiveFlush records; the global diagnostic history is intentionally shared by
        // all TreeHosts in the one-Application test process.
        let probe_id = history
            .iter()
            .filter(|record| {
                record.source == crate::host::RelayoutSource::SetTreeInitial
                    && record.kind == elwindui_core::ui::InvalidationKind::Measure
            })
            .map(|record| record.diagnostic_id)
            .max();
        history
            .iter()
            .filter(|record| {
                Some(record.diagnostic_id) == probe_id
                    && record.source == crate::host::RelayoutSource::InteractiveFlush
                    && record.kind == elwindui_core::ui::InvalidationKind::Measure
            })
            .count()
    }

    fn assert_text_style_round_trip(canvas: &Canvas) {
        let style = ComputedTextStyle {
            font_family: FontFamily::new("Consolas, Segoe UI"),
            font_size: 24.0,
            font_weight: FontWeight(650),
            font_style: FontStyle::Italic,
            font_stretch: FontStretch::SemiExpanded,
            character_spacing: 80,
            foreground: Brush::Solid(Color::rgb(0, 102, 204)),
        };

        let text = TextBlock::new().expect("TextBlock::new");
        text.SetText(&HSTRING::from("The quick brown fox"))
            .expect("TextBlock.SetText");
        apply_text_style_to_text_block(&text, &style).expect("apply TextBlock text style");
        let text_element: crate::bindings::Microsoft::UI::Xaml::FrameworkElement = text
            .clone()
            .cast()
            .expect("TextBlock implements FrameworkElement");
        canvas
            .Children()
            .expect("Canvas.Children")
            .Append(&text_element)
            .expect("append TextBlock");

        assert_eq!(
            text.FontFamily()
                .expect("TextBlock.FontFamily")
                .Source()
                .expect("FontFamily.Source")
                .to_string_lossy(),
            "Consolas, Segoe UI"
        );
        assert_eq!(text.FontSize().expect("TextBlock.FontSize"), 24.0);
        assert_eq!(text.FontWeight().expect("TextBlock.FontWeight").Weight, 650);
        assert_eq!(
            text.FontStyle().expect("TextBlock.FontStyle"),
            XamlFontStyle::Italic
        );
        assert_eq!(
            text.FontStretch().expect("TextBlock.FontStretch"),
            XamlFontStretch::SemiExpanded
        );
        assert_eq!(
            text.CharacterSpacing().expect("TextBlock.CharacterSpacing"),
            80
        );
        let foreground: SolidColorBrush = text
            .Foreground()
            .expect("TextBlock.Foreground")
            .cast()
            .expect("solid foreground brush");
        let color = foreground.Color().expect("SolidColorBrush.Color");
        assert_eq!((color.R, color.G, color.B), (0, 102, 204));

        // An absent ElwindUI foreground must remove this local blue brush rather than retaining
        // it on the reused XAML child. The resource-backed value is intentionally not compared to
        // a fixed RGB value: its exact color is owned by the active Windows appearance.
        apply_text_style_to_text_block_with_foreground(&text, &style, None)
            .expect("clear TextBlock foreground");
        let cleared_foreground: SolidColorBrush = text
            .Foreground()
            .expect("cleared TextBlock.Foreground")
            .cast()
            .expect("solid cleared foreground brush");
        let cleared_color = cleared_foreground
            .Color()
            .expect("cleared SolidColorBrush.Color");
        assert_ne!(
            (cleared_color.R, cleared_color.G, cleared_color.B),
            (0, 102, 204),
            "clear must not retain the prior explicit foreground"
        );

        let native = XamlTextBox::new().expect("TextBox::new");
        let control: Control = native.clone().cast().expect("TextBox implements Control");
        let default_font_size = control.FontSize().expect("default Control.FontSize");
        apply_text_style_to_control(&control, &style).expect("apply native control text style");
        assert_eq!(control.FontSize().expect("Control.FontSize"), 24.0);
        assert_eq!(
            control.FontWeight().expect("Control.FontWeight").Weight,
            650
        );
        assert_eq!(
            control.FontStyle().expect("Control.FontStyle"),
            XamlFontStyle::Italic
        );

        // Clearing every local text DependencyProperty (an unset `CascadedTextStyle` field)
        // rather than materializing a fixed ElwindUI default. The resolved value therefore
        // returns to the live XAML theme resource on the same reused control.
        apply_cascaded_text_style_to_control(&control, &CascadedTextStyle::default())
            .expect("clear native control text style");
        assert_eq!(
            control.FontSize().expect("cleared Control.FontSize"),
            default_font_size
        );

        // A named family must be replaceable with the backend default on the same reused element.
        let system_style = ComputedTextStyle {
            font_family: FontFamily::system(),
            ..style.clone()
        };
        apply_text_style_to_text_block(&text, &system_style).expect("reset TextBlock font family");
        let expected_system = XamlFontFamily::XamlAutoFontFamily()
            .expect("XamlAutoFontFamily")
            .Source()
            .expect("XamlAutoFontFamily.Source")
            .to_string_lossy();
        assert_eq!(
            text.FontFamily()
                .expect("reset TextBlock.FontFamily")
                .Source()
                .expect("reset FontFamily.Source")
                .to_string_lossy(),
            expected_system
        );

        let backend = WinUi3TextBackend;
        let small = ComputedTextStyle {
            font_size: 12.0,
            ..system_style.clone()
        };
        let large = ComputedTextStyle {
            font_size: 24.0,
            ..system_style.clone()
        };
        let spaced = ComputedTextStyle {
            character_spacing: 240,
            ..large.clone()
        };
        fn request(style: &ComputedTextStyle) -> TextMeasureRequest<'_> {
            TextMeasureRequest {
                text: "The quick brown fox",
                style,
                available: CoreSize {
                    width: f32::INFINITY,
                    height: f32::INFINITY,
                },
                wrapping: TextWrapping::NoWrap,
                alignment: elwindui_core::graphics::TextAlignment::Left,
                max_lines: None,
                scale: 1.0,
            }
        }
        let small_measure = backend.measure_text(&request(&small));
        let large_measure = backend.measure_text(&request(&large));
        let spaced_measure = backend.measure_text(&request(&spaced));
        assert!(large_measure.size.height > small_measure.size.height);
        assert!(spaced_measure.size.width > large_measure.size.width);

        let missing = ComputedTextStyle {
            font_family: FontFamily::new("Definitely Not A Real Font Family XYZ"),
            ..large
        };
        assert!(backend.measure_text(&request(&missing)).size.width > 0.0);
    }

    #[test]
    fn hosted_button_text_and_window_lifecycle_regressions_work() {
        // `RoutedEventHandler::new`'s generated wrapper requires `Send`, whereas `AnyView`/`Rc` are
        // deliberately UI-thread-local (same constraint `application::run`'s own `STARTUP`/
        // `WINDOWS` TLS work around — see that module's doc comment). Keeping both the view and the
        // recorded width in TLS lets the `Loaded` handler below capture nothing and stay genuinely
        // zero-argument, rather than moving a non-`Send` `AnyView` into the callback directly.
        thread_local! {
            static VIEW: RefCell<Option<AnyView>> = const { RefCell::new(None) };
            static WIDTH: RefCell<Option<f32>> = const { RefCell::new(None) };
            static NATIVE_MEASURE_COUNT_AFTER_LOADED: RefCell<Option<u32>> = const { RefCell::new(None) };
            static RELAYOUT_PASS_COUNT_BEFORE_DRAIN: RefCell<Option<u32>> = const { RefCell::new(None) };
            static RELAYOUT_PASS_COUNT_AFTER_DRAIN: RefCell<Option<u32>> = const { RefCell::new(None) };
            static RELAYOUT_PASS_COUNT_AFTER_500: RefCell<Option<u32>> = const { RefCell::new(None) };
            static LIFECYCLE_VISIBLE_AFTER_CLOSE: RefCell<Option<bool>> = const { RefCell::new(None) };
            static RETAINED_COUNT_AFTER_CLOSE: RefCell<Option<usize>> = const { RefCell::new(None) };
            static RELEASE_CALL_COUNT_AFTER_CLOSE: RefCell<Option<usize>> = const { RefCell::new(None) };
            static SIBLING_RETAINED_COUNT_AFTER_CLOSE: RefCell<Option<usize>> = const { RefCell::new(None) };
            static SIBLING_A_ALIVE_AFTER_CLOSE: RefCell<Option<bool>> = const { RefCell::new(None) };
            static SIBLING_B_ALIVE_AFTER_CLOSE: RefCell<Option<bool>> = const { RefCell::new(None) };
            static SCHEDULER_INITIAL_HISTORY: RefCell<Option<Vec<crate::host::RelayoutRealizationRecord>>> = const { RefCell::new(None) };
            static SCHEDULER_STRONGEST_HISTORY: RefCell<Option<Vec<crate::host::RelayoutRealizationRecord>>> = const { RefCell::new(None) };
            static SCHEDULER_RENDER_HISTORY: RefCell<Option<Vec<crate::host::RelayoutRealizationRecord>>> = const { RefCell::new(None) };
            static SCHEDULER_FLUSH_HISTORY: RefCell<Option<Vec<crate::host::RelayoutRealizationRecord>>> = const { RefCell::new(None) };
            static SCHEDULER_CALLBACK_BASELINE: RefCell<Option<usize>> = const { RefCell::new(None) };
            static SCHEDULER_CALLBACK_COUNT_AFTER_QUEUE: RefCell<Option<usize>> = const { RefCell::new(None) };
            static SCHEDULER_CALLBACK_COUNT_AFTER_FLUSH: RefCell<Option<usize>> = const { RefCell::new(None) };
            static SCHEDULER_CALLBACK_COUNT_AFTER_STALE: RefCell<Option<usize>> = const { RefCell::new(None) };
            static READINESS_ONE_HISTORY: RefCell<Option<Vec<crate::host::RelayoutRealizationRecord>>> = const { RefCell::new(None) };
            static READINESS_MANY_HISTORY: RefCell<Option<Vec<crate::host::RelayoutRealizationRecord>>> = const { RefCell::new(None) };
            static READINESS_ONE_NATIVE_MEASURE_COUNT: RefCell<Option<u32>> = const { RefCell::new(None) };
            static READINESS_MANY_NATIVE_MEASURE_COUNT: RefCell<Option<u32>> = const { RefCell::new(None) };
            static PROGRAMMATIC_FOCUS_RESULT: RefCell<Option<ProgrammaticFocusRegressionResult>> = const { RefCell::new(None) };
        }

        crate::init().expect("elwindui_backend_winui3::init");

        crate::application::run(move || {
            // Issue #413: startup_trampoline() must switch WinUI 3 to explicit shutdown before
            // user startup runs so closing a tray popup or transient Window never terminates a
            // tray-only app ahead of `crate::app::exit_if_idle()`.
            assert_eq!(
                crate::bindings::Microsoft::UI::Xaml::Application::Current()
                    .expect("Application::Current")
                    .DispatcherShutdownMode()
                    .expect("Application::DispatcherShutdownMode"),
                crate::bindings::Microsoft::UI::Xaml::DispatcherShutdownMode::OnExplicitShutdown,
                "WinUI 3 startup must configure DispatcherShutdownMode::OnExplicitShutdown"
            );

            // Run the hosted structural TreeHost coverage inside this existing single
            // Application session; WinUI 3 must not be bootstrapped a second time in this test
            // process.
            crate::host::live_input_surface_tests::
                live_input_surface_creation_persistence_viewport_and_source_classification();
            crate::host::live_input_surface_tests::live_set_active_discards_layout_reflow();
            crate::host::accessibility_tests::bridge_binding_and_core_snapshot();
            crate::host::native_clip_tests::clip_to_bounds_hides_and_restores_projected_children();
            crate::host::native_clip_tests::collapsed_native_control_is_hidden_in_place_not_recreated();
            crate::render::composition::hosted_island_clip_tests::
                a_moved_island_re_anchors_its_live_clip();

            // A bare, unparented `FrameworkElement` never resolves real text metrics (no
            // `XamlRoot`) — attach it to a real `Window.Content` first, exactly like
            // `reconcile_native_children` does in the real render path, so `Measure()` here
            // exercises the same conditions a real relayout pass does.
            let window = XamlWindow::new().expect("Window::new");
            let canvas = Canvas::new().expect("Canvas::new");
            let _ = window.SetContent(&canvas);

            let button = InnerButton::new();
            // A genuinely distinguishing label, not "Save"/"Open" — both already happen to exceed
            // the Fluent `Button`'s minimum width, which wouldn't by itself prove content is
            // contributing to the measured size (see this test's own history in
            // docs/design/backends/winui3_backend_design.md).
            button.set_text("a very long button label");
            let mut view = button.handle();
            view.set_tooltip(Some("hosted tooltip"))
                .expect("set hosted tooltip");
            let tooltip: XamlToolTip = ToolTipService::GetToolTip(&view.as_element())
                .expect("get hosted tooltip")
                .cast()
                .expect("tooltip is a native ToolTip");
            let tooltip: IPropertyValue = tooltip
                .Content()
                .expect("get hosted tooltip content")
                .cast()
                .expect("tooltip content is a boxed string");
            assert_eq!(
                tooltip
                    .GetString()
                    .expect("read hosted tooltip")
                    .to_string_lossy(),
                "hosted tooltip"
            );
            button.set_is_default(true);
            let accelerators = button
                .xaml
                .KeyboardAccelerators()
                .expect("Button.KeyboardAccelerators");
            assert_eq!(accelerators.Size().expect("accelerator count"), 1);
            assert_eq!(
                accelerators
                    .GetAt(0)
                    .expect("default accelerator")
                    .Key()
                    .expect("default accelerator key"),
                VirtualKey::Enter
            );
            // Toggling `is_default` must release each replaced accelerator's registry callback
            // (PR #315 review): only the click callback and at most one accelerator remain.
            let toggle_baseline = crate::ffi::ui_event_callback_count();
            let owned_baseline = button.callbacks.registration_count();
            for _ in 0..128 {
                button.set_is_default(false);
                button.set_is_default(true);
            }
            assert_eq!(crate::ffi::ui_event_callback_count(), toggle_baseline);
            assert_eq!(button.callbacks.registration_count(), owned_baseline);
            assert_eq!(accelerators.Size().expect("accelerator count"), 1);
            button.set_is_default(false);
            assert_eq!(crate::ffi::ui_event_callback_count(), toggle_baseline - 1);
            assert_eq!(accelerators.Size().expect("accelerator count"), 0);
            button.set_is_default(true);
            let element = view.as_element();
            assert!(
                !element.IsLoaded().expect("unparented Button IsLoaded"),
                "the pre-Loaded probe must remain outside the XAML tree"
            );
            crate::ffi::reset_native_measure_call_count_for_test();
            view.arrange(Rect {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
            });
            let provisional = view.measure(CoreSize {
                width: 500.0,
                height: 200.0,
            });
            assert_eq!(provisional.width, 0.0);
            assert_eq!(provisional.height, 0.0);
            assert_eq!(
                crate::ffi::native_measure_call_count_for_test(),
                0,
                "pre-Loaded AnyView::measure must not call native XAML Measure"
            );
            let _ = canvas.Children().expect("Canvas.Children").Append(&element);
            VIEW.with(|slot| *slot.borrow_mut() = Some(view));

            // A `FrameworkElement` isn't genuinely ready to report real content-driven
            // `DesiredSize`s until its `Loaded` event fires (template application/text layout are
            // only guaranteed complete by then) — `Activate()` alone doesn't guarantee this
            // synchronously, and this backend's real relayout passes only ever happen once a
            // window is already live for the same reason. Do the actual arrange/measure sequence
            // from inside `Loaded` so this test reflects genuine already-connected-window
            // conditions instead of an arbitrary earlier point.
            let loaded = RoutedEventHandler::new(move |_, _| {
                // Programmatic native-focus synchronization regression. This deliberately uses
                // a queued callback so its private host cannot contaminate the readiness probes
                // that are queued by the remainder of this Loaded handler.
                enqueue_test_callback(Rc::new(move || {
                    // the existing hosted XAML application/window rather than starting another
                    // Application instance in this test process.
                    let focus_host = Rc::new(crate::host::TreeHost::new());
                    let focus_window = XamlWindow::new().expect("focus regression Window::new");
                    use crate::native_ui::__IntoAnyView as _;
                    let focus_text_box = elwindui_core::ui::TextBox::new();
                    let focus_view = focus_text_box.into_any_view();
                    let pointer_text_box = elwindui_core::ui::TextBox::new();
                    let pointer_view = pointer_text_box.into_any_view();
                    let window_for_focus = focus_window.clone();
                    let focus_event_count = Rc::new(Cell::new(0usize));
                    let pointer_focus_got_count = Rc::new(Cell::new(0usize));
                    let pointer_focus_lost_count = Rc::new(Cell::new(0usize));
                    {
                        let focus_event_count = focus_event_count.clone();
                        focus_text_box.register_routed_handler::<()>(
                            "on_got_focus",
                            Box::new(move |_, _| {
                                focus_event_count.set(focus_event_count.get() + 1);
                            }),
                        );
                    }
                    {
                        let pointer_focus_got_count = pointer_focus_got_count.clone();
                        pointer_text_box.register_routed_handler::<()>(
                            "on_got_focus",
                            Box::new(move |_, _| {
                                pointer_focus_got_count.set(pointer_focus_got_count.get() + 1);
                            }),
                        );
                    }
                    {
                        let pointer_focus_lost_count = pointer_focus_lost_count.clone();
                        pointer_text_box.register_routed_handler::<()>(
                            "on_lost_focus",
                            Box::new(move |_, _| {
                                pointer_focus_lost_count.set(pointer_focus_lost_count.get() + 1);
                            }),
                        );
                    }
                    let focus_root = VerticalLayout::new();
                    focus_root.children().add(focus_text_box.clone());
                    focus_root.children().add(pointer_text_box.clone());
                    let focus_host_element = focus_host.as_element();
                    focus_window
                        .SetContent(&focus_host_element)
                        .expect("set focus regression Window content");
                    focus_host
                        .set_viewport(crate::host::TreeHostViewport {
                            width: Some(620.0),
                            height: Some(120.0),
                        })
                        .expect("focus regression TreeHost.set_viewport");

                    let loaded_owner = crate::ffi::UiCallbackRegistryOwner::default();
                    let focus_text_box_for_loaded = focus_text_box.clone();
                    let focus_view_for_loaded = focus_view.clone();
                    let focus_event_count_for_loaded = focus_event_count.clone();
                    let pointer_text_box_for_loaded = pointer_text_box.clone();
                    let pointer_view_for_loaded = pointer_view.clone();
                    let pointer_focus_got_count_for_loaded = pointer_focus_got_count.clone();
                    let pointer_focus_lost_count_for_loaded = pointer_focus_lost_count.clone();
                    let focus_host_for_loaded = focus_host.clone();
                    let window_for_focus_for_loaded = window_for_focus.clone();
                    let loaded_callback_id =
                        loaded_owner.register_one_shot_event(Rc::new(move || {
                            let focus_text_box_for_action = focus_text_box_for_loaded.clone();
                            let focus_view_for_action = focus_view_for_loaded.clone();
                            let focus_event_count_for_action = focus_event_count_for_loaded.clone();
                            let pointer_text_box_for_action = pointer_text_box_for_loaded.clone();
                            let pointer_view_for_action = pointer_view_for_loaded.clone();
                            let pointer_focus_got_count_for_action =
                                pointer_focus_got_count_for_loaded.clone();
                            let pointer_focus_lost_count_for_action =
                                pointer_focus_lost_count_for_loaded.clone();
                            let focus_host_for_action = focus_host_for_loaded.clone();
                            let window_for_focus_for_action = window_for_focus_for_loaded.clone();
                            enqueue_test_callback(Rc::new(move || {
                                window_for_focus_for_action
                                    .Activate()
                                    .expect("activate focus regression window");
                                let native = focus_view_for_action.as_element();
                                let mut result = ProgrammaticFocusRegressionResult::default();

                                focus_text_box_for_action.set_tab_stop(false);
                                result.non_tab_stop_returned = focus_text_box_for_action.focus();
                                result.non_tab_stop_core_unfocused = focus_text_box_for_action
                                    .focus_state()
                                    == elwindui_core::input::FocusState::Unfocused;
                                result.non_tab_stop_native_unfocused = native
                            .FocusState()
                            .map(|state| {
                                state == crate::bindings::Microsoft::UI::Xaml::FocusState::Unfocused
                            })
                                .unwrap_or(false);

                                focus_text_box_for_action.set_tab_stop(true);
                                    let result_for_pointer = Rc::new(RefCell::new(result));
                                    let result_for_pointer_callback = result_for_pointer.clone();
                                    let pointer_text_box_for_after = pointer_text_box_for_action.clone();
                                let pointer_view_for_after = pointer_view_for_action.clone();
                                let pointer_focus_got_count_for_after =
                                    pointer_focus_got_count_for_action.clone();
                                let pointer_focus_lost_count_for_after =
                                    pointer_focus_lost_count_for_action.clone();
                                let focus_text_box_for_after = focus_text_box_for_action.clone();
                                let focus_event_count_for_after = focus_event_count_for_action.clone();
                                let focus_host_for_after = focus_host_for_action.clone();
                                let window_for_focus_for_after = window_for_focus_for_action.clone();
                                    enqueue_test_callback(Rc::new(move || {
                                        let mut result = result_for_pointer_callback.borrow_mut();
                                        let pointer_native = pointer_view_for_after.as_element();
                                        result.pointer_native_loaded = pointer_native.IsLoaded().unwrap_or(false);
                                    result.pointer_native_focus_returned = pointer_native
                                        .Focus(
                                            crate::bindings::Microsoft::UI::Xaml::FocusState::Pointer,
                                        )
                                        .unwrap_or(false);
                                        let pointer_target: Rc<dyn UIElementExt> =
                                            pointer_text_box_for_after.clone();
                                        focus_host_for_after
                                            .focus_tracker_for_test()
                                            .set_focus(
                                                &pointer_target,
                                                elwindui_core::input::FocusState::Pointer,
                                            );
                                    result.pointer_focus_native_focused = pointer_native
                                        .FocusState()
                                        .map(|state| {
                                            state
                                                != crate::bindings::Microsoft::UI::Xaml::FocusState::Unfocused
                                        })
                                        .unwrap_or(false);
                                    let result_for_pointer_settle = result_for_pointer.clone();
                                    let pointer_text_box_for_settle = pointer_text_box_for_after.clone();
                                    let pointer_focus_got_count_for_settle =
                                        pointer_focus_got_count_for_after.clone();
                                    let pointer_focus_lost_count_for_settle =
                                        pointer_focus_lost_count_for_after.clone();
                                    let focus_text_box_for_settle = focus_text_box_for_after.clone();
                                    let focus_event_count_for_settle = focus_event_count_for_after.clone();
                                    let focus_host_for_settle = focus_host_for_after.clone();
                                    let focus_window_for_settle = window_for_focus_for_after.clone();
                                    enqueue_test_callback(Rc::new(move || {
                                        let mut result = result_for_pointer_settle.borrow_mut();
                                        result.pointer_focus_core_pointer = pointer_text_box_for_settle
                                            .focus_state()
                                            == elwindui_core::input::FocusState::Pointer;
                                        result.pointer_focus_got_count =
                                            pointer_focus_got_count_for_settle.get();
                                        result.pointer_focus_lost_count =
                                            pointer_focus_lost_count_for_settle.get();
                                        result.pointer_same_target_returned =
                                            pointer_text_box_for_settle.focus();
                                        result.pointer_same_target_core_pointer =
                                            pointer_text_box_for_settle.focus_state()
                                                == elwindui_core::input::FocusState::Pointer;
                                        result.pointer_same_target_got_count =
                                            pointer_focus_got_count_for_settle.get();
                                        result.pointer_same_target_lost_count =
                                            pointer_focus_lost_count_for_settle.get();

                                        GETTING_FOCUS_PROBE.with(|probe| probe.set(None));
                                        result.first_focus_returned = focus_text_box_for_settle.focus();
                                        result.first_focus_event_count =
                                            focus_event_count_for_settle.get();
                                        result.first_focus_core_programmatic = focus_text_box_for_settle
                                            .focus_state()
                                            == elwindui_core::input::FocusState::Programmatic;
                                        GETTING_FOCUS_PROBE.with(|probe| {
                                            result.getting_focus_observed = probe.get().is_some();
                                            result.getting_focus_programmatic = probe.get()
                                                == Some(
                                                    crate::bindings::Microsoft::UI::Xaml::FocusState::Programmatic,
                                                );
                                        });
                                        let result_for_finish = result_for_pointer_settle.clone();
                                        let result_for_finish_callback = result_for_finish.clone();
                                        let text_box_for_finish = focus_text_box_for_settle.clone();
                                        let event_count_for_finish = focus_event_count_for_settle.clone();
                                        let focus_host_for_finish = focus_host_for_settle.clone();
                                        let focus_window_for_finish = focus_window_for_settle.clone();
                                        enqueue_test_callback(Rc::new(move || {
                                            let mut result = result_for_finish_callback.borrow_mut();
                                            result.second_focus_returned = text_box_for_finish.focus();
                                            result.second_focus_event_count = event_count_for_finish.get();
                                            result.first_focus_core_programmatic = text_box_for_finish
                                                .focus_state()
                                                == elwindui_core::input::FocusState::Programmatic;
                                            let clip_result = run_live_clip_regression(
                                                &focus_host_for_finish,
                                                &text_box_for_finish,
                                            );
                                            LIVE_CLIP_RESULT
                                                .with(|slot| *slot.borrow_mut() = Some(clip_result));
                                            // Consume any focus-host relayout queued by the native focus
                                            // notification before the later readiness-history probe resets its
                                            // global diagnostic history.
                                            text_box_for_finish.flush_interactive_relayout();
                                            PROGRAMMATIC_FOCUS_RESULT
                                                .with(|slot| *slot.borrow_mut() = Some(result.clone()));
                                            let _ = &focus_host_for_finish;
                                            focus_window_for_finish
                                                .Close()
                                                .expect("close focus regression Window");
                                        }));
                                    }));
                                }));
                            }));
                        }));
                    let focus_loaded_handler = RoutedEventHandler::new(move |_, _| {
                        invoke_ui_event_callback(loaded_callback_id);
                        Ok(())
                    });
                    focus_view
                        .as_element()
                        .Loaded(&focus_loaded_handler)
                        .expect("focus regression TextBox.Loaded");
                    TEST_CALLBACK_OWNERS.with(|owners| owners.borrow_mut().push(loaded_owner));
                    focus_host.set_tree(focus_root);
                    focus_window
                        .Activate()
                        .expect("activate focus regression Window");

                    let getting_focus_probe = TypedEventHandler::<
                        crate::bindings::Microsoft::UI::Xaml::UIElement,
                        crate::bindings::Microsoft::UI::Xaml::Input::GettingFocusEventArgs,
                    >::new(move |_, args| {
                        if let Some(args) = args.as_ref() {
                            if let Ok(state) = args.FocusState() {
                                GETTING_FOCUS_PROBE.with(|probe| probe.set(Some(state)));
                            }
                        }
                        Ok(())
                    });
                    let _getting_focus_probe_token = focus_view
                        .as_element()
                        .GettingFocus(&getting_focus_probe)
                        .expect("focus regression GettingFocus registration");
                }));

                VIEW.with(|slot| {
                    if let Some(mut view) = slot.borrow_mut().take() {
                        // Reproduces the exact poisoning condition this regression guards
                        // against: the very first relayout pass runs before the window has a real
                        // size, so `arrange` sets `Width`/`Height` to 0 — and, without the fix,
                        // every subsequent `measure()` would report 0 forever after regardless of
                        // how much `available` space or content follows.
                        view.arrange(Rect {
                            x: 0.0,
                            y: 0.0,
                            width: 0.0,
                            height: 0.0,
                        });
                        let desired = view.measure(CoreSize {
                            width: 500.0,
                            height: 200.0,
                        });
                        WIDTH.with(|slot| *slot.borrow_mut() = Some(desired.width));
                        NATIVE_MEASURE_COUNT_AFTER_LOADED.with(|slot| {
                            *slot.borrow_mut() =
                                Some(crate::ffi::native_measure_call_count_for_test())
                        });
                    }
                });

                assert_text_style_round_trip(&canvas);
                crate::native_ui::input_lifecycle_tests::input_peers_release_every_registration();
                crate::native_ui::input_lifecycle_tests::container_peers_release_every_registration(
                );
                crate::native_ui::input_lifecycle_tests::
                    input_peer_released_by_its_own_event_is_safe();
                crate::inner::menu::live_menu_item_icon_tests::
                    live_inner_menu_item_icon_set_replace_clear();
                crate::inner::menu::live_menu_item_icon_tests::
                    create_flyout_snapshots_icon_onto_a_distinct_realization();
                crate::inner::menu::live_menu_item_icon_tests::
                    failed_icon_conversion_does_not_remove_the_action();
                crate::native_ui::menu::hosted_ownership_tests::
                    a_menu_item_in_another_native_menu_is_rejected_before_any_xaml_change();
                crate::host::hosted_context_lifecycle_tests::
                    context_host_resolution_follows_nearest_active_host();
                crate::native_ui::tab_view::hosted_lifecycle_tests::
                    tab_removal_retires_content_popup_first_exactly_once();
                crate::native_ui::scroll_view::hosted_lifecycle_tests::
                    content_replacement_retires_previous_content();
                crate::native_ui::scroll_view::hosted_lifecycle_tests::
                    reentrant_replacement_keeps_the_latest_content();
                crate::native_ui::scroll_view::hosted_lifecycle_tests::
                    reentrant_same_content_is_not_unmounted();
                crate::native_ui::scroll_view::hosted_lifecycle_tests::
                    superseded_hooks_cannot_override_the_newest_request();
                crate::native_ui::scroll_view::hosted_lifecycle_tests::
                    owner_close_never_reattaches_reentrant_requests();
                crate::native_ui::scroll_view::hosted_lifecycle_tests::
                    retired_content_is_never_republished();
                crate::native_ui::scroll_view::hosted_lifecycle_tests::
                    queued_superseded_content_becoming_newest_is_kept();
                crate::native_ui::scroll_view::hosted_lifecycle_tests::
                    content_adopted_by_another_owner_is_not_taken_over();
                crate::native_ui::tab_view::hosted_lifecycle_tests::
                    shared_content_is_published_by_one_tab_host_only();
                crate::host::hosted_context_lifecycle_tests::
                    hosted_content_transition_invariants_hold_exhaustively();
                crate::native_ui::tab_view::hosted_lifecycle_tests::
                    tab_removal_never_reattaches_reentrant_requests();
                crate::native_ui::tab_view::hosted_lifecycle_tests::
                    removing_the_selected_tab_selects_a_consistent_replacement();
                crate::native_ui::tab_view::hosted_lifecycle_tests::
                    reordering_tabs_keeps_hosts_and_follows_core_order();
                crate::native_ui::tab_view::hosted_lifecycle_tests::
                    native_tab_view_hides_its_accelerator_tooltip();
                crate::native_ui::tab_view::hosted_lifecycle_tests::
                    native_tab_view_has_no_add_close_or_drag_affordance();
                crate::native_ui::tab_view::hosted_lifecycle_tests::
                    outer_accessibility_splices_only_the_selected_tab_host();
                crate::app::reset_window_lifecycle_test_state();
                // Issue #254: `InnerWindow` stores only the final owner's `Weak<dyn WindowExt>`;
                // the application registry becomes the strong lifetime authority after show().
                let lifecycle_owner: Rc<dyn elwindui_core::ui::WindowExt> =
                    elwindui_core::ui::Window::new();
                let weak_owner_a = Rc::downgrade(&lifecycle_owner);
                let lifecycle_window = Rc::new(InnerWindow::new(weak_owner_a.clone()));

                lifecycle_window.show();
                drop(lifecycle_owner);
                assert!(
                    lifecycle_window.is_visible_for_test(),
                    "show() must make the AppWindow visible"
                );
                assert_eq!(crate::app::retained_window_count_for_test(), 1);
                assert!(
                    weak_owner_a.upgrade().is_some(),
                    "the application registry must keep A alive after the caller drops its Rc"
                );

                lifecycle_window.hide();
                assert!(
                    !lifecycle_window.is_visible_for_test(),
                    "hide() must make the AppWindow invisible"
                );
                assert_eq!(
                    crate::app::retained_window_count_for_test(),
                    1,
                    "hide() must retain the existing native window"
                );

                lifecycle_window.show();
                assert!(
                    lifecycle_window.is_visible_for_test(),
                    "show() after hide() must make the same AppWindow visible again"
                );
                assert_eq!(
                    crate::app::retained_window_count_for_test(),
                    1,
                    "re-showing must not retain the same native window twice"
                );

                // Exercise the actual bare backend Window path: its own InnerWindow receives the
                // final self weak reference from the generated class constructor, so this caller
                // drop must be survived by the application registry rather than by a separate
                // test-created InnerWindow.
                let bare_window = elwindui_core::ui::Window::new();
                let bare_weak = Rc::downgrade(&bare_window);
                bare_window.show();
                drop(bare_window);
                assert!(
                    bare_weak.upgrade().is_some(),
                    "bare backend Window must survive its caller Rc drop after show()"
                );
                assert_eq!(crate::app::retained_window_count_for_test(), 2);
                {
                    let retained = bare_weak
                        .upgrade()
                        .expect("bare backend Window retained after caller Rc drop");
                    retained.hide();
                    retained.show();
                }
                assert_eq!(
                    crate::app::retained_window_count_for_test(),
                    2,
                    "bare backend Window hide/show must keep one registry entry"
                );

                // A never-shown backend Window must not create or release a registry entry or
                // affect the unrelated shown windows.
                let never_shown = elwindui_core::ui::Window::new();
                let never_shown_weak = Rc::downgrade(&never_shown);
                let releases_before_never_shown = crate::app::release_window_call_count_for_test();
                never_shown.close();
                assert_eq!(
                    crate::app::release_window_call_count_for_test(),
                    releases_before_never_shown,
                    "closing a never-shown Window must not release another Window"
                );
                drop(never_shown);
                assert!(never_shown_weak.upgrade().is_none());

                {
                    let retained = bare_weak
                        .upgrade()
                        .expect("bare backend Window must remain isolated from never-shown close");
                    retained.close();
                }
                assert!(bare_weak.upgrade().is_none());
                assert_eq!(crate::app::retained_window_count_for_test(), 1);

                // PR #318 review: a Core Window realized by show() keeps the platform's default
                // title when none was set, applies an explicit empty title, and applies bounds
                // requested before realization (kept pending until an AppWindow can take them).
                {
                    use crate::native_ui::window::WinUi3WindowPeer;
                    use elwindui_core::ui::WindowExt as _;
                    let native_default_title =
                        InnerWindow::new(std::rc::Weak::<elwindui_core::ui::Window>::new())
                            .title_for_test();
                    let releases_before = crate::app::release_window_call_count_for_test();
                    let untitled = elwindui_core::ui::Window::new();
                    untitled.show();
                    let untitled_peer = WinUi3WindowPeer::last_created_for_test()
                        .expect("untitled Window realized a WinUI3 peer");
                    assert_eq!(
                        untitled_peer.inner_for_test().title_for_test(),
                        native_default_title,
                        "an unset title must keep the native default title"
                    );
                    untitled.close();

                    let titled = elwindui_core::ui::Window::new();
                    titled.set_title("");
                    titled.set_left(150.0);
                    titled.set_top(160.0);
                    titled.set_width(420.0);
                    titled.set_height(310.0);
                    titled.show();
                    let titled_peer = WinUi3WindowPeer::last_created_for_test()
                        .expect("titled Window realized a WinUI3 peer");
                    let inner = titled_peer.inner_for_test();
                    assert_eq!(
                        inner.title_for_test(),
                        "",
                        "an explicit empty title is applied"
                    );
                    assert_eq!(
                        (inner.left(), inner.top(), inner.width(), inner.height()),
                        (150.0, 160.0, 420.0, 310.0),
                        "bounds requested before realization reach the AppWindow"
                    );
                    titled.close();
                    assert_eq!(crate::app::retained_window_count_for_test(), 1);
                    assert_eq!(
                        crate::app::release_window_call_count_for_test(),
                        releases_before + 2,
                        "each shown title/bounds probe Window is released exactly once"
                    );
                }

                crate::native_ui::menu::hosted_ownership_tests::
                    a_menu_and_a_menu_bar_have_one_native_parent();
                assert_eq!(crate::app::retained_window_count_for_test(), 1);

                // Direct real-TreeHost proof for Issue #265: a one-control and a multi-control
                // replacement each have one SetTree/bootstrap realization followed by exactly
                // one InteractiveFlush/Measure realization from their Loaded readiness batch.
                // This deliberately counts host realizations, not leaf XAML Measure calls. The
                // actual assertions run after the dispatcher callbacks have allowed Loaded to
                // settle, and are checked outside the native callback below.
                // Use a dedicated real XAML Window/TreeHost pair for the pass-count probe. The
                // lifecycle window above is intentionally also exercised by the existing Window
                // tests, while this host keeps the readiness probe's native Loaded lifetime
                // independent from those unrelated window replacements.
                let readiness_window = XamlWindow::new().expect("readiness Window::new");
                let readiness_host = Rc::new(crate::host::TreeHost::new());
                let readiness_element = readiness_host.as_element();
                readiness_window
                    .SetContent(&readiness_element)
                    .expect("readiness Window.SetContent");
                readiness_host
                    .set_viewport(crate::host::TreeHostViewport {
                        width: Some(620.0),
                        height: Some(560.0),
                    })
                    .expect("readiness TreeHost.set_viewport");
                let readiness_host_for_one = readiness_host.clone();
                let readiness_window_for_one = readiness_window.clone();
                let lifecycle_window_for_scheduler = lifecycle_window.clone();
                let weak_owner_a_for_scheduler = weak_owner_a.clone();
                let (readiness_root, readiness_first_views) = native_batch_root(1);
                let readiness_first_view = readiness_first_views
                    .into_iter()
                    .next()
                    .expect("one-control readiness view");
                crate::host::reset_relayout_realization_history_for_test();
                crate::ffi::reset_native_measure_call_count_for_test();
                let first_readiness_callback: Rc<dyn Fn()> = Rc::new(move || {
                    let readiness_host_for_one = readiness_host_for_one.clone();
                    let readiness_window_for_one = readiness_window_for_one.clone();
                    let lifecycle_window_for_scheduler = lifecycle_window_for_scheduler.clone();
                    let weak_owner_a_for_scheduler = weak_owner_a_for_scheduler.clone();
                    let lifecycle_window_for_many = lifecycle_window_for_scheduler.clone();
                    let weak_owner_a_for_many = weak_owner_a_for_scheduler.clone();
                    enqueue_test_callback(Rc::new(move || {
                        let _readiness_host = readiness_host_for_one.clone();
                        let lifecycle_window_for_many = lifecycle_window_for_many.clone();
                        let weak_owner_a_for_many = weak_owner_a_for_many.clone();
                        let _readiness_window = readiness_window_for_one.clone();
                        READINESS_ONE_HISTORY.with(|slot| {
                            *slot.borrow_mut() =
                                Some(crate::host::relayout_realization_history_for_test())
                        });
                        READINESS_ONE_NATIVE_MEASURE_COUNT.with(|slot| {
                            *slot.borrow_mut() =
                                Some(crate::ffi::native_measure_call_count_for_test())
                        });

                        crate::host::reset_relayout_realization_history_for_test();
                        crate::ffi::reset_native_measure_call_count_for_test();
                        let readiness_many_window =
                            XamlWindow::new().expect("multi-readiness Window::new");
                        let readiness_many_host = Rc::new(crate::host::TreeHost::new());
                        let readiness_many_element = readiness_many_host.as_element();
                        readiness_many_window
                            .SetContent(&readiness_many_element)
                            .expect("multi-readiness Window.SetContent");
                        readiness_many_host
                            .set_viewport(crate::host::TreeHostViewport {
                                width: Some(620.0),
                                height: Some(560.0),
                            })
                            .expect("multi-readiness TreeHost.set_viewport");
                        readiness_many_window
                            .Activate()
                            .expect("multi-readiness Window.Activate");
                        let (readiness_many_root, readiness_many_views) = native_batch_root(4);
                        let readiness_window_for_many = readiness_many_window.clone();
                        let readiness_host_for_many = readiness_many_host.clone();
                        let readiness_host_for_callback = readiness_many_host.clone();
                        let many_ready_callback: Rc<dyn Fn()> = Rc::new(move || {
                            let _readiness_host = readiness_host_for_callback.clone();
                            let _readiness_window = readiness_window_for_many.clone();
                            READINESS_MANY_HISTORY.with(|slot| {
                                *slot.borrow_mut() =
                                    Some(crate::host::relayout_realization_history_for_test())
                            });
                            READINESS_MANY_NATIVE_MEASURE_COUNT.with(|slot| {
                                *slot.borrow_mut() =
                                    Some(crate::ffi::native_measure_call_count_for_test())
                            });

                            let lifecycle_window = lifecycle_window_for_many.clone();
                            let weak_owner_a = weak_owner_a_for_many.clone();

                            // Scheduler-level Issue #261 regressions. The probe's first measure raises one
                            // same-host invalidation while the host is already in progress; the host must own
                            // that rerun through `run_coalesced`, without contaminating the next queued batch.
                            // Scheduler assertions remain outside native callbacks below.
                            let scheduler_probe = ReentrantMeasureProbe::new();
                            crate::host::reset_relayout_realization_history_for_test();
                            lifecycle_window.set_content(scheduler_probe.clone());
                            SCHEDULER_INITIAL_HISTORY.with(|slot| {
                                *slot.borrow_mut() =
                                    Some(crate::host::relayout_realization_history_for_test())
                            });

                            let callback_baseline = crate::ffi::ui_event_callback_count();
                            SCHEDULER_CALLBACK_BASELINE
                                .with(|slot| *slot.borrow_mut() = Some(callback_baseline));
                            scheduler_probe.invalidate_render();
                            scheduler_probe.invalidate_arrange();
                            scheduler_probe.invalidate_render();
                            scheduler_probe.invalidate_measure();
                            scheduler_probe.invalidate_arrange();
                            SCHEDULER_CALLBACK_COUNT_AFTER_QUEUE.with(|slot| {
                                *slot.borrow_mut() = Some(crate::ffi::ui_event_callback_count())
                            });

                            let scheduler_probe_for_render = scheduler_probe.clone();
                            let lifecycle_window_for_scheduler = lifecycle_window.clone();
                            let weak_owner_a_for_scheduler = weak_owner_a.clone();
                            enqueue_test_callback(Rc::new(move || {
                                SCHEDULER_STRONGEST_HISTORY.with(|slot| {
                                    *slot.borrow_mut() =
                                        Some(crate::host::relayout_realization_history_for_test())
                                });

                                // The previous batch has been consumed/reset. A new Render-only request must
                                // not inherit the reentrant/strongest Measure claim from that earlier batch.
                                scheduler_probe_for_render.invalidate_render();
                                let scheduler_probe_for_flush = scheduler_probe_for_render.clone();
                                let lifecycle_window_for_flush =
                                    lifecycle_window_for_scheduler.clone();
                                let weak_owner_a_for_render = weak_owner_a_for_scheduler.clone();
                                enqueue_test_callback(Rc::new(move || {
                                    SCHEDULER_RENDER_HISTORY.with(|slot| {
                                        *slot.borrow_mut() = Some(
                                            crate::host::relayout_realization_history_for_test(),
                                        )
                                    });

                                    // Queue one ordinary batch, consume it synchronously, and then enqueue a
                                    // follow-up callback after the stale dispatcher ticket. That callback can
                                    // assert both one realization and one-shot callback cleanup.
                                    let flush_baseline = crate::ffi::ui_event_callback_count();
                                    SCHEDULER_CALLBACK_BASELINE
                                        .with(|slot| *slot.borrow_mut() = Some(flush_baseline));
                                    scheduler_probe_for_flush.invalidate_measure();
                                    SCHEDULER_CALLBACK_COUNT_AFTER_QUEUE.with(|slot| {
                                        *slot.borrow_mut() =
                                            Some(crate::ffi::ui_event_callback_count())
                                    });
                                    scheduler_probe_for_flush.flush_interactive_relayout();
                                    SCHEDULER_FLUSH_HISTORY.with(|slot| {
                                        *slot.borrow_mut() = Some(
                                            crate::host::relayout_realization_history_for_test(),
                                        )
                                    });
                                    SCHEDULER_CALLBACK_COUNT_AFTER_FLUSH.with(|slot| {
                                        *slot.borrow_mut() =
                                            Some(crate::ffi::ui_event_callback_count())
                                    });

                                    let lifecycle_window_for_burst =
                                        lifecycle_window_for_flush.clone();
                                    let weak_owner_a_for_stale = weak_owner_a_for_render.clone();
                                    enqueue_test_callback(Rc::new(move || {
                                        SCHEDULER_CALLBACK_COUNT_AFTER_STALE.with(|slot| {
                                            *slot.borrow_mut() =
                                                Some(crate::ffi::ui_event_callback_count())
                                        });

                                        // Existing hosted burst/sibling coverage is deliberately kept in the
                                        // same real Application test. Run it once with 20 writes and again
                                        // with 500 writes; each host must still realize exactly one pass.
                                        use elwindui_core::ui::TextBlockExt;
                                        let probe = elwindui_core::ui::TextBlock::new();
                                        lifecycle_window_for_burst.set_content(probe.clone());
                                        let sibling_owner: Rc<dyn elwindui_core::ui::WindowExt> =
                                            elwindui_core::ui::Window::new();
                                        let weak_owner_b = Rc::downgrade(&sibling_owner);
                                        let sibling_window =
                                            Rc::new(InnerWindow::new(weak_owner_b.clone()));
                                        sibling_window.show();
                                        drop(sibling_owner);
                                        assert_eq!(
                                            crate::app::retained_window_count_for_test(),
                                            2,
                                            "a second shown window must be retained independently"
                                        );
                                        let sibling_probe = elwindui_core::ui::TextBlock::new();
                                        sibling_window.set_content(sibling_probe.clone());

                                        crate::host::reset_relayout_static_pass_count_for_test();
                                        for i in 0..20 {
                                            probe.set_text(&format!("probe {i}"));
                                        }
                                        sibling_probe.set_text("sibling probe");
                                        let pass_count_before_drain =
                                            crate::host::relayout_static_pass_count_for_test();
                                        RELAYOUT_PASS_COUNT_BEFORE_DRAIN.with(|slot| {
                                            *slot.borrow_mut() = Some(pass_count_before_drain)
                                        });

                                        let lifecycle_window_for_500 =
                                            lifecycle_window_for_burst.clone();
                                        let weak_owner_a_for_burst = weak_owner_a_for_stale.clone();
                                        enqueue_test_callback(Rc::new(move || {
                                            RELAYOUT_PASS_COUNT_AFTER_DRAIN.with(|slot| {
                                                *slot.borrow_mut() = Some(
                                                crate::host::relayout_static_pass_count_for_test(),
                                            )
                                            });

                                            crate::host::reset_relayout_static_pass_count_for_test(
                                            );
                                            for i in 0..500 {
                                                probe.set_text(&format!("probe-500 {i}"));
                                            }
                                            sibling_probe.set_text("sibling probe 500");

                                            let sibling_window_for_close =
                                                Rc::new(RefCell::new(Some(sibling_window.clone())));
                                            let weak_owner_a_for_close =
                                                weak_owner_a_for_burst.clone();
                                            let weak_owner_b_for_close = weak_owner_b.clone();
                                            let lifecycle_window_for_close =
                                                lifecycle_window_for_500.clone();
                                            enqueue_test_callback(Rc::new(move || {
                                                RELAYOUT_PASS_COUNT_AFTER_500.with(|slot| {
                                                    *slot.borrow_mut() =
                                            Some(crate::host::relayout_static_pass_count_for_test())
                                                });
                                                if let Some(sibling_window_for_close) =
                                                    sibling_window_for_close.borrow_mut().take()
                                                {
                                                    sibling_window_for_close.close();
                                                    drop(sibling_window_for_close);
                                                }
                                                SIBLING_RETAINED_COUNT_AFTER_CLOSE.with(|slot| {
                                                    *slot.borrow_mut() = Some(
                                                        crate::app::retained_window_count_for_test(
                                                        ),
                                                    )
                                                });
                                                SIBLING_B_ALIVE_AFTER_CLOSE.with(|slot| {
                                                    *slot.borrow_mut() = Some(
                                                        weak_owner_b_for_close.upgrade().is_some(),
                                                    )
                                                });
                                                SIBLING_A_ALIVE_AFTER_CLOSE.with(|slot| {
                                                    *slot.borrow_mut() = Some(
                                                        weak_owner_a_for_close.upgrade().is_some(),
                                                    )
                                                });
                                                lifecycle_window_for_close.close();
                                                LIFECYCLE_VISIBLE_AFTER_CLOSE.with(|slot| {
                                                    *slot.borrow_mut() = Some(
                                                        lifecycle_window_for_close
                                                            .is_visible_for_test(),
                                                    )
                                                });
                                                RETAINED_COUNT_AFTER_CLOSE.with(|slot| {
                                                    *slot.borrow_mut() = Some(
                                                        crate::app::retained_window_count_for_test(
                                                        ),
                                                    )
                                                });
                                                RELEASE_CALL_COUNT_AFTER_CLOSE.with(|slot| {
                                                    *slot.borrow_mut() = Some(
                                                    crate::app::release_window_call_count_for_test(
                                                    ),
                                                )
                                                });
                                                // `release_window` also requests application exit when the
                                                // registry becomes empty. Repeat that idempotent request after
                                                // the final close so this one-Application regression test does
                                                // not depend on whether WinUI delivers the Closed callback's
                                                // exit request before or after the enclosing dispatcher turn.
                                                crate::bindings::Microsoft::UI::Xaml::Application::Current()
                                        .expect("Application::Current")
                                        .Exit()
                                        .expect("Application::Exit");
                                            }));
                                        }));
                                    }));
                                }));
                            }));
                        });
                        let many_remaining = Rc::new(Cell::new(readiness_many_views.len()));
                        let many_owner = crate::ffi::UiCallbackRegistryOwner::default();
                        for view in readiness_many_views {
                            let remaining = many_remaining.clone();
                            let callback = many_ready_callback.clone();
                            let callback_id =
                                many_owner.register_one_shot_event(Rc::new(move || {
                                    let remaining_count = remaining.get().saturating_sub(1);
                                    remaining.set(remaining_count);
                                    if remaining_count == 0 {
                                        enqueue_test_callback(callback.clone());
                                    }
                                }));
                            let loaded_handler = RoutedEventHandler::new(move |_, _| {
                                invoke_ui_event_callback(callback_id);
                                Ok(())
                            });
                            let _ = view.as_element().Loaded(&loaded_handler);
                        }
                        TEST_CALLBACK_OWNERS.with(|owners| owners.borrow_mut().push(many_owner));
                        readiness_host_for_many.set_tree(readiness_many_root);
                    }));
                });
                let loaded_owner = crate::ffi::UiCallbackRegistryOwner::default();
                let loaded_callback_id = loaded_owner.register_one_shot_event(Rc::new(move || {
                    enqueue_test_callback(first_readiness_callback.clone());
                }));
                let loaded_handler = RoutedEventHandler::new(move |_, _| {
                    invoke_ui_event_callback(loaded_callback_id);
                    Ok(())
                });
                readiness_first_view
                    .as_element()
                    .Loaded(&loaded_handler)
                    .expect("one-control test Loaded registration");
                TEST_CALLBACK_OWNERS.with(|owners| owners.borrow_mut().push(loaded_owner));
                readiness_host.set_tree(readiness_root);
                readiness_window
                    .Activate()
                    .expect("readiness Window.Activate");

                Ok(())
            });
            let _ = element.Loaded(&loaded);
            let _ = window.Activate();
        });
        TEST_CALLBACK_OWNERS.with(|owners| owners.borrow_mut().clear());

        let clip = LIVE_CLIP_RESULT
            .with(|slot| slot.borrow().clone())
            .expect("the live clip regression should have completed");
        assert!(
            clip.focused_before,
            "the TextBox starts XAML- and Core-focused: {clip:?}"
        );
        assert!(
            clip.partial_clip
                .is_some_and(|(x, y, width, height)| x == 0.0
                    && y == 0.0
                    && width > 0.0
                    && height == 12.0),
            "a partly clipped control carries its visible local rect: {clip:?}"
        );
        assert!(
            clip.partial_tab_stop,
            "a partly visible control stays a tab stop"
        );
        assert!(clip.partial_same_element);
        assert_eq!(clip.hidden_clip, Some((0.0, 0.0, 0.0, 0.0)));
        assert!(!clip.hidden_hit_test_visible);
        assert!(!clip.hidden_tab_stop);
        assert!(
            !clip.hidden_xaml_focused && !clip.hidden_core_focused,
            "a fully clipped control releases XAML and Core focus: {clip:?}"
        );
        assert!(
            clip.hidden_same_element,
            "hiding never replaces the native element"
        );
        assert_eq!(clip.restored_clip, None);
        assert!(clip.restored_hit_test_visible && clip.restored_tab_stop);
        assert!(clip.restored_same_element);

        let focus_result = PROGRAMMATIC_FOCUS_RESULT
            .with(|slot| slot.borrow().clone())
            .expect("programmatic focus regression should have completed");
        assert!(
            !focus_result.non_tab_stop_returned,
            "a non-tab-stop target must reject focus before native XAML Focus"
        );
        assert!(
            focus_result.non_tab_stop_core_unfocused,
            "a rejected non-tab-stop target must not become Core-focused"
        );
        assert!(
            focus_result.non_tab_stop_native_unfocused,
            "a rejected non-tab-stop target must not become natively focused"
        );
        assert!(focus_result.pointer_native_loaded);
        assert!(focus_result.pointer_native_focus_returned);
        assert!(focus_result.pointer_focus_core_pointer);
        assert!(
            focus_result.pointer_focus_native_focused,
            "the pointer-acquired native target must remain focused"
        );
        assert_eq!(focus_result.pointer_focus_got_count, 1);
        assert_eq!(focus_result.pointer_focus_lost_count, 0);
        assert!(
            focus_result.pointer_same_target_returned,
            "same-target programmatic focus must succeed after Pointer focus"
        );
        assert!(focus_result.pointer_same_target_core_pointer);
        assert_eq!(focus_result.pointer_same_target_got_count, 1);
        assert_eq!(focus_result.pointer_same_target_lost_count, 0);
        assert!(focus_result.first_focus_returned);
        assert!(focus_result.first_focus_core_programmatic);
        assert!(
            focus_result.getting_focus_observed,
            "programmatic native focus must raise GettingFocus: {focus_result:?}"
        );
        assert!(
            focus_result.getting_focus_programmatic,
            "GettingFocus must report Programmatic acquisition: {focus_result:?}"
        );
        assert_eq!(focus_result.first_focus_event_count, 1);
        assert!(focus_result.second_focus_returned);
        assert_eq!(focus_result.second_focus_event_count, 1);

        let width = WIDTH
            .with(|slot| *slot.borrow())
            .expect("the Loaded handler should have run and recorded a width");
        assert!(
            width > 10.0,
            "Button must recover a nonzero natural width after a zero-size arrange, got {width}"
        );
        let native_measure_count_after_loaded = NATIVE_MEASURE_COUNT_AFTER_LOADED
            .with(|slot| *slot.borrow())
            .expect("the Loaded handler should have recorded native measure count");
        assert!(
            native_measure_count_after_loaded > 0,
            "post-Loaded natural measurement must call native XAML Measure"
        );

        let readiness_one_history = READINESS_ONE_HISTORY
            .with(|slot| slot.borrow().clone())
            .expect("one-control readiness history should have been recorded");
        let readiness_many_history = READINESS_MANY_HISTORY
            .with(|slot| slot.borrow().clone())
            .expect("multi-control readiness history should have been recorded");
        let readiness_one_passes = readiness_measure_pass_count(&readiness_one_history);
        let readiness_many_passes = readiness_measure_pass_count(&readiness_many_history);
        assert_eq!(
            readiness_one_passes, 1,
            "one new NativeControl must have one readiness-driven full host Measure realization: \
             {readiness_one_history:?}"
        );
        assert_eq!(
            readiness_many_passes, 1,
            "multiple new NativeControls must share one readiness-driven full host Measure \
             realization: {readiness_many_history:?}"
        );
        assert_eq!(
            readiness_many_passes, readiness_one_passes,
            "readiness-driven full host realization count must remain constant as the batch grows"
        );
        assert!(
            readiness_one_history.iter().any(|record| {
                record.source == crate::host::RelayoutSource::SetTreeInitial
                    && record.kind == elwindui_core::ui::InvalidationKind::Measure
            }),
            "one-control startup must include its bootstrap SetTreeInitial/Measure realization: \
             {readiness_one_history:?}"
        );
        let readiness_one_native_measure_count = READINESS_ONE_NATIVE_MEASURE_COUNT
            .with(|slot| *slot.borrow())
            .expect("one-control native measure count should have been recorded");
        let readiness_many_native_measure_count = READINESS_MANY_NATIVE_MEASURE_COUNT
            .with(|slot| *slot.borrow())
            .expect("multi-control native measure count should have been recorded");
        assert!(
            readiness_one_native_measure_count > 0,
            "one loaded native leaf must be naturally measured during the authoritative pass"
        );
        assert!(
            readiness_many_native_measure_count >= 4,
            "each loaded native leaf may measure during the one authoritative pass; got \
             {readiness_many_native_measure_count}"
        );

        // Issue #261 regression assertions (deferred from inside native callbacks — see that
        // code's own comment on why panicking there is unsafe).
        let pass_count_before_drain = RELAYOUT_PASS_COUNT_BEFORE_DRAIN
            .with(|slot| *slot.borrow())
            .expect("pass count before drain should have been recorded");
        assert_eq!(
            pass_count_before_drain, 0,
            "many consecutive invalidations against one host, plus an independent invalidation \
             against a sibling host, must not run any real relayout pass before this UI-turn drains"
        );
        let pass_count_after_drain = RELAYOUT_PASS_COUNT_AFTER_DRAIN
            .with(|slot| *slot.borrow())
            .expect("pass count after drain should have been recorded");
        // Each host settles in exactly 1 real pass here (confirmed independent of burst size --
        // 20 vs. 500 `set_text` calls against `probe` both produce the same total: 2). The host
        // does not observe its own native Canvas size output at all: viewport changes enter only
        // through the owner-supplied `TreeHostViewport` API. Consequently this assertion covers
        // only the per-host queued-batch and same-host reentrancy invariants; it does not rely on a
        // Canvas `SizeChanged` event being routed through the scheduler.
        assert_eq!(
            pass_count_after_drain, 2,
            "the coalesced burst against the first host and the independent invalidation against \
             the sibling host must each settle in the same small, bounded number of real passes \
             once this UI-turn drains, regardless of how many invalidations were coalesced into \
             it -- neither host suppresses the other's own pass"
        );
        let pass_count_after_500 = RELAYOUT_PASS_COUNT_AFTER_500
            .with(|slot| *slot.borrow())
            .expect("500-write pass count should have been recorded");
        assert_eq!(
            pass_count_after_500, 2,
            "a 500-write burst must have the same one-pass-per-host result as the 20-write burst"
        );

        let initial_history = SCHEDULER_INITIAL_HISTORY
            .with(|slot| slot.borrow().clone())
            .expect("initial scheduler realization history should have been recorded");
        assert!(
            initial_history.iter().any(|record| {
                record.source == crate::host::RelayoutSource::SetTreeInitial
                    && record.kind == elwindui_core::ui::InvalidationKind::Measure
            }),
            "initial probe content must realize as SetTreeInitial/Measure: {initial_history:?}"
        );
        let strongest_history = SCHEDULER_STRONGEST_HISTORY
            .with(|slot| slot.borrow().clone())
            .expect("strongest-kind scheduler history should have been recorded");
        assert_eq!(
            strongest_history.len(),
            initial_history.len() + 1,
            "Render/Arrange/Render/Measure/Arrange must realize one queued batch"
        );
        assert_eq!(
            strongest_history
                .last()
                .map(|record| (record.source, record.kind)),
            Some((
                crate::host::RelayoutSource::QueuedRequest,
                elwindui_core::ui::InvalidationKind::Measure
            ))
        );
        let render_history = SCHEDULER_RENDER_HISTORY
            .with(|slot| slot.borrow().clone())
            .expect("render scheduler history should have been recorded");
        assert_eq!(
            render_history.len(),
            strongest_history.len() + 1,
            "the subsequent Render-only batch must realize exactly once"
        );
        assert_eq!(
            render_history
                .last()
                .map(|record| (record.source, record.kind)),
            Some((
                crate::host::RelayoutSource::QueuedRequest,
                elwindui_core::ui::InvalidationKind::Render
            )),
            "a reentrant Measure must not contaminate the later Render batch"
        );
        let flush_history = SCHEDULER_FLUSH_HISTORY
            .with(|slot| slot.borrow().clone())
            .expect("flush scheduler history should have been recorded");
        assert_eq!(
            flush_history.len(),
            render_history.len() + 1,
            "interactive flush must realize its pending batch exactly once"
        );
        assert_eq!(
            flush_history
                .last()
                .map(|record| (record.source, record.kind)),
            Some((
                crate::host::RelayoutSource::InteractiveFlush,
                elwindui_core::ui::InvalidationKind::Measure
            ))
        );
        let callback_baseline = SCHEDULER_CALLBACK_BASELINE
            .with(|slot| *slot.borrow())
            .expect("callback baseline should have been recorded");
        let callback_count_after_queue = SCHEDULER_CALLBACK_COUNT_AFTER_QUEUE
            .with(|slot| *slot.borrow())
            .expect("callback count after queue should have been recorded");
        let callback_count_after_flush = SCHEDULER_CALLBACK_COUNT_AFTER_FLUSH
            .with(|slot| *slot.borrow())
            .expect("callback count after flush should have been recorded");
        let callback_count_after_stale = SCHEDULER_CALLBACK_COUNT_AFTER_STALE
            .with(|slot| *slot.borrow())
            .expect("callback count after stale ticket should have been recorded");
        assert_eq!(callback_count_after_queue, callback_baseline + 1);
        assert_eq!(
            callback_count_after_flush, callback_count_after_queue,
            "interactive flush leaves the stale one-shot ticket for later consumption"
        );
        assert_eq!(
            callback_count_after_stale, callback_baseline,
            "the stale callback must be removed without a duplicate realization"
        );
        let sibling_retained_count_after_close = SIBLING_RETAINED_COUNT_AFTER_CLOSE
            .with(|slot| *slot.borrow())
            .expect("sibling retention count after close should have been recorded");
        assert_eq!(
            sibling_retained_count_after_close, 1,
            "closing B must release only B while A remains retained"
        );
        let sibling_b_alive_after_close = SIBLING_B_ALIVE_AFTER_CLOSE
            .with(|slot| *slot.borrow())
            .expect("sibling B lifetime after close should have been recorded");
        assert!(
            !sibling_b_alive_after_close,
            "B's owner must drop after its registry entry is released"
        );
        let sibling_a_alive_after_close = SIBLING_A_ALIVE_AFTER_CLOSE
            .with(|slot| *slot.borrow())
            .expect("sibling A lifetime after B close should have been recorded");
        assert!(
            sibling_a_alive_after_close,
            "A must remain alive while B is closed"
        );
        let lifecycle_visible_after_close = LIFECYCLE_VISIBLE_AFTER_CLOSE
            .with(|slot| *slot.borrow())
            .expect("lifecycle window visibility after close should have been recorded");
        assert!(
            !lifecycle_visible_after_close,
            "close() must leave no visible native window"
        );
        let retained_count_after_close = RETAINED_COUNT_AFTER_CLOSE
            .with(|slot| *slot.borrow())
            .expect("retained window count after close should have been recorded");
        assert_eq!(
            retained_count_after_close, 0,
            "the Closed handler must release every retained native window"
        );
        let release_call_count_after_close = RELEASE_CALL_COUNT_AFTER_CLOSE
            .with(|slot| *slot.borrow())
            .expect("release_window call count after close should have been recorded");
        assert_eq!(
            release_call_count_after_close, 5,
            "programmatic close() must release each retained test window exactly once (bare, two PR #318 probes, sibling, lifecycle)"
        );
    }
}
