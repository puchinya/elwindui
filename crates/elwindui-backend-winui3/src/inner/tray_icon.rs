//! Win32 `Shell_NotifyIconW` implementation behind `elwindui::ui::TrayIcon`.
//!
//! Uses a dedicated hidden Win32 helper window on the UI thread to receive tray icon callback
//! messages and `TaskbarCreated` notifications, Win32 `TrackPopupMenuEx` for native tray context
//! menus (works with zero visible XAML windows), and [`WinUI3TrayPopupHost`] for arbitrary
//! declarative `popup: view! { .. }` and custom-rendered menus.

use crate::bindings::Microsoft::Graphics::Canvas::{CanvasDevice, ICanvasResourceCreator};
use crate::bindings::Microsoft::UI::Windowing::{DisplayArea, DisplayAreaFallback};
use crate::inner::menu::InnerMenu;
use crate::inner::tray_popup::{TrayToggleTracker, WinUI3TrayPopupHost};
use elwindui_core::base::{Point, Rect};
use elwindui_core::graphics::{AlphaMode, Color, IconSource, ImageData, ImageSource};
use elwindui_core::ui::TrayIconExt;
use elwindui_core::ui::native::{TrayClickEvent, TrayClickKind};
use elwindui_core::ui::popup::{PopupAnchor, PopupHost};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use windows::Graphics::PointInt32;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, GetDC, HBITMAP, ReleaseDC,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    NOTIFYICON_VERSION_4, NOTIFYICONDATAW, NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CopyIcon, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, GWLP_USERDATA, GetCursorPos, GetWindowLongPtrW, HICON, HMENU,
    ICONINFO, IDI_APPLICATION, InsertMenuItemW, LoadIconW, MENUITEMINFOW, MFS_DISABLED,
    MFS_ENABLED, MFS_GRAYED, MFT_STRING, MIIM_BITMAP, MIIM_FTYPE, MIIM_ID, MIIM_STATE, MIIM_STRING,
    PostMessageW, RegisterClassW, RegisterWindowMessageW, SM_CXSMICON, SM_CYSMICON,
    SetForegroundWindow, SetWindowLongPtrW, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_TOPALIGN, TPMPARAMS, TrackPopupMenuEx, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_APP, WM_CONTEXTMENU, WM_LBUTTONDOWN, WM_NULL, WNDCLASSW,
};
use windows::core::{Interface, PWSTR, w};

const WM_TRAY_CALLBACK: u32 = WM_APP + 0x201;
const NIN_SELECT: u32 = 0x0400;
const NIN_KEYSELECT: u32 = 0x0401;

thread_local! {
    static TRAY_CLASS_REGISTERED: Cell<bool> = const { Cell::new(false) };
    static TASKBAR_CREATED_MSG: Cell<u32> = const { Cell::new(0) };
    static NEXT_TRAY_UID: Cell<u32> = const { Cell::new(1) };
    static TRAY_DISPATCH: RefCell<HashMap<isize, Weak<TraySharedState>>> =
        RefCell::new(HashMap::new());
}

struct TraySharedState {
    hwnd: Cell<HWND>,
    uid: u32,
    visible: Cell<bool>,
    added_to_shell: Cell<bool>,
    closed: Cell<bool>,
    hicon: Cell<HICON>,
    icon: RefCell<Option<IconSource>>,
    tooltip: RefCell<Option<String>>,
    click_cb: RefCell<Option<Rc<dyn Fn(TrayClickEvent)>>>,
    toggle_tracker: Rc<TrayToggleTracker>,
}

