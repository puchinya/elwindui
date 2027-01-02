//! Chooses `NSApplication.mainMenu`, the application's only menu bar, among the menu bars of every
//! `Window` and `ApplicationMenu` (Issue #326, `docs/specs/ui_spec.md` §9). Nothing else sets it.

use crate::ffi::mtm;
use crate::inner::InnerMenuBar;
use objc2::rc::Retained;
use objc2_app_kit::{NSApplication, NSMenu};
use std::cell::{Cell, RefCell};

/// Identifies a `Window` or `ApplicationMenu`. Never reused, so a late notification from a released
/// window cannot name another one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MenuOwner(u64);

impl MenuOwner {
    pub(crate) fn new() -> Self {
        thread_local! {
            static NEXT: Cell<u64> = const { Cell::new(0) };
        }
        NEXT.with(|next| Self(next.replace(next.get() + 1)))
    }
}

/// What to do with the displayed menu bar.
#[derive(Debug, PartialEq, Eq)]
enum Display<M> {
    Keep,
    Show(M),
    /// Only the application-name menu.
    Standard,
}

struct MenuBars<M> {
    attached: Vec<(MenuOwner, M)>,
    /// The front `Window`, whether or not it has a menu bar.
    front: Option<MenuOwner>,
    /// The `ApplicationMenu`s in use, in the order they were shown.
    application: Vec<MenuOwner>,
    /// The displayed menu bar, unless it is the standard one or none was ever shown.
    displayed: Option<M>,
}

impl<M: Clone + PartialEq> MenuBars<M> {
    const fn new() -> Self {
        Self {
            attached: Vec::new(),
            front: None,
            application: Vec::new(),
            displayed: None,
        }
    }

    fn of(&self, owner: Option<MenuOwner>) -> Option<&M> {
        let owner = owner?;
        let entry = self
            .attached
            .iter()
            .find(|(attached, _)| *attached == owner);
        entry.map(|(_, menu)| menu)
    }

    fn attach(&mut self, owner: MenuOwner, menu: Option<M>) {
        self.attached.retain(|(attached, _)| *attached != owner);
        if let Some(menu) = menu {
            self.attached.push((owner, menu));
        }
    }

    fn leave_front(&mut self, owner: MenuOwner) {
        if self.front == Some(owner) {
            self.front = None;
        }
    }

    fn show_application(&mut self, owner: MenuOwner) {
        self.hide_application(owner);
        self.application.push(owner);
    }

    fn hide_application(&mut self, owner: MenuOwner) {
        self.application.retain(|shown| *shown != owner);
    }

    fn remove(&mut self, owner: MenuOwner) {
        self.attach(owner, None);
        self.leave_front(owner);
        self.hide_application(owner);
    }

    /// Applies the display rules of `ui_spec.md` §9 and records the result.
    fn update(&mut self) -> Display<M> {
        let wanted = self
            .of(self.front)
            .or_else(|| self.of(self.application.last().copied()))
            .cloned();
        match (wanted, &self.displayed) {
            (Some(menu), Some(displayed)) if menu == *displayed => Display::Keep,
            (Some(menu), _) => {
                self.displayed = Some(menu.clone());
                Display::Show(menu)
            }
            (None, Some(displayed)) if !self.attached.iter().any(|(_, menu)| menu == displayed) => {
                self.displayed = None;
                Display::Standard
            }
            (None, _) => Display::Keep,
        }
    }
}

thread_local! {
    static MENU_BARS: RefCell<MenuBars<Retained<NSMenu>>> = const { RefCell::new(MenuBars::new()) };
}

fn change(apply: impl FnOnce(&mut MenuBars<Retained<NSMenu>>)) {
    let display = MENU_BARS.try_with(|bars| {
        let mut bars = bars.borrow_mut();
        apply(&mut bars);
        bars.update()
    });
    let menu = match display {
        // `Err`: a window dropped while the exiting thread releases its thread-locals.
        Ok(Display::Keep) | Err(_) => return,
        Ok(Display::Show(menu)) => menu,
        Ok(Display::Standard) => InnerMenuBar::new().ns,
    };
    NSApplication::sharedApplication(mtm()).setMainMenu(Some(&menu));
}

