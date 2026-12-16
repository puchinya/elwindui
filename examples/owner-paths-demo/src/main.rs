//! Native-host fixture for Issue #358 (verification of #316 F-3 and G-4).
//!
//! The upper half routes Observable owner paths (`docs/specs/dsl_spec.md`) — a store singleton,
//! an `#[environment]`-injected Observable, a nested owner chain, an `if let` binding and a `match`
//! binding — into real native `TextBox`es (TwoWay, `<=>`) and plain `TextBlock`s (OneWay). Buttons
//! swap each owner for a new instance and poke the previous owner, so stale notifications are
//! observable; a deferred `context_popup` reads the same paths; a `CheckBox` unmounts and remounts
//! the whole block.
//!
//! The lower half checks that a focus request to an element under a collapsed ancestor is refused
//! without moving the current Core focus or the native first responder (#350 R9), for a native
//! `TextBox` and for a self-drawn tab stop. In section 2, Enter in A requests focus for B, the
//! `Request focus for D` button and Enter on C request it for D.
//!
//! Every observable state is a `TextBlock` line, so `macos-ui-driver` can read it from the
//! accessibility tree. The durable case is `tests/e2e/observable-owner-paths-focus.md`.

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use elwindui::core::input::{Key, KeyEventArgs};
use elwindui::core::layout::Visibility;
use elwindui::core::ui::{UIElementExt, WindowExt};

#[elwindui::store]
mod demo_store {
    pub struct DemoStore {
        #[observable(default = "store-A".to_string())]
        title: String,
    }
}

#[elwindui::store]
mod focus_status {
    pub struct FocusStatus {
        #[observable(default = "none".to_string())]
        focused: String,

        #[observable(default = "none".to_string())]
        last_request: String,

        // The last focus events, oldest first (`+A` got focus, `-A` lost it).
        #[observable(default = String::new())]
        focus_log: String,

        #[observable(default = elwindui::core::layout::Visibility::Collapsed)]
        hidden_visibility: elwindui::core::layout::Visibility,
    }
}

#[elwindui::viewmodel]
mod demo_document {
    pub struct DemoDocument {
        #[observable(default = String::new())]
        title: String,
    }
}

#[elwindui::viewmodel]
mod demo_shell {
    pub struct DemoShell {
        #[observable(default = DemoDocument::new())]
        current: std::rc::Rc<DemoDocument>,

        #[observable(default = None)]
        selected: Option<std::rc::Rc<DemoDocument>>,
    }
}

#[elwindui::environment_key(
    name = demo_injected_document,
    value = std::rc::Rc<DemoDocument>,
    default = DemoDocument::new()
)]
pub struct DemoInjectedDocument;

fn document(title: &str) -> Rc<DemoDocument> {
    let doc = DemoDocument::new();
    doc.set_title(title.to_string());
    doc
}

// --- owner swaps --------------------------------------------------------------------------------

#[derive(Default)]
struct Owners {
    shell: Option<Rc<DemoShell>>,
    /// The owner each swap replaced; "Poke old owners" writes to these.
    previous_current: Option<Rc<DemoDocument>>,
    previous_selected: Option<Rc<DemoDocument>>,
    previous_injected: Option<Rc<DemoDocument>>,
    injected: Option<Rc<DemoDocument>>,
    swaps: u32,
    pokes: u32,
}

thread_local! {
    static OWNERS: RefCell<Owners> = RefCell::new(Owners::default());
}

fn current_shell() -> Rc<DemoShell> {
    OWNERS.with(|owners| owners.borrow().shell.clone().expect("shell is set in main"))
}

fn swap_owners() {
    let shell = current_shell();
    OWNERS.with(|owners| {
        let mut owners = owners.borrow_mut();
        owners.swaps += 1;
        let suffix = (b'A' + (owners.swaps % 26) as u8) as char;
        owners.previous_current = Some(shell.current());
        shell.set_current(document(&format!("current-{suffix}")));
        owners.previous_selected = shell.selected();
        shell.set_selected(Some(document(&format!("selected-{suffix}"))));
        let injected = document(&format!("env-{suffix}"));
        owners.previous_injected = owners.injected.replace(Rc::clone(&injected));
        elwindui::core::environment::application_environment()
            .set::<DemoInjectedDocument>(injected);
    });
}

fn clear_selected() {
    let shell = current_shell();
    OWNERS.with(|owners| owners.borrow_mut().previous_selected = shell.selected());
    shell.set_selected(None);
}

fn poke_previous_owners() {
    OWNERS.with(|owners| {
        let mut owners = owners.borrow_mut();
        owners.pokes += 1;
        let stale = format!("STALE-{}", owners.pokes);
        for doc in [
            &owners.previous_current,
            &owners.previous_selected,
            &owners.previous_injected,
        ]
        .into_iter()
        .flatten()
        {
            doc.set_title(stale.clone());
        }
    });
}

fn bump_store() {
    let store = DemoStore::instance();
    store.set_title(format!("{}+", store.title()));
}

