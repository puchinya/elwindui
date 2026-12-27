//! Executable main-thread regression for AppKit `TrayIcon`, ownerless `NSPanel` tray popups,
//! `Window`-owned popup focus compatibility, and `Window`+`TrayIcon` coexistence (Issue #401).

fn main() {
    elwindui_backend_appkit::run_tray_runtime_regression();
}