/// Sets or clears the menu bar of `owner`.
pub(crate) fn attach(owner: MenuOwner, menu_bar: Option<&InnerMenuBar>) {
    change(|bars| bars.attach(owner, menu_bar.map(|menu_bar| menu_bar.ns.clone())));
}

/// The `Window` `owner` is now in front of the application's others.
pub(crate) fn enter_front(owner: MenuOwner) {
    change(|bars| bars.front = Some(owner));
}

/// The `Window` `owner` is no longer shown.
pub(crate) fn leave_front(owner: MenuOwner) {
    change(|bars| bars.leave_front(owner));
}

/// Uses the `ApplicationMenu` `owner`, in place of any shown before it.
pub(crate) fn show_application(owner: MenuOwner) {
    change(|bars| bars.show_application(owner));
}

/// Stops using the `ApplicationMenu` `owner`.
pub(crate) fn hide_application(owner: MenuOwner) {
    change(|bars| bars.hide_application(owner));
}

/// Forgets `owner`, which was closed or released.
pub(crate) fn remove(owner: MenuOwner) {
    change(|bars| bars.remove(owner));
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: MenuOwner = MenuOwner(1);
    const B: MenuOwner = MenuOwner(2);
    const APP: MenuOwner = MenuOwner(3);
    const APP2: MenuOwner = MenuOwner(4);

    fn shown(name: &'static str) -> Display<&'static str> {
        Display::Show(name)
    }

    #[test]
    fn the_front_window_decides() {
        let mut bars = MenuBars::new();
        bars.attach(A, Some("a"));
        assert_eq!(bars.update(), Display::Keep, "A is not in front yet");
        bars.front = Some(A);
        assert_eq!(bars.update(), shown("a"));
        bars.attach(B, Some("b"));
        assert_eq!(bars.update(), Display::Keep, "B is behind A");
        bars.front = Some(B);
        assert_eq!(bars.update(), shown("b"));
        bars.attach(B, Some("b2"));
        assert_eq!(bars.update(), shown("b2"));
    }

    #[test]
    fn the_application_menu_fills_in_and_the_last_shown_one_wins() {
        let mut bars = MenuBars::new();
        bars.attach(A, Some("a"));
        bars.attach(APP, Some("app"));
        bars.attach(APP2, Some("app2"));
        bars.front = Some(A);
        bars.show_application(APP);
        assert_eq!(bars.update(), shown("a"));
        bars.front = Some(B);
        assert_eq!(bars.update(), shown("app"), "B has no menu bar");
        bars.show_application(APP2);
        assert_eq!(bars.update(), shown("app2"));
        bars.hide_application(APP2);
        assert_eq!(bars.update(), shown("app"));
        bars.front = Some(A);
        assert_eq!(bars.update(), shown("a"));
        bars.leave_front(A);
        assert_eq!(bars.update(), shown("app"), "no window is in front");
    }

    #[test]
    fn without_a_candidate_the_display_stays_until_its_menu_is_detached() {
        let mut bars = MenuBars::new();
        assert_eq!(bars.update(), Display::Keep, "nothing was ever shown");
        bars.attach(A, Some("a"));
        bars.front = Some(A);
        bars.update();
        bars.front = Some(B);
        assert_eq!(bars.update(), Display::Keep);
        bars.remove(A);
        assert_eq!(bars.update(), Display::Standard);
        assert_eq!(bars.update(), Display::Keep);
        bars.attach(B, Some("a"));
        assert_eq!(bars.update(), shown("a"), "the menu can be shown again");
    }

    /// Closing the front window: the next one's notification may come before or after.
    #[test]
    fn the_order_of_close_and_the_next_front_window_does_not_matter() {
        for next_first in [true, false] {
            let mut bars = MenuBars::new();
            bars.attach(A, Some("a"));
            bars.attach(B, Some("b"));
            bars.front = Some(A);
            bars.update();
            if next_first {
                bars.front = Some(B);
                bars.update();
                bars.remove(A);
            } else {
                bars.remove(A);
                bars.update();
                bars.front = Some(B);
            }
            bars.update();
            assert_eq!(bars.displayed, Some("b"), "next_first={next_first}");
        }
    }
}