// --- focus requests -----------------------------------------------------------------------------

#[derive(Default)]
struct FocusTargets {
    native_hidden: Option<Weak<dyn UIElementExt>>,
    drawn_hidden: Option<Weak<dyn UIElementExt>>,
}

thread_local! {
    static FOCUS_TARGETS: RefCell<FocusTargets> = RefCell::new(FocusTargets::default());
}

fn request_focus(name: &str, target: impl Fn(&FocusTargets) -> Option<Weak<dyn UIElementExt>>) {
    let target = FOCUS_TARGETS.with(|targets| target(&targets.borrow()));
    let accepted = target
        .and_then(|target| target.upgrade())
        .is_some_and(|target| target.focus());
    FocusStatus::instance().set_last_request(format!("{name} -> {accepted}"));
}

fn on_enter_request(
    e: &KeyEventArgs,
    name: &str,
    target: fn(&FocusTargets) -> Option<Weak<dyn UIElementExt>>,
) {
    if e.key == Key::Enter {
        request_focus(name, target);
    }
}

/// Finds the container that starts collapsed and records its two children (B, then D) as the
/// focus-request targets.
fn register_focus_targets(roots: Vec<Rc<dyn UIElementExt>>) {
    fn find_collapsed(nodes: Vec<Rc<dyn UIElementExt>>) -> Option<Rc<dyn UIElementExt>> {
        nodes.into_iter().find_map(|node| {
            if node.visibility() == Visibility::Collapsed {
                Some(node)
            } else {
                find_collapsed(node.visual_children())
            }
        })
    }
    let Some(container) = find_collapsed(roots) else {
        return;
    };
    let children = container.visual_children();
    FOCUS_TARGETS.with(|targets| {
        let mut targets = targets.borrow_mut();
        targets.native_hidden = children.first().map(Rc::downgrade);
        targets.drawn_hidden = children.get(1).map(Rc::downgrade);
    });
}

/// Enter in the visible native TextBox A requests focus for B.
fn on_native_key(e: &KeyEventArgs) {
    if e.key == Key::Enter {
        request_focus("B", |t| t.native_hidden.clone());
    }
}

/// The `Request focus for D` button: checks the self-drawn target without Tab traversal (a native
/// button click does not take the first responder on macOS, so the current focus stays put).
fn request_drawn_focus() {
    request_focus("D", |t| t.drawn_hidden.clone());
}

/// Enter on the visible self-drawn tab stop requests focus for its hidden counterpart.
fn on_drawn_enter(e: &KeyEventArgs, target: &str) {
    if target == "D" {
        on_enter_request(e, "D", |t| t.drawn_hidden.clone());
    }
}

fn log_focus_event(event: String) {
    let status = FocusStatus::instance();
    let mut events: Vec<String> = status
        .focus_log()
        .split(' ')
        .filter(|e| !e.is_empty())
        .map(str::to_string)
        .collect();
    events.push(event);
    let keep = events.len().saturating_sub(8);
    status.set_focus_log(events[keep..].join(" "));
}

fn mark_focused(name: &str) {
    log_focus_event(format!("+{name}"));
    FocusStatus::instance().set_focused(name.to_string());
}

fn mark_unfocused(name: &str) {
    log_focus_event(format!("-{name}"));
    let status = FocusStatus::instance();
    if status.focused() == name {
        status.set_focused("none".to_string());
    }
}

fn toggle_hidden_container() {
    let status = FocusStatus::instance();
    let next = match status.hidden_visibility() {
        Visibility::Collapsed => Visibility::Visible,
        _ => Visibility::Collapsed,
    };
    status.set_hidden_visibility(next);
}

/// A self-drawn tab stop: no native control, focus is Core-only.
#[elwindui::component(inherits ContentControl)]
struct DrawnTabStop {
    #[prop(default = String::new())]
    label: String,

    #[prop(default = String::new())]
    enter_target: String,

    body: view! {
        tab_stop: true
        on_got_focus: || mark_focused(&label)
        on_lost_focus: || mark_unfocused(&label)
        on_key_down: |e| { on_drawn_enter(&e, &enter_target) }
    },

    template: template_view!(|templated_parent: Self| {
        HorizontalLayout {
            margin: 6.0
            TextBlock { text: format!("[{}]", label) }
        }
    }),
}

#[elwindui::component]
impl DrawnTabStop {}

