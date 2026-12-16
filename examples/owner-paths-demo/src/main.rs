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
//!
//! Instrumentation (fixture-side, no product change): each of the five OneWay status lines counts
//! how often its text is evaluated (`seen`), and `Report` publishes those counts and the current
//! and previous owners' titles as `evals=` / `owners=` lines. A duplicate or stale subscription
//! shows up as extra evaluations for one model change, or as evaluations while the block is
//! unmounted or only an old owner changed. Focus requests and focus events carry sequence numbers
//! so every action can be told apart from an earlier one, and `targets=` tells whether B and D were
//! positively identified.

#![allow(macro_expanded_macro_exports_accessed_by_absolute_paths)]

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use elwindui::core::accessibility::AccessibilityRole;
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
mod probe_status {
    /// Fixture instrumentation published by the `Report` button (see the module doc).
    pub struct ProbeStatus {
        #[observable(default = "none".to_string())]
        evals: String,

        #[observable(default = "none".to_string())]
        owners: String,
    }
}

#[elwindui::store]
mod focus_status {
    pub struct FocusStatus {
        #[observable(default = "none".to_string())]
        focused: String,

        // `<seq> <target> -> <true|false|missing>`: `seq` counts requests from 1, so a fresh
        // request is told apart from an earlier one with the same outcome; `missing` means the
        // fixture could not reach the target (never a genuine refusal).
        #[observable(default = "0 none".to_string())]
        last_request: String,

        // The last focus events, oldest first, each `<seq>:+A` (got focus) or `<seq>:-A` (lost it);
        // `seq` counts every event from 1.
        #[observable(default = String::new())]
        focus_log: String,

