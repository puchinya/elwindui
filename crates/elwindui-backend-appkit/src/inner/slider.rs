//! `NSSlider` — a continuous-value control. `NSSlider` inherits `NSControl` directly (not
//! `NSButton`), so it needs its own target/action trampoline rather than reusing `ButtonTarget` —
//! same reasoning as `inner/toggle_switch.rs`'s own `ToggleSwitchTarget` (`NSSwitch` is likewise
//! not an `NSButton`), whose exact shape this mirrors.

use crate::ffi::{AnyView, mtm};
use objc2::MainThreadOnly;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, DefinedClass, Message, define_class, msg_send, sel};
use objc2_app_kit::{NSControl, NSSlider};
use objc2_foundation::{NSObjectProtocol, NSRect};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub(crate) struct ElwinduiSliderIvars {
    /// The normalized Core step (`SliderPeer::set_step`), or `None` while continuous.
    step: Cell<Option<f64>>,
}

define_class!(
    /// `NSSlider` whose keyboard commands move by exactly one Core step while a step is set, the
    /// AppKit counterpart of WinUI3's `SmallChange` = step (Issue #341). `NSSlider`'s own keyboard
    /// increment is a fixed fraction of the range, smaller than half a step for most steps, so
    /// Core's snapping would push every arrow press straight back. Continuous sliders keep the
    /// native increment.
    #[unsafe(super(NSSlider))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ElwinduiSliderIvars]
    pub(crate) struct ElwinduiSlider;

    unsafe impl NSObjectProtocol for ElwinduiSlider {}

    impl ElwinduiSlider {
        #[unsafe(method(moveRight:))]
        fn move_right(&self, sender: Option<&AnyObject>) {
            if !self.step_by(1.0) {
                unsafe { msg_send![super(self), moveRight: sender] }
            }
        }

        #[unsafe(method(moveUp:))]
        fn move_up(&self, sender: Option<&AnyObject>) {
            if !self.step_by(1.0) {
                unsafe { msg_send![super(self), moveUp: sender] }
            }
        }

        #[unsafe(method(moveLeft:))]
        fn move_left(&self, sender: Option<&AnyObject>) {
            if !self.step_by(-1.0) {
                unsafe { msg_send![super(self), moveLeft: sender] }
            }
        }

        #[unsafe(method(moveDown:))]
        fn move_down(&self, sender: Option<&AnyObject>) {
            if !self.step_by(-1.0) {
                unsafe { msg_send![super(self), moveDown: sender] }
            }
        }
    }
);

impl ElwinduiSlider {
    fn new() -> Retained<Self> {
        let this = Self::alloc(mtm()).set_ivars(ElwinduiSliderIvars {
            step: Cell::new(None),
        });
        unsafe { msg_send![super(this), initWithFrame: NSRect::default()] }
    }

    /// Moves one step in `direction` and reports it like a user change; `false` when continuous,
    /// so the caller falls back to the native increment.
    fn step_by(&self, direction: f64) -> bool {
        let Some(step) = self.ivars().step.get() else {
            return false;
        };
        let (low, high) = {
            let (a, b) = (self.minValue(), self.maxValue());
            (a.min(b), a.max(b))
        };
        let next = stepped_value(self.doubleValue(), direction * step, low, high);
        if next != self.doubleValue() {
            self.setDoubleValue(next);
            let control: &NSControl = self;
            unsafe {
                control.sendAction_to(control.action(), control.target().as_deref());
            }
        }
        true
    }
}

/// `value + delta`, kept inside `low..=high`.
fn stepped_value(value: f64, delta: f64, low: f64, high: f64) -> f64 {
    (value + delta).clamp(low, high)
}

pub(crate) struct InnerSlider {
    pub(crate) handle: AnyView,
    ns: Retained<ElwinduiSlider>,
    target_storage: Rc<RefCell<Option<Retained<SliderTarget>>>>,
}

impl InnerSlider {
    pub(crate) fn new() -> Self {
        let ns = ElwinduiSlider::new();
        let handle = AnyView::from(Retained::<ElwinduiSlider>::into_super(ns.clone()));
        Self {
            handle,
            ns,
            target_storage: Rc::new(RefCell::new(None)),
        }
    }

    pub(crate) fn handle(&self) -> AnyView {
        self.handle.clone()
    }

    pub(crate) fn set_enabled(&self, enabled: bool) {
        self.ns.setEnabled(enabled);
    }

    pub(crate) fn set_value(&self, value: f32) {
        self.ns.setDoubleValue(value as f64);
    }

    pub(crate) fn set_min(&self, min: f32) {
        self.ns.setMinValue(min as f64);
    }

    pub(crate) fn set_max(&self, max: f32) {
        self.ns.setMaxValue(max as f64);
    }

    /// `NSControl.isContinuous` defaults to `YES` for `NSSlider`, so this fires repeatedly while
    /// dragging — matching a slider's usual UX, and needing no explicit opt-in (`Slider`'s own doc
    /// comment, elwindui-core).
    /// `NSSlider` has no step API: Core snaps every user change and pushes a corrected value back
    /// (`native_peer_design.md` §7b, #321). The step only tunes the keyboard: arrow keys move one
    /// step (`ElwinduiSlider`, Issue #341).
    pub(crate) fn set_step(&self, step: Option<f32>) {
        self.ns.ivars().step.set(step.map(f64::from));
    }

    pub(crate) fn set_on_change(&self, callback: Box<dyn Fn(f32)>) {
        let ns = self.ns.clone();
        let target = SliderTarget::new(SliderTargetIvars {
            callback: Box::new(move || callback(ns.doubleValue() as f32)),
        });
        unsafe {
            self.ns.setTarget(Some(&target));
            self.ns.setAction(Some(sel!(perform:)));
        }
        *self.target_storage.borrow_mut() = Some(target);
    }
}

struct SliderTargetIvars {
    callback: Box<dyn Fn()>,
}

define_class!(
    #[unsafe(super(objc2_foundation::NSObject))]
    #[ivars = SliderTargetIvars]
    struct SliderTarget;

    unsafe impl NSObjectProtocol for SliderTarget {}

    impl SliderTarget {
        #[unsafe(method(perform:))]
        fn perform(&self, _sender: &AnyObject) {
            // The only owning `Retained` lives in the widget's `target_storage`; a handler that
            // releases the last owner (`dispose` -> `set_on_change`) would otherwise free this
            // target mid-call. Hold it for exactly the duration of the call (Issue #313).
            let _in_flight: Retained<Self> = self.retain();
            (self.ivars().callback)();
        }
    }
);

impl SliderTarget {
    fn new(ivars: SliderTargetIvars) -> Retained<Self> {
        let this = Self::alloc().set_ivars(ivars);
        unsafe { msg_send![super(this), init] }
    }
}

#[cfg(test)]
mod tests {
    use super::stepped_value;

    #[test]
    fn a_keyboard_step_moves_by_the_step_and_stays_in_range() {
        assert_eq!(stepped_value(1.0, 0.25, 0.0, 2.0), 1.25);
        assert_eq!(stepped_value(1.0, -0.25, 0.0, 2.0), 0.75);
        assert_eq!(stepped_value(1.9, 0.25, 0.0, 2.0), 2.0);
        assert_eq!(stepped_value(0.1, -0.25, 0.0, 2.0), 0.0);
    }
}