// --- views --------------------------------------------------------------------------------------

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathsBlock {
    #[bindable]
    shell: Rc<DemoShell>,
    #[environment(demo_injected_document)]
    injected: Rc<DemoDocument>,

    body: view! {
        let if_let_editor = TextBox { width: 200.0, text <=> chosen.title, placeholder: "if-let" };
        let if_let_label = TextBlock { text: format!("iflet={}", chosen.title) };
        let match_editor = TextBox { width: 200.0, text <=> picked.title, placeholder: "match" };
        let match_label = TextBlock { text: format!("match={}", picked.title) };

        VerticalLayout {
            spacing: 4.0
            HorizontalLayout {
                spacing: 8.0
                TextBox { width: 200.0, text <=> DemoStore::instance().title, placeholder: "store" }
                TextBlock { text: format!("store={}", DemoStore::instance().title) }
            }
            HorizontalLayout {
                spacing: 8.0
                TextBox { width: 200.0, text <=> injected.title, placeholder: "env" }
                TextBlock { text: format!("env={}", injected.title) }
            }
            HorizontalLayout {
                spacing: 8.0
                TextBox { width: 200.0, text <=> shell.current.title, placeholder: "nested" }
                TextBlock { text: format!("nested={}", shell.current.title) }
            }
            if let Some(chosen) = shell.selected {
                HorizontalLayout { spacing: 8.0 if_let_editor if_let_label }
            } else {
                TextBlock { text: "iflet=none" }
            }
            match shell.selected {
                Some(picked) => HorizontalLayout { spacing: 8.0 match_editor match_label },
                None => TextBlock { text: "match=none" },
            }
            TextBlock {
                text: "Popup target (secondary-click)",
                context_popup: view! {
                    VerticalLayout {
                        margin: 8.0
                        TextBlock {
                            text: format!(
                                "popup={}|{}|{}",
                                DemoStore::instance().title,
                                injected.title,
                                shell.current.title
                            )
                        }
                    }
                },
            }
        }
    },
}

#[elwindui::component]
impl OwnerPathsBlock {}

#[elwindui::component(inherits VerticalLayout)]
struct OwnerPathsSection {
    #[bindable]
    shell: Rc<DemoShell>,
    #[prop(default = true)]
    mounted: bool,

    body: view! {
        let block = OwnerPathsBlock { shell: shell };

        VerticalLayout {
            spacing: 6.0
            TextBlock { text: "1. Observable owner paths" }
            HorizontalLayout {
                spacing: 8.0
                Button { text: "Swap owners", on_click: || swap_owners() }
                Button { text: "Poke old owners", on_click: || poke_previous_owners() }
                Button { text: "Clear selected", on_click: || clear_selected() }
                Button { text: "Bump store", on_click: || bump_store() }
                Button { text: "Toggle mounted", on_click: || mounted = !mounted }
            }
            if mounted {
                VerticalLayout { block }
            } else {
                TextBlock { text: "block=unmounted" }
            }
        }
    },
}

#[elwindui::component]
impl OwnerPathsSection {}

#[elwindui::component(inherits VerticalLayout)]
struct FocusSection {
    body: view! {
        on_mount {
            register_focus_targets(self.visual_children());
        }

        VerticalLayout {
            spacing: 6.0
            TextBlock { text: "2. Focus requests to collapsed targets" }
            HorizontalLayout {
                spacing: 8.0
                TextBox {
                    width: 200.0
                    placeholder: "A (native)"
                    on_got_focus: || mark_focused("A")
                    on_lost_focus: || mark_unfocused("A")
                    on_key_down: |e| { on_native_key(&e) }
                }
                DrawnTabStop { label: "C", enter_target: "D" }
                Button { text: "Toggle hidden container", on_click: || toggle_hidden_container() }
                Button { text: "Request focus for D", on_click: || request_drawn_focus() }
            }
            HorizontalLayout {
                spacing: 8.0
                visibility: FocusStatus::instance().hidden_visibility,
                TextBox {
                    width: 200.0
                    placeholder: "B (native, hidden)"
                    on_got_focus: || mark_focused("B")
                    on_lost_focus: || mark_unfocused("B")
                }
                DrawnTabStop { label: "D" }
            }
            TextBlock { text: format!("focused={}", FocusStatus::instance().focused) }
            TextBlock { text: format!("last_request={}", FocusStatus::instance().last_request) }
            TextBlock { text: format!("hidden={:?}", FocusStatus::instance().hidden_visibility) }
            TextBlock { text: format!("focus_log={}", FocusStatus::instance().focus_log) }
        }
    },
}

#[elwindui::component]
impl FocusSection {}

#[elwindui::component(inherits Window)]
struct OwnerPathsDemoWindow {
    #[bindable]
    shell: Rc<DemoShell>,
    body: view! {
        title: "elwindui Owner Paths Demo"
        width: 900.0
        height: 640.0
        content: VerticalLayout {
            margin: 12.0
            spacing: 16.0
            OwnerPathsSection { shell: shell }
            FocusSection { }
        }
    },
}

#[elwindui::component]
impl OwnerPathsDemoWindow {}

#[elwindui::main]
fn main() {
    let shell = DemoShell::new();
    shell.set_current(document("current-A"));
    shell.set_selected(Some(document("selected-A")));
    let injected = document("env-A");
    elwindui::core::environment::application_environment()
        .set::<DemoInjectedDocument>(Rc::clone(&injected));
    OWNERS.with(|owners| {
        let mut owners = owners.borrow_mut();
        owners.shell = Some(Rc::clone(&shell));
        owners.injected = Some(injected);
    });

    let window = elwindui::new!(OwnerPathsDemoWindow(shell: shell));
    window.show();
}