impl TraySharedState {
    fn notify_icon_data(&self) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd.get(),
            uID: self.uid,
            uCallbackMessage: WM_TRAY_CALLBACK,
            ..Default::default()
        };
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let hicon = self.hicon.get();
        if !hicon.0.is_null() {
            data.hIcon = hicon;
            data.uFlags |= NIF_ICON;
        }
        // `NOTIFYICON_VERSION_4` suppresses the standard tooltip unless `NIF_SHOWTIP` is set.
        data.uFlags |= NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        if let Some(tip) = self.tooltip.borrow().as_deref() {
            let encoded: Vec<u16> = tip.encode_utf16().take(data.szTip.len() - 1).collect();
            data.szTip[..encoded.len()].copy_from_slice(&encoded);
            data.szTip[encoded.len()] = 0;
        }
        data
    }

    fn sync_shell_icon(&self) {
        if self.closed.get() || !self.visible.get() {
            return;
        }
        let hwnd = self.hwnd.get();
        if hwnd.0.is_null() {
            return;
        }
        let data = self.notify_icon_data();
        unsafe {
            if self.added_to_shell.get() {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
            } else if Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
                let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
                // Re-apply flags/tooltip under `NOTIFYICON_VERSION_4` so `NIF_SHOWTIP` is active
                // immediately on initial add and after `TaskbarCreated` re-registration.
                let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
                self.added_to_shell.set(true);
            }
        }
    }

    fn remove_from_shell(&self) {
        if !self.added_to_shell.replace(false) {
            return;
        }
        let hwnd = self.hwnd.get();
        if hwnd.0.is_null() {
            return;
        }
        let data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: self.uid,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
        }
    }

    fn physical_icon_rect(&self) -> Option<RECT> {
        let hwnd = self.hwnd.get();
        if hwnd.0.is_null() {
            return None;
        }
        let ident = NOTIFYICONIDENTIFIER {
            cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: hwnd,
            uID: self.uid,
            ..Default::default()
        };
        unsafe { Shell_NotifyIconGetRect(&ident).ok() }
    }

    fn dpi_scale(&self) -> f64 {
        let hwnd = self.hwnd.get();
        let dpi = if !hwnd.0.is_null() {
            unsafe { GetDpiForWindow(hwnd) }
        } else {
            96
        };
        if dpi > 0 { dpi as f64 / 96.0 } else { 1.0 }
    }

    fn rebuild_hicon(&self) {
        let icon = self.icon.borrow().clone();
        let Some(icon) = icon else {
            // Explicit `None`: clear and destroy any previously owned `HICON`.
            let old = self.hicon.replace(HICON::default());
            if !old.0.is_null() {
                unsafe {
                    let _ = DestroyIcon(old);
                }
            }
            return;
        };

        let hwnd = self.hwnd.get();
        let dpi = if !hwnd.0.is_null() {
            unsafe { GetDpiForWindow(hwnd) }
        } else {
            96
        };
        let width = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, dpi) }.max(16) as u32;
        let height = unsafe { GetSystemMetricsForDpi(SM_CYSMICON, dpi) }.max(16) as u32;

        // Convert *before* discarding the previous handle: if conversion fails on a user-supplied
        // invalid image, preserve any existing valid `HICON` across `NIM_MODIFY`, `hide()->show()`,
        // and `TaskbarCreated`, or install a usable owned default `HICON` if none exists yet.
        if let Some(new_hicon) = icon_source_to_hicon(&icon, width, height) {
            let old = self.hicon.replace(new_hicon);
            if !old.0.is_null() {
                unsafe {
                    let _ = DestroyIcon(old);
                }
            }
        } else if self.hicon.get().0.is_null() {
            if let Some(default_hicon) = create_default_hicon(width, height) {
                self.hicon.set(default_hicon);
            }
        }
    }

    fn anchor_and_work_area(&self) -> (PopupAnchor, Rect) {
        let scale = self.dpi_scale() as f32;
        let (anchor, probe_pt) = if let Some(r) = self.physical_icon_rect() {
            let rect = Rect {
                x: r.left as f32 / scale,
                y: r.top as f32 / scale,
                width: (r.right - r.left).max(1) as f32 / scale,
                height: (r.bottom - r.top).max(1) as f32 / scale,
            };
            (
                PopupAnchor::Rect(rect),
                PointInt32 {
                    X: (r.left + r.right) / 2,
                    Y: (r.top + r.bottom) / 2,
                },
            )
        } else {
            let mut cursor = POINT::default();
            let _ = unsafe { GetCursorPos(&mut cursor) };
            (
                PopupAnchor::Point(Point {
                    x: cursor.x as f32 / scale,
                    y: cursor.y as f32 / scale,
                }),
                PointInt32 {
                    X: cursor.x,
                    Y: cursor.y,
                },
            )
        };

        let work_area = DisplayArea::GetFromPoint(probe_pt, DisplayAreaFallback::Primary)
            .ok()
            .and_then(|area| area.WorkArea().ok())
            .map(|wa| Rect {
                x: wa.X as f32 / scale,
                y: wa.Y as f32 / scale,
                width: wa.Width.max(1) as f32 / scale,
                height: wa.Height.max(1) as f32 / scale,
            })
            .unwrap_or(Rect {
                x: 0.0,
                y: 0.0,
                width: 1920.0,
                height: 1040.0,
            });

        (anchor, work_area)
    }

    fn dispatch_click(&self, kind: TrayClickKind, popup_dismissed_by_this_click: bool) {
        let cb = self.click_cb.borrow().clone();
        if let Some(cb) = cb {
            let (anchor, work_area) = self.anchor_and_work_area();
            cb(TrayClickEvent {
                kind,
                anchor,
                work_area,
                popup_dismissed_by_this_click,
            });
        }
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let taskbar_created = TASKBAR_CREATED_MSG.with(Cell::get);
    if msg == WM_TRAY_CALLBACK || (taskbar_created != 0 && msg == taskbar_created) {
        let key = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
        let state = TRAY_DISPATCH.with(|map| map.borrow().get(&key).and_then(Weak::upgrade));
        if let Some(state) = state {
            if taskbar_created != 0 && msg == taskbar_created {
                state.added_to_shell.set(false);
                state.sync_shell_icon();
                return LRESULT(0);
            }
            let event_msg = (lparam.0 & 0xFFFF) as u32;
            match event_msg {
                // Under `NOTIFYICON_VERSION_4`, Shell delivers `WM_LBUTTONDOWN` on press followed
                // by `NIN_SELECT` on release (or `NIN_KEYSELECT` on keyboard activation), and
                // `WM_CONTEXTMENU` on right-click or keyboard context-menu invocation.
                WM_LBUTTONDOWN => {
                    state.toggle_tracker.on_primary_button_down();
                    return LRESULT(0);
                }
                NIN_SELECT => {
                    let dismissed = state.toggle_tracker.on_primary_select();
                    state.dispatch_click(TrayClickKind::Primary, dismissed);
                    return LRESULT(0);
                }
                NIN_KEYSELECT => {
                    let dismissed = state.toggle_tracker.on_key_select();
                    state.dispatch_click(TrayClickKind::Primary, dismissed);
                    return LRESULT(0);
                }
                WM_CONTEXTMENU => {
                    state.toggle_tracker.on_secondary_click();
                    state.dispatch_click(TrayClickKind::Secondary, false);
                    return LRESULT(0);
                }
                _ => {}
            }
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn ensure_tray_window_class() {
    TRAY_CLASS_REGISTERED.with(|registered| {
        if registered.get() {
            return;
        }
        let hinstance = unsafe { GetModuleHandleW(None) }.unwrap_or_default();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(tray_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: w!("ElwinduiTrayMessageWindow"),
            ..Default::default()
        };
        unsafe {
            RegisterClassW(&wc);
            let msg = RegisterWindowMessageW(w!("TaskbarCreated"));
            TASKBAR_CREATED_MSG.with(|slot| slot.set(msg));
        }
        registered.set(true);
    });
}

fn icon_source_to_bgra(
    icon: &IconSource,
    width: u32,
    height: u32,
    system_fg: Color,
    premultiply: bool,
) -> Option<Vec<u8>> {
    match icon {
        IconSource::System(system_icon) => {
            let vec_source =
                elwindui_core::graphics::__system_icon_vector(*system_icon, system_fg.into());
            let ImageSource::Vector(vector) = vec_source else {
                return None;
            };
            rasterize_vector_to_bgra(&vector, width, height)
        }
        IconSource::Image(ImageSource::Vector(vector)) => {
            rasterize_vector_to_bgra(vector, width, height)
        }
        IconSource::Image(ImageSource::Raster(bitmap)) => {
            raster_bitmap_to_bgra(bitmap, width, height, premultiply)
        }
    }
}

fn icon_source_to_hicon(icon: &IconSource, width: u32, height: u32) -> Option<HICON> {
    let system_fg = if elwindui_core::theme::platform_prefers_dark().unwrap_or(true) {
        Color::rgb(240, 240, 240)
    } else {
        Color::rgb(32, 32, 32)
    };
    let bgra = icon_source_to_bgra(icon, width, height, system_fg, false)?;
    create_hicon_from_bgra(&bgra, width, height)
}

fn icon_source_to_hbitmap(icon: &IconSource, width: u32, height: u32) -> Option<HBITMAP> {
    let system_fg = if elwindui_core::theme::platform_prefers_dark().unwrap_or(false) {
        Color::rgb(240, 240, 240)
    } else {
        Color::rgb(32, 32, 32)
    };
    let bgra = icon_source_to_bgra(icon, width, height, system_fg, true)?;
    create_hbitmap_from_bgra(&bgra, width, height)
}

fn rasterize_vector_to_bgra(
    vector: &elwindui_core::graphics::VectorImage,
    width: u32,
    height: u32,
) -> Option<Vec<u8>> {
    let device = CanvasDevice::GetSharedDevice().ok()?;
    let creator: ICanvasResourceCreator = device.cast().ok()?;
    let target = crate::render::rasterize_vector_image_to_canvas_bitmap(
        &creator,
        vector,
        width as f32,
        height as f32,
    )
    .ok()?;
    let bytes = target.GetPixelBytes().ok()?;
    // Win2D `CanvasRenderTarget` uses B8G8R8A8_UNORM (BGRA8) directly.
    if bytes.len() == (width * height * 4) as usize {
        Some(bytes.to_vec())
    } else {
        None
    }
}

fn raster_bitmap_to_bgra(
    bitmap: &elwindui_core::graphics::BitmapImage,
    width: u32,
    height: u32,
    premultiply: bool,
) -> Option<Vec<u8>> {
    match bitmap.data() {
        ImageData::Rgba8 {
            width: src_w,
            height: src_h,
            stride,
            pixels,
            alpha,
        } => {
            if *src_w == 0 || *src_h == 0 || *stride < *src_w * 4 {
                return None;
            }
            let mut out = vec![0u8; (width * height * 4) as usize];
            for y in 0..height {
                let sy = ((y as u64 * *src_h as u64) / height as u64) as usize;
                for x in 0..width {
                    let sx = ((x as u64 * *src_w as u64) / width as u64) as usize;
                    let src_idx = sy * (*stride as usize) + sx * 4;
                    if src_idx + 4 > pixels.len() {
                        return None;
                    }
                    let mut r = pixels[src_idx];
                    let mut g = pixels[src_idx + 1];
                    let mut b = pixels[src_idx + 2];
                    let a = if *alpha == AlphaMode::Opaque {
                        255
                    } else {
                        pixels[src_idx + 3]
                    };
                    if premultiply && *alpha == AlphaMode::Straight {
                        let a16 = u16::from(a);
                        r = ((u16::from(r) * a16 + 127) / 255) as u8;
                        g = ((u16::from(g) * a16 + 127) / 255) as u8;
                        b = ((u16::from(b) * a16 + 127) / 255) as u8;
                    }
                    let dst_idx = ((y * width + x) * 4) as usize;
                    out[dst_idx] = b;
                    out[dst_idx + 1] = g;
                    out[dst_idx + 2] = r;
                    out[dst_idx + 3] = a;
                }
            }
            Some(out)
        }
        ImageData::Encoded { .. } | ImageData::Backend(..) => {
            let device = CanvasDevice::GetSharedDevice().ok()?;
            let creator: ICanvasResourceCreator = device.cast().ok()?;
            let canvas_bitmap = crate::render::win2d_bitmap(&creator, bitmap).ok()?;
            let bytes = canvas_bitmap.GetPixelBytes().ok()?;
            let size = canvas_bitmap.SizeInPixels().ok()?;
            if size.Width == 0 || size.Height == 0 {
                return None;
            }
            let src_w = size.Width;
            let src_h = size.Height;
            let mut out = vec![0u8; (width * height * 4) as usize];
            for y in 0..height {
                let sy = ((y as u64 * src_h as u64) / height as u64) as usize;
                for x in 0..width {
                    let sx = ((x as u64 * src_w as u64) / width as u64) as usize;
                    let src_idx = (sy * src_w as usize + sx) * 4;
                    if src_idx + 4 > bytes.len() {
                        return None;
                    }
                    let dst_idx = ((y * width + x) * 4) as usize;
                    out[dst_idx..dst_idx + 4].copy_from_slice(&bytes[src_idx..src_idx + 4]);
                }
            }
            Some(out)
        }
    }
}

fn create_hbitmap_from_bgra(bgra: &[u8], width: u32, height: u32) -> Option<HBITMAP> {
    if bgra.len() != (width * height * 4) as usize {
        return None;
    }
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32), // top-down 32bpp DIB (required for ARGB menu bitmaps)
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let hdc = GetDC(None);
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok();
        let _ = ReleaseDC(None, hdc);
        let bmp = bmp?;
        if bits.is_null() {
            let _ = DeleteObject(bmp.into());
            return None;
        }
        std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bgra.len());
        Some(bmp)
    }
}

