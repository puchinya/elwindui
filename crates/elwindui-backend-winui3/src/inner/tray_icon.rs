//! Win32 `Shell_NotifyIconW` implementation behind `elwindui::ui::TrayIcon`.
//!
//! Uses a dedicated hidden Win32 helper window on the UI thread to receive tray icon callback
//! messages and `TaskbarCreated` notifications, Win32 `TrackPopupMenuEx` for native tray context
//! menus (works with zero visible XAML windows), and [`WinUI3TrayPopupHost`] for arbitrary
//! declarative `popup: view! { .. }` and custom-rendered menus.

use crate::bindings::Microsoft::Graphics::Canvas::{CanvasDevice, ICanvasResourceCreator};
use crate::bindings::Microsoft::UI::Windowing::{DisplayArea, DisplayAreaFallback};
use crate::inner::menu::InnerMenu;
use crate::inner::tray_popup::{TrayToggleSuppressor, WinUI3TrayPopupHost};
use elwindui_core::base::{Point, Rect};
use elwindui_core::graphics::{Color, IconSource, ImageData, ImageSource};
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
    DeleteObject, GetDC, ReleaseDC,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    NOTIFYICON_VERSION_4, NOTIFYICONDATAW, NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, GWLP_USERDATA, GetCursorPos, GetDpiForWindow,
    GetSystemMetricsForDpi, GetWindowLongPtrW, HICON, ICONINFO, MF_DISABLED, MF_ENABLED, MF_GRAYED,
    MF_STRING, PostMessageW, RegisterClassW, RegisterWindowMessageW, SM_CXSMICON, SM_CYSMICON,
    SetForegroundWindow, SetWindowLongPtrW, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY,
    TPM_RETURNCMD, TrackPopupMenuEx, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CONTEXTMENU,
    WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSW,
};
use windows::core::{Interface, PCWSTR, w};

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
    suppressor: Rc<TrayToggleSuppressor>,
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
        data.uFlags |= NIF_MESSAGE | NIF_TIP;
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
        let old = self.hicon.replace(HICON::default());
        if !old.0.is_null() {
            unsafe {
                let _ = DestroyIcon(old);
            }
        }
        let icon = self.icon.borrow().clone();
        let Some(icon) = icon else {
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
        if let Some(hicon) = icon_source_to_hicon(&icon, width, height) {
            self.hicon.set(hicon);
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

    fn dispatch_click(&self, kind: TrayClickKind) {
        if kind == TrayClickKind::Primary && self.suppressor.take_if_recent() {
            return;
        }
        let cb = self.click_cb.borrow().clone();
        if let Some(cb) = cb {
            let (anchor, work_area) = self.anchor_and_work_area();
            cb(TrayClickEvent {
                kind,
                anchor,
                work_area,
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
                WM_LBUTTONUP | NIN_SELECT | NIN_KEYSELECT => {
                    state.dispatch_click(TrayClickKind::Primary);
                    return LRESULT(0);
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    state.dispatch_click(TrayClickKind::Secondary);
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

fn icon_source_to_hicon(icon: &IconSource, width: u32, height: u32) -> Option<HICON> {
    let bgra = match icon {
        IconSource::System(system_icon) => {
            let fg = Color::rgb(240, 240, 240);
            let vec_source = elwindui_core::graphics::__system_icon_vector(*system_icon, fg.into());
            let ImageSource::Vector(vector) = vec_source else {
                return None;
            };
            rasterize_vector_to_bgra(&vector, width, height)?
        }
        IconSource::Image(ImageSource::Vector(vector)) => {
            rasterize_vector_to_bgra(vector, width, height)?
        }
        IconSource::Image(ImageSource::Raster(bitmap)) => {
            raster_bitmap_to_bgra(bitmap, width, height)?
        }
    };
    create_hicon_from_bgra(&bgra, width, height)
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
) -> Option<Vec<u8>> {
    match bitmap.data() {
        ImageData::Rgba8 {
            width: src_w,
            height: src_h,
            stride,
            pixels,
            ..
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
                    let dst_idx = ((y * width + x) * 4) as usize;
                    out[dst_idx] = pixels[src_idx + 2];
                    out[dst_idx + 1] = pixels[src_idx + 1];
                    out[dst_idx + 2] = pixels[src_idx];
                    out[dst_idx + 3] = pixels[src_idx + 3];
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

fn create_hicon_from_bgra(bgra: &[u8], width: u32, height: u32) -> Option<HICON> {
    if bgra.len() != (width * height * 4) as usize {
        return None;
    }
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32), // top-down DIB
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
        let color_bmp = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok();
        let _ = ReleaseDC(None, hdc);
        let color_bmp = color_bmp?;
        if bits.is_null() {
            let _ = DeleteObject(color_bmp.into());
            return None;
        }
        std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bgra.len());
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
                suppressor: Rc::new(TrayToggleSuppressor::default()),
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

    pub(crate) fn show_native_menu(&self, menu: &InnerMenu) {
        let hwnd = self.state.hwnd.get();
        if hwnd.0.is_null() {
            return;
        }
        let items = menu.items_snapshot();
        let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
            return;
        };
        for (index, item) in items.iter().enumerate() {
            let mut flags = MF_STRING;
            if item.enabled() {
                flags |= MF_ENABLED;
            } else {
                flags |= MF_DISABLED | MF_GRAYED;
            }
            let text_wide: Vec<u16> = item.text().encode_utf16().chain(Some(0)).collect();
            let _ = unsafe {
                AppendMenuW(
                    hmenu,
                    flags,
                    index + 1,
                    PCWSTR::from_raw(text_wide.as_ptr()),
                )
            };
        }

        let mut cursor = POINT::default();
        let _ = unsafe { GetCursorPos(&mut cursor) };
        let cmd = unsafe {
            let _ = SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenuEx(
                hmenu,
                (TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_NONOTIFY).0,
                cursor.x,
                cursor.y,
                hwnd,
                None,
            );
            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(hmenu);
            cmd
        };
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
            Rc::clone(&self.state.suppressor),
        ))
    }
}

impl Drop for InnerTrayIcon {
    fn drop(&mut self) {
        self.dispose();
    }
}
