//! Issue #362: the original AppKit scenario, host-backed. Focus starts on a native `TextBox`, then
//! moves to a self-drawn templated Control whose focus behavior is declared in its settings-only
//! `body:` (the `DrawnTabStop` shape). `focus()` through the real `TreeHost` and a real Tab key
//! delivered to the `NSWindow` both reach the same single focus target (the Control, never its
//! template root) with one lost/got pair, and a real Ctrl+D raises the `#[shortcut]` event declared
//! on the Control exactly once. The Tab starts from a self-drawn tab stop: a Tab typed into a native
//! text field is handled by AppKit's field editor (the backend focus bridge, out of #362's scope).
//!
//! AppKit requires the process main thread, so this runs as a `harness = false` executable like
//! `control_template_window_rt4.rs`. It needs a real macOS host session (see
//! docs/agents/testing.md, "Verification execution context").

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

#[cfg(all(target_os = "macos", feature = "backend-appkit"))]
use std::cell::{Cell, RefCell};

#[cfg(all(target_os = "macos", feature = "backend-appkit"))]
thread_local! {
    static LOG: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    static TOGGLES: Cell<u32> = const { Cell::new(0) };
}

#[cfg(all(target_os = "macos", feature = "backend-appkit"))]
fn log(entry: &'static str) {
    LOG.with(|log| log.borrow_mut().push(entry));
}

#[cfg(all(target_os = "macos", feature = "backend-appkit"))]
fn take_log() -> Vec<&'static str> {
    LOG.with(|log| std::mem::take(&mut *log.borrow_mut()))
}

/// The `DrawnTabStop` shape: every focus/input setting is the Control's own, plus an
/// argument-less event a keyboard shortcut can raise.
#[cfg(all(target_os = "macos", feature = "backend-appkit"))]
#[elwindui::component(inherits ContentControl)]
struct DrawnTabStop {
    #[routed]
    on_toggle: fn(),

    body: view! {
        tab_stop: true
        on_got_focus: || { log("+D") }
        on_lost_focus: || { log("-D") }
    },

    template: template_view!(|templated_parent: Self| {
        HorizontalLayout {
            TextBlock { text: "D" }
        }
    }),
}

#[cfg(all(target_os = "macos", feature = "backend-appkit"))]
#[elwindui::component]
impl DrawnTabStop {}

/// Native TextBox A, a self-drawn tab stop P, then D (with a use-site `#[shortcut]`).
#[cfg(all(target_os = "macos", feature = "backend-appkit"))]
#[elwindui::component(inherits VerticalLayout)]
struct FocusPanel {
    #[prop(default = false)]
    is_checked: bool,

    body: view! {
        let field = TextBox {
            on_got_focus: || { log("+A") }
            on_lost_focus: || { log("-A") }
        };
        let pad = VerticalLayout {
            tab_stop: true
            on_got_focus: || { log("+P") }
            on_lost_focus: || { log("-P") }
        };
        let drawn = DrawnTabStop {
            #[shortcut("Ctrl+D")]
            on_toggle: || {
                TOGGLES.with(|toggles| toggles.set(toggles.get() + 1));
                is_checked = !is_checked
            }
        };

        field
        pad
        drawn
    },
}

#[cfg(all(target_os = "macos", feature = "backend-appkit"))]
#[elwindui::component]
impl FocusPanel {}