fn create_default_hicon(width: u32, height: u32) -> Option<HICON> {
    unsafe {
        if let Ok(shared) = LoadIconW(None, IDI_APPLICATION) {
            if let Ok(owned) = CopyIcon(shared) {
                return Some(owned);
            }
        }
    }
    let mut bgra = vec![0u8; (width * height * 4) as usize];
    for px in bgra.chunks_exact_mut(4) {
        px[0] = 220;
        px[1] = 220;
        px[2] = 220;
        px[3] = 255;
    }
    create_hicon_from_bgra(&bgra, width, height)
}

fn create_hicon_from_bgra(bgra: &[u8], width: u32, height: u32) -> Option<HICON> {
    let color_bmp = create_hbitmap_from_bgra(bgra, width, height)?;
    unsafe {
        let mask_bmp = CreateBitmap(width as i32, height as i32, 1, 1, None);
        let icon_info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        let hicon = CreateIconIndirect(&icon_info).ok();
        let _ = DeleteObject(color_bmp.into());
        let _ = DeleteObject(mask_bmp.into());
        hicon
    }
}

/// RAII guard ensuring the native `HMENU` and every item `HBITMAP` are released in safe order
/// (`DestroyMenu` before `DeleteObject`) on selection, cancellation, and error paths.
struct NativeMenuCleanup {
    hmenu: HMENU,
    bitmaps: Vec<HBITMAP>,
}

