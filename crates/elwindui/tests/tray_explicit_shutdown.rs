//! Issue #413: WinUI 3 defaults `Microsoft.UI.Xaml.Application.DispatcherShutdownMode` to
//! `OnLastWindowClose`, which caused a tray-only app (zero main windows) to terminate as soon as
//! a `TrayIcon.popup` (`InnerTrayPopupSurface`, an independent `Microsoft.UI.Xaml.Window`) or a
//! transient `Window` closed, even though a `TrayIcon` remained retained.
//!
//! This test runs in its own clean test binary/process (zero background `XamlWindow`s) and proves
//! across real `DispatcherQueue` turns that:
//! 1. Repeatedly opening and closing a tray popup while only `TrayIcon` is shown keeps the
//!    event loop alive.
//! 2. Opening and closing a transient `Window` while only `TrayIcon` is shown keeps the event
//!    loop alive.
//! 3. Closing the final `TrayIcon` cleanly ends `elwindui::application::run(...)`.

#![cfg(all(feature = "backend-winui3", target_os = "windows"))]

use elwindui::core::base::{Point, Rect, Size};
use elwindui::core::ui::popup::{PopupAnchor, PopupDismissPolicy, PopupFocusPolicy, PopupRequest};
use elwindui::core::ui::{
    SurfaceBackdrop, TextBlock, TextBlockExt, TrayIcon, TrayIconExt, UIElementExt, Window,
    WindowExt,
};
use std::cell::Cell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};

thread_local! {
    static SURVIVED_FIRST_POPUP_CLOSE: Cell<bool> = const { Cell::new(false) };
    static SURVIVED_SECOND_POPUP_CLOSE: Cell<bool> = const { Cell::new(false) };
    static SURVIVED_TRANSIENT_WINDOW_CLOSE: Cell<bool> = const { Cell::new(false) };
}

/// Yields once through the installed `WinUI3Dispatcher` (`DispatcherQueue::TryEnqueue`).
/// If WinUI 3 prematurely terminated its message loop on the preceding `XamlWindow::Close()`,
/// this future never resumes before `application::run` returns.
fn yield_ui_turn() -> impl Future<Output = ()> {
    struct YieldOnce(bool);
    impl Future for YieldOnce {
        type Output = ();
        fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
            if self.0 {
                Poll::Ready(())
            } else {
                self.0 = true;
                cx.waker().wake_by_ref();
                Poll::Pending
            }
        }
    }
    YieldOnce(false)
}

fn make_popup_request() -> PopupRequest {
    let content = TextBlock::new();
    content.set_text("Issue #413 tray popup probe");
    PopupRequest {
        content: content as Rc<dyn UIElementExt>,
        position: Point { x: 100.0, y: 100.0 },
        size: Size {
            width: 160.0,
            height: 60.0,
        },
        anchor: PopupAnchor::Rect(Rect {
            x: 100.0,
            y: 100.0,
            width: 24.0,
            height: 24.0,
        }),
        work_area: Rect {
            x: 0.0,
            y: 0.0,
            width: 1280.0,
            height: 720.0,
        },
        focus_policy: PopupFocusPolicy::None,
        dismiss_policy: PopupDismissPolicy::Explicit,
        backdrop: SurfaceBackdrop::Solid,
        teardown_scope: None,
    }
}

#[test]
fn winui3_tray_only_app_survives_popup_and_transient_window_close() {
    elwindui::init().expect("initialize WinUI3");
    SURVIVED_FIRST_POPUP_CLOSE.with(|flag| flag.set(false));
    SURVIVED_SECOND_POPUP_CLOSE.with(|flag| flag.set(false));
    SURVIVED_TRANSIENT_WINDOW_CLOSE.with(|flag| flag.set(false));

    elwindui::application::run(|| {
        let tray = TrayIcon::new();
        tray.show();

        elwindui::core::task::spawn_local(async move {
            // 1. First tray popup open -> close -> confirm event loop still pumps.
            let popup1 = tray
                .__tray_icon_peer()
                .popup_host()
                .show_popup(make_popup_request())
                .expect("first tray popup must open");
            popup1.close();
            drop(popup1);
            yield_ui_turn().await;
            SURVIVED_FIRST_POPUP_CLOSE.with(|flag| flag.set(true));

            // 2. Second tray popup open -> close -> confirm repeated cycles survive.
            let popup2 = tray
                .__tray_icon_peer()
                .popup_host()
                .show_popup(make_popup_request())
                .expect("second tray popup must open");
            popup2.close();
            drop(popup2);
            yield_ui_turn().await;
            SURVIVED_SECOND_POPUP_CLOSE.with(|flag| flag.set(true));

            // 3. Transient Window show -> close -> confirm event loop still pumps.
            let transient = Window::new();
            transient.set_title("Issue #413 transient window");
            transient.show();
            transient.close();
            drop(transient);
            yield_ui_turn().await;
            SURVIVED_TRANSIENT_WINDOW_CLOSE.with(|flag| flag.set(true));

            // 4. Closing the final TrayIcon must release retention and exit cleanly.
            tray.close();
        });
    });

    assert!(
        SURVIVED_FIRST_POPUP_CLOSE.with(Cell::get),
        "tray-only app must remain alive after closing its first tray popup"
    );
    assert!(
        SURVIVED_SECOND_POPUP_CLOSE.with(Cell::get),
        "tray-only app must remain alive after closing a second tray popup"
    );
    assert!(
        SURVIVED_TRANSIENT_WINDOW_CLOSE.with(Cell::get),
        "tray-only app must remain alive after closing a transient Window"
    );
}