#[cfg(all(target_os = "macos", feature = "backend-appkit"))]
mod appkit_focus {
    use elwindui::core::input::FocusState;
    use elwindui::core::ui::{UIElementExt, WindowExt as _};
    use elwindui::ui::Window;
    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType, NSWindow};
    use objc2_foundation::{NSPoint, NSString};
    use std::cell::Cell;
    use std::future::poll_fn;
    use std::rc::Rc;
    use std::task::Poll;
    use std::time::Duration;

    use super::*;

    const WINDOW_TITLE: &str = "elwindui #362 template control focus";

    fn defer_to_next_appkit_turn(callback: impl FnOnce() + 'static) {
        let started = Rc::new(Cell::new(false));
        let started_on_poll = started.clone();
        let mut callback = Some(callback);
        elwindui::core::task::spawn_local(poll_fn(move |context| {
            if !started_on_poll.replace(true) {
                let waker = context.waker().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(50));
                    waker.wake();
                });
                return Poll::Pending;
            }
            callback
                .take()
                .expect("deferred callback is polled only once after it is scheduled")(
            );
            Poll::Ready(())
        }));
    }

    fn ns_window() -> Retained<NSWindow> {
        let mtm = MainThreadMarker::new().expect("runs on the AppKit main thread");
        let title = NSString::from_str(WINDOW_TITLE);
        NSApplication::sharedApplication(mtm)
            .windows()
            .iter()
            .find(|window| window.title().isEqualToString(&title))
            .expect("the shown Window has an NSWindow")
    }

    fn send_key(
        window: &NSWindow,
        code: u16,
        chars: &str,
        ignoring_modifiers: &str,
        flags: NSEventModifierFlags,
    ) {
        let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown,
            NSPoint::new(0.0, 0.0),
            flags,
            0.0,
            window.windowNumber(),
            None,
            &NSString::from_str(chars),
            &NSString::from_str(ignoring_modifiers),
            false,
            code,
        )
        .expect("synthetic key event");
        window.sendEvent(&event);
    }

    fn assert_focus_on_the_control(
        drawn: &Rc<dyn UIElementExt>,
        template_root: &Rc<dyn UIElementExt>,
        field: &Rc<dyn UIElementExt>,
        state: FocusState,
    ) {
        assert_eq!(
            drawn.focus_state(),
            state,
            "the Control is the focus target"
        );
        assert_eq!(
            template_root.focus_state(),
            FocusState::Unfocused,
            "never its template root"
        );
        assert_eq!(field.focus_state(), FocusState::Unfocused);
    }

    pub fn run() {
        let panel = FocusPanel::new();
        // Reached through the visual tree, like `control_template_window_rt4.rs`.
        let [field, pad, drawn]: [Rc<dyn UIElementExt>; 3] = panel
            .visual_children()
            .try_into()
            .unwrap_or_else(|_| panic!("TextBox, pad and the templated Control"));
        let window = Window::new();
        window.set_title(WINDOW_TITLE);
        window.set_content(panel.clone() as Rc<dyn UIElementExt>);
        window.show();

        defer_to_next_appkit_turn(move || {
            let [template_root]: [Rc<dyn UIElementExt>; 1] = drawn
                .visual_children()
                .try_into()
                .unwrap_or_else(|_| panic!("the shown Control has applied its template"));
            assert!(
                !template_root.is_tab_stop(),
                "the template root is not a tab stop"
            );

            // FR-03: native TextBox A -> focus() on the self-drawn Control D.
            assert!(field.focus(), "focus() on the TextBox");
            assert_eq!(take_log(), ["+A"]);
            assert!(drawn.focus(), "focus() on the templated Control");
            assert_eq!(
                take_log(),
                ["-A", "+D"],
                "one lost/got pair, got-focus on D"
            );
            assert_focus_on_the_control(&drawn, &template_root, &field, FocusState::Programmatic);
            assert!(
                !template_root.focus(),
                "the template root is not a focus target of its own"
            );
            assert!(take_log().is_empty());
            println!("template_control_focus_appkit: PASS focus() native TextBox -> Control");

            // FR-02: a real Tab delivered to the window moves Core focus to the same Control.
            let ns_window = ns_window();
            ns_window.makeKeyAndOrderFront(None);
            assert!(pad.focus(), "focus() on the self-drawn tab stop before D");
            assert_eq!(take_log(), ["-D", "+P"]);
            send_key(&ns_window, 48, "\t", "\t", NSEventModifierFlags::empty());
            assert_eq!(take_log(), ["-P", "+D"], "Tab moves one lost/got pair to D");
            assert_focus_on_the_control(&drawn, &template_root, &field, FocusState::Keyboard);
            send_key(&ns_window, 48, "\t", "\t", NSEventModifierFlags::empty());
            let after_d = take_log();
            assert_eq!(after_d.first(), Some(&"-D"), "the next Tab leaves D");
            assert!(
                !after_d.contains(&"+D"),
                "no second focus target inside D (its template root): {after_d:?}"
            );
            assert!(drawn.focus(), "focus() back on D");
            let _ = take_log();
            println!("template_control_focus_appkit: PASS Tab -> Control, then past it");

            // A real Ctrl+D raises the shortcut's argument-less event on the Control once.
            assert!(!panel.is_checked());
            assert!(
                template_root.declared_shortcuts().is_empty(),
                "no shortcut is registered on the template root"
            );
            // `#[shortcut("Ctrl+D")]` is Cmd+D on macOS (codegen's platform remap of `Ctrl`).
            send_key(&ns_window, 2, "d", "d", NSEventModifierFlags::Command);
            assert_eq!(
                TOGGLES.with(Cell::get),
                1,
                "Cmd+D runs the handler exactly once"
            );
            assert!(panel.is_checked(), "and toggles once");
            println!("template_control_focus_appkit: PASS Ctrl+D (Cmd+D) shortcut toggles once");

            window.close();
        });
    }
}

#[cfg(all(target_os = "macos", feature = "backend-appkit"))]
#[elwindui::main]
fn main() {
    appkit_focus::run();
}

#[cfg(not(all(target_os = "macos", feature = "backend-appkit")))]
fn main() {}