impl Drop for NativeMenuCleanup {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.hmenu);
            for bmp in self.bitmaps.drain(..) {
                if !bmp.0.is_null() {
                    let _ = DeleteObject(bmp.into());
                }
            }
        }
    }
}

pub(crate) struct InnerTrayIcon {
    owner: Weak<dyn TrayIconExt>,
    retention_id: Cell<Option<u64>>,
    state: Rc<TraySharedState>,
}

impl InnerTrayIcon {
    pub(crate) fn new(owner: Weak<dyn TrayIconExt>) -> Self {
        let uid = NEXT_TRAY_UID.with(|next| {
            let id = next.get();
            next.set(id.wrapping_add(1));
            id
        });
        Self {
            owner,
            retention_id: Cell::new(None),
            state: Rc::new(TraySharedState {
                hwnd: Cell::new(HWND::default()),
                uid,
                visible: Cell::new(false),
                added_to_shell: Cell::new(false),
                closed: Cell::new(false),
                hicon: Cell::new(HICON::default()),
                icon: RefCell::new(None),
                tooltip: RefCell::new(None),
                click_cb: RefCell::new(None),
                toggle_tracker: Rc::new(TrayToggleTracker::default()),
            }),
        }
    }

    fn ensure_hwnd(&self) {
        if !self.state.hwnd.get().0.is_null() {
            return;
        }
        ensure_tray_window_class();
        let hinstance = unsafe { GetModuleHandleW(None) }.unwrap_or_default();
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("ElwinduiTrayMessageWindow"),
                w!("ElwinduiTrayMessageWindow"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinstance.into()),
                None,
            )
        };
        if let Ok(hwnd) = hwnd {
            let key = hwnd.0 as isize;
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, key);
            }
            TRAY_DISPATCH.with(|map| {
                map.borrow_mut().insert(key, Rc::downgrade(&self.state));
            });
            self.state.hwnd.set(hwnd);
        }
    }

    pub(crate) fn show(&self) {
        if self.state.closed.get() {
            return;
        }
        if self.retention_id.get().is_none() {
            if let Some(owner) = self.owner.upgrade() {
                let id = crate::app::retain_tray_icon(owner);
                self.retention_id.set(Some(id));
            }
        }
        self.ensure_hwnd();
        self.state.visible.set(true);
        if self.state.hicon.get().0.is_null() && self.state.icon.borrow().is_some() {
            self.state.rebuild_hicon();
        }
        self.state.sync_shell_icon();
    }

    pub(crate) fn hide(&self) {
        self.state.visible.set(false);
        self.state.remove_from_shell();
    }

    pub(crate) fn close(&self) {
        self.state.closed.set(true);
        self.hide();
        *self.state.click_cb.borrow_mut() = None;
        let old_icon = self.state.hicon.replace(HICON::default());
        if !old_icon.0.is_null() {
            unsafe {
                let _ = DestroyIcon(old_icon);
            }
        }
        let hwnd = self.state.hwnd.replace(HWND::default());
        if !hwnd.0.is_null() {
            let key = hwnd.0 as isize;
            TRAY_DISPATCH.with(|map| {
                map.borrow_mut().remove(&key);
            });
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
        if let Some(id) = self.retention_id.take() {
            crate::app::release_tray_icon(id);
        }
    }

    pub(crate) fn dispose(&self) {
        self.close();
    }

    pub(crate) fn set_icon(&self, icon: Option<IconSource>) {
        *self.state.icon.borrow_mut() = icon;
        self.state.rebuild_hicon();
        self.state.sync_shell_icon();
    }

    pub(crate) fn set_tooltip(&self, tooltip: Option<&str>) {
        *self.state.tooltip.borrow_mut() = tooltip.map(str::to_string);
        self.state.sync_shell_icon();
    }

    pub(crate) fn set_on_click_event(&self, callback: Option<Box<dyn Fn(TrayClickEvent)>>) {
        *self.state.click_cb.borrow_mut() = callback.map(Rc::from);
    }

    pub(crate) fn show_native_menu(&self, menu: &InnerMenu, anchor: &PopupAnchor) {
        let hwnd = self.state.hwnd.get();
        if hwnd.0.is_null() {
            return;
        }
        let items = menu.items_snapshot();
        let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
            return;
        };
        let mut cleanup = NativeMenuCleanup {
            hmenu,
            bitmaps: Vec::new(),
        };

        let dpi = unsafe { GetDpiForWindow(hwnd) };
        let dpi = if dpi > 0 { dpi } else { 96 };
        let icon_w = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, dpi) }.max(16) as u32;
        let icon_h = unsafe { GetSystemMetricsForDpi(SM_CYSMICON, dpi) }.max(16) as u32;

        for (index, item) in items.iter().enumerate() {
            let label = match item.shortcut() {
                Some(shortcut) if !shortcut.is_empty() => format!("{}\t{}", item.text(), shortcut),
                _ => item.text(),
            };
            let mut text_wide: Vec<u16> = label.encode_utf16().chain(Some(0)).collect();
            let mut mask = MIIM_ID | MIIM_FTYPE | MIIM_STATE | MIIM_STRING;
            let state = if item.enabled() {
                MFS_ENABLED
            } else {
                MFS_DISABLED | MFS_GRAYED
            };
            let hbmp = item
                .icon()
                .and_then(|src| icon_source_to_hbitmap(&src, icon_w, icon_h));
            let hbmp_item = if let Some(bmp) = hbmp {
                mask |= MIIM_BITMAP;
                cleanup.bitmaps.push(bmp);
                bmp
            } else {
                HBITMAP::default()
            };
            let mii = MENUITEMINFOW {
                cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
                fMask: mask,
                fType: MFT_STRING,
                fState: state,
                wID: (index + 1) as u32,
                dwTypeData: PWSTR(text_wide.as_mut_ptr()),
                hbmpItem: hbmp_item,
                ..Default::default()
            };
            let _ = unsafe { InsertMenuItemW(cleanup.hmenu, index as u32, true, &mii) };
        }

        let scale = self.state.dpi_scale();
        let (x, y, tpm_flags, exclude_rect) = match anchor {
            PopupAnchor::Rect(r)
                if r.x.is_finite()
                    && r.y.is_finite()
                    && r.width.is_finite()
                    && r.height.is_finite() =>
            {
                let left = (r.x as f64 * scale).round() as i32;
                let top = (r.y as f64 * scale).round() as i32;
                let right = ((r.x + r.width.max(1.0)) as f64 * scale).round() as i32;
                let bottom = ((r.y + r.height.max(1.0)) as f64 * scale).round() as i32;
                let (anchor_y, align) = if top <= 64 {
                    (bottom, TPM_LEFTALIGN | TPM_TOPALIGN)
                } else {
                    (top, TPM_LEFTALIGN | TPM_BOTTOMALIGN)
                };
                (
                    left,
                    anchor_y,
                    align | TPM_RETURNCMD | TPM_NONOTIFY,
                    Some(RECT {
                        left,
                        top,
                        right,
                        bottom,
                    }),
                )
            }
            PopupAnchor::Point(p) if p.x.is_finite() && p.y.is_finite() => (
                (p.x as f64 * scale).round() as i32,
                (p.y as f64 * scale).round() as i32,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_NONOTIFY,
                None,
            ),
            _ => {
                let mut cursor = POINT::default();
                let _ = unsafe { GetCursorPos(&mut cursor) };
                (
                    cursor.x,
                    cursor.y,
                    TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_NONOTIFY,
                    None,
                )
            }
        };
        let tpm_params = exclude_rect.map(|rcExclude| TPMPARAMS {
            cbSize: std::mem::size_of::<TPMPARAMS>() as u32,
            rcExclude,
        });
        let tpm_ptr = tpm_params.as_ref().map(|p| p as *const TPMPARAMS);

        let cmd = unsafe {
            let _ = SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenuEx(cleanup.hmenu, tpm_flags.0, x, y, hwnd, tpm_ptr);
            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            cmd
        };
        // Release `HMENU` and all item `HBITMAP`s before invoking `on_select` so a handler calling
        // `application::exit()` or nested dialogs never leaks GDI handles.
        drop(cleanup);

        if cmd.0 > 0 {
            let idx = (cmd.0 - 1) as usize;
            if let Some(item) = items.get(idx) {
                item.select();
            }
        }
    }

    pub(crate) fn popup_host(&self) -> Rc<dyn PopupHost> {
        let state_for_rect = Rc::clone(&self.state);
        Rc::new(WinUI3TrayPopupHost::new(
            self.state.dpi_scale(),
            Rc::new(move || state_for_rect.physical_icon_rect()),
            Rc::clone(&self.state.toggle_tracker),
        ))
    }
}