        // Whether the hidden targets were positively identified: `B:<ok|missing>,D:<ok|missing>`.
        #[observable(default = "B:missing,D:missing".to_string())]
        targets: String,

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

/// Appends `*` to the title of every current owner (store excluded): one model change per path,
/// made without native input.
fn rename_owners() {
    let shell = current_shell();
    let current = shell.current();
    current.set_title(format!("{}*", current.title()));
    if let Some(selected) = shell.selected() {
        selected.set_title(format!("{}*", selected.title()));
    }
    if let Some(injected) = OWNERS.with(|owners| owners.borrow().injected.clone()) {
        injected.set_title(format!("{}*", injected.title()));
    }
}

// --- instrumentation ----------------------------------------------------------------------------

thread_local! {
    /// How often each OneWay status line's text was evaluated.
    static EVALS: RefCell<BTreeMap<&'static str, u32>> = RefCell::new(BTreeMap::new());
}

/// Counts one evaluation of `path`'s status line; returns an empty string, so the line's text is
/// unchanged.
fn seen(path: &'static str) -> &'static str {
    EVALS.with(|evals| *evals.borrow_mut().entry(path).or_default() += 1);
    ""
}

fn title_or(doc: Option<&Rc<DemoDocument>>, missing: &str) -> String {
    doc.map_or_else(|| missing.to_string(), |doc| doc.title())
}

/// Publishes the evaluation counts and the owners' titles (`-` when there is no previous owner).
fn report() {
    let evals = EVALS.with(|evals| {
        ["store", "env", "nested", "iflet", "match"]
            .iter()
            .map(|path| format!("{path}:{}", evals.borrow().get(path).copied().unwrap_or(0)))
            .collect::<Vec<_>>()
            .join(";")
    });
    let shell = current_shell();
    let owners = OWNERS.with(|owners| {
        let owners = owners.borrow();
        format!(
            "cur:{};sel:{};env:{};pcur:{};psel:{};penv:{}",
            shell.current().title(),
            title_or(shell.selected().as_ref(), "none"),
            title_or(owners.injected.as_ref(), "none"),
            title_or(owners.previous_current.as_ref(), "-"),
            title_or(owners.previous_selected.as_ref(), "-"),
            title_or(owners.previous_injected.as_ref(), "-"),
        )
    });
    let probe = ProbeStatus::instance();
    probe.set_evals(evals);
    probe.set_owners(owners);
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

thread_local! {
    static REQUEST_SEQ: Cell<u32> = const { Cell::new(0) };
    static FOCUS_EVENT_SEQ: Cell<u32> = const { Cell::new(0) };
}

/// Calls `focus()` on the target and publishes `<seq> <name> -> <result>`, where `result` is the
/// value `focus()` returned, or `missing` when the target is unregistered or already dropped.
fn request_focus(name: &str, target: impl Fn(&FocusTargets) -> Option<Weak<dyn UIElementExt>>) {
    let seq = REQUEST_SEQ.with(|seq| {
        seq.set(seq.get() + 1);
        seq.get()
    });
    let target = FOCUS_TARGETS
        .with(|targets| target(&targets.borrow()))
        .and_then(|target| target.upgrade());
    let result = match target {
        Some(target) => target.focus().to_string(),
        None => "missing".to_string(),
    };
    FocusStatus::instance().set_last_request(format!("{seq} {name} -> {result}"));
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
    let children = find_collapsed(roots)
        .map(|container| container.visual_children())
        .unwrap_or_default();
    // B must be the container's native text input and D its self-drawn tab stop (not a text input;
    // its template, and so its `[D]` text, does not exist while the container is collapsed).
    // Anything else leaves the target unregistered, so a request reports `missing`.
    let is_text_input = |node: &Rc<dyn UIElementExt>| {
        node.accessibility_semantics()
            .is_some_and(|semantics| semantics.role == AccessibilityRole::TextInput)
    };
    let native = children.first().filter(|node| is_text_input(node));
    let drawn = children
        .get(1)
        .filter(|node| node.is_tab_stop() && !is_text_input(node));
    let state = |found: bool| if found { "ok" } else { "missing" };
    FocusStatus::instance().set_targets(format!(
        "B:{},D:{}",
        state(native.is_some() && children.len() == 2),
        state(drawn.is_some() && children.len() == 2)
    ));
    if children.len() != 2 {
        return;
    }
    FOCUS_TARGETS.with(|targets| {
        let mut targets = targets.borrow_mut();
        targets.native_hidden = native.map(Rc::downgrade);
        targets.drawn_hidden = drawn.map(Rc::downgrade);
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
    let seq = FOCUS_EVENT_SEQ.with(|seq| {
        seq.set(seq.get() + 1);
        seq.get()
    });
    events.push(format!("{seq}:{event}"));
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
        let if_let_label = TextBlock { text: format!("iflet={}{}", chosen.title, seen("iflet")) };
        let match_editor = TextBox { width: 200.0, text <=> picked.title, placeholder: "match" };
        let match_label = TextBlock { text: format!("match={}{}", picked.title, seen("match")) };

        VerticalLayout {
            spacing: 4.0
            HorizontalLayout {
                spacing: 8.0
                TextBox { width: 200.0, text <=> DemoStore::instance().title, placeholder: "store" }
                TextBlock { text: format!("store={}{}", DemoStore::instance().title, seen("store")) }
            }
            HorizontalLayout {
                spacing: 8.0
                TextBox { width: 200.0, text <=> injected.title, placeholder: "env" }
                TextBlock { text: format!("env={}{}", injected.title, seen("env")) }
            }
            HorizontalLayout {
                spacing: 8.0
                TextBox { width: 200.0, text <=> shell.current.title, placeholder: "nested" }
                TextBlock { text: format!("nested={}{}", shell.current.title, seen("nested")) }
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
            HorizontalLayout {
                spacing: 8.0
                Button { text: "Rename owners", on_click: || rename_owners() }
                Button { text: "Report", on_click: || report() }
            }
            TextBlock { text: format!("evals={}", ProbeStatus::instance().evals) }
            TextBlock { text: format!("owners={}", ProbeStatus::instance().owners) }
            // Built inline in the branch, so leaving it unmounts the block and entering it builds a
            // new one (a view `let` element would only be detached and keep its subscriptions).
            if mounted {
                VerticalLayout { OwnerPathsBlock { shell: shell } }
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
            TextBlock { text: format!("targets={}", FocusStatus::instance().targets) }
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