impl Drop for InnerTrayIcon {
    fn drop(&mut self) {
        self.dispose();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use elwindui_core::graphics::{AlphaMode, BitmapImage};

    #[test]
    fn rebuild_hicon_preserves_previous_icon_and_installs_default_on_initial_invalid() {
        let tray = elwindui_core::ui::TrayIcon::new();
        let inner = InnerTrayIcon::new(Rc::downgrade(&tray) as Weak<dyn TrayIconExt>);

        // 1. Initial invalid image installs usable default HICON (non-null) instead of empty.
        let bad = BitmapImage::from_encoded(vec![0xDE, 0xAD, 0xBE, 0xEF]);
        inner.set_icon(Some(IconSource::Image(ImageSource::Raster(bad.clone()))));
        assert!(
            !inner.state.hicon.get().0.is_null(),
            "initial invalid image must fall back to a usable default HICON"
        );

        // 2. Valid raster icon replaces the default HICON cleanly.
        let rgba = vec![255u8; 16 * 16 * 4];
        let good = BitmapImage::from_rgba8(16, 16, 16 * 4, rgba, AlphaMode::Premultiplied)
            .expect("valid rgba8");
        inner.set_icon(Some(IconSource::Image(ImageSource::Raster(good))));
        let valid_handle = inner.state.hicon.get();
        assert!(!valid_handle.0.is_null());

        // 3. Subsequent invalid image preserves the previous valid HICON (for NIM_MODIFY /
        //    hide->show / TaskbarCreated re-registration).
        inner.set_icon(Some(IconSource::Image(ImageSource::Raster(bad))));
        assert_eq!(
            inner.state.hicon.get(),
            valid_handle,
            "invalid update must preserve the previous valid HICON"
        );
        assert!(
            inner.state.notify_icon_data().uFlags.0 & NIF_ICON.0 != 0,
            "preserved HICON must still include NIF_ICON for re-registration"
        );

        // 4. Explicit `None` clears the icon handle distinctly from conversion failure.
        inner.set_icon(None);
        assert!(inner.state.hicon.get().0.is_null());
    }
}
