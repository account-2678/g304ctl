//! 原生 Win32 图形界面（只用 user32 / gdi32 / shell32，无第三方库）。
//! 功能：电量、当前 DPI、五档 DPI 读写、点击档位直接切换、DPI 键切换实时同步、
//! 关闭窗口最小化到系统托盘（右键菜单）、电量低于 10% 发 Windows 系统通知。

use crate::hidpp::{DpiChange, Mouse, PollState, SlotSwitch, Status, DPI_SLOTS};
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

type Handle = *mut c_void;
type Hwnd = Handle;
type Hdc = Handle;
type Hbrush = Handle;
type Hfont = Handle;
type Hinstance = Handle;
type Hicon = Handle;
type Hcursor = Handle;
type Hmenu = Handle;
type Hresult = isize;
type Wndproc = unsafe extern "system" fn(Hwnd, u32, usize, isize) -> Hresult;

// ---- 消息与样式常量 ----
const WM_NULL: u32 = 0x0000;
const WM_DESTROY: u32 = 0x0002;
const WM_CLOSE: u32 = 0x0010;
const WM_PAINT: u32 = 0x000F;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_CTLCOLORSTATIC: u32 = 0x0138;
const WM_CTLCOLOREDIT: u32 = 0x0133;
const WM_CTLCOLORBTN: u32 = 0x0135;
const WM_SETFONT: u32 = 0x0030;
const WM_COMMAND: u32 = 0x0111;
const BM_GETCHECK: u32 = 0x00F0;
const BM_SETCHECK: u32 = 0x00F1;
const BST_UNCHECKED: usize = 0;
const BST_CHECKED: usize = 1;
const WM_CONTEXTMENU: u32 = 0x007B;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_RBUTTONUP: u32 = 0x0205;
const EM_SETLIMITTEXT: u32 = 0x00C5;

const WM_APP_LOADED: u32 = 0x8000 + 1;
const WM_APP_WRITE_DONE: u32 = 0x8000 + 2;
const WM_APP_TRAY: u32 = 0x8000 + 3;
const WM_APP_POLL: u32 = 0x8000 + 4;
const WM_APP_SLOT_DONE: u32 = 0x8000 + 5;

const WS_OVERLAPPED: u32 = 0x0000_0000;
const WS_CAPTION: u32 = 0x00C0_0000;
const WS_SYSMENU: u32 = 0x0008_0000;
const WS_MINIMIZEBOX: u32 = 0x0002_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_TABSTOP: u32 = 0x0001_0000;
const WS_EX_CLIENTEDGE: u32 = 0x0000_0200;
const WS_EX_CONTROLPARENT: u32 = 0x0001_0000;

const SS_LEFT: u32 = 0x0000;
const SS_RIGHT: u32 = 0x0002;
const SS_CENTERIMAGE: u32 = 0x0200;
const ES_CENTER: u32 = 0x0001;
const ES_AUTOHSCROLL: u32 = 0x0080;
const ES_NUMBER: u32 = 0x2000;
const BS_DEFPUSHBUTTON: u32 = 0x0001;
const BS_PUSHBUTTON: u32 = 0x0000;
const BS_AUTOCHECKBOX: u32 = 0x0003;

const CS_HREDRAW: u32 = 0x0002;
const CS_VREDRAW: u32 = 0x0001;
const SW_HIDE: i32 = 0;
const SW_RESTORE: i32 = 9;
const GWLP_USERDATA: i32 = -21;
const IDI_APPLICATION: usize = 32512;
const IDC_ARROW: usize = 32512;
const APP_ICON_ID: usize = 1; // exe 内嵌的图标组资源 ID（见 build.rs）
const IMAGE_ICON: u32 = 1;
const LR_SHARED: u32 = 0x8000;
const SM_CXICON: i32 = 11;
const SM_CYICON: i32 = 12;
const SM_CXSMICON: i32 = 49;
const SM_CYSMICON: i32 = 50;
const WM_SETICON: u32 = 0x0080;
const ICON_SMALL: usize = 0;
const ICON_BIG: usize = 1;
const LOGPIXELSX: i32 = 88;
const OPAQUE: i32 = 2;
const PS_SOLID: i32 = 0;
const NULL_PEN: i32 = 8;

const ID_WRITE: usize = 101;
const ID_REFRESH: usize = 102;
const ID_AUTOSTART: usize = 103;
const ID_SLOT_BASE: usize = 110; // 110..114 = 第 1..5 档“切换”按钮
const ID_TRAY_SHOW: usize = 201;
const ID_TRAY_REFRESH: usize = 202;
const ID_TRAY_EXIT: usize = 203;

// ---- 托盘常量 ----
const NIM_ADD: u32 = 0x0;
const NIM_MODIFY: u32 = 0x1;
const NIM_DELETE: u32 = 0x2;
const NIF_MESSAGE: u32 = 0x1;
const NIF_ICON: u32 = 0x2;
const NIF_TIP: u32 = 0x4;
const NIF_INFO: u32 = 0x10;
const NIIF_WARNING: u32 = 0x2;
const TRAY_ID: u32 = 1;
const MF_STRING: u32 = 0x0;
const MF_GRAYED: u32 = 0x1;
const MF_DISABLED: u32 = 0x2;
const MF_SEPARATOR: u32 = 0x800;
const TPM_RIGHTBUTTON: u32 = 0x0002;
const TPM_RIGHTALIGN: u32 = 0x0008;
const TPM_BOTTOMALIGN: u32 = 0x0020;

// ---- 行为参数 ----
const LOW_BATTERY_PERCENT: u8 = 10; // 电量低于 10% 发系统通知（G304 以 5% 为步进，实际在 5% 时触发）
const POLL_INTERVAL_MS: u64 = 600; // 实时同步间隔
const THREAD_STACK: usize = 256 * 1024; // 后台线程栈（默认 1MB，这里用不到那么大）

// 所有 HID 访问串行化：轮询线程与写入/切换线程各自持有设备句柄，避免请求互相串包
static HID_LOCK: Mutex<()> = Mutex::new(());
static MONITOR_STOP: AtomicBool = AtomicBool::new(false);

// ---- Win32 结构体 ----
#[repr(C)]
struct WndClassExW {
    cb_size: u32,
    style: u32,
    lpfn_wnd_proc: Option<Wndproc>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: Hinstance,
    h_icon: Hicon,
    h_cursor: Hcursor,
    hbr_background: Hbrush,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
    h_icon_sm: Hicon,
}

#[repr(C)]
struct Msg {
    hwnd: Hwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    pt_x: i32,
    pt_y: i32,
    lprivate: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct PaintStruct {
    hdc: Hdc,
    f_erase: i32,
    rc_paint: Rect,
    f_restore: i32,
    f_inc_update: i32,
    rgb_reserved: [u8; 32],
}

/// shellapi.h 的 NOTIFYICONDATAW（Vista+ 布局，x64 下为 976 字节）。
#[repr(C)]
struct NotifyIconDataW {
    cb_size: u32,
    hwnd: Hwnd,
    u_id: u32,
    u_flags: u32,
    u_callback_message: u32,
    h_icon: Hicon,
    sz_tip: [u16; 128],
    dw_state: u32,
    dw_state_mask: u32,
    sz_info: [u16; 256],
    u_version: u32,
    sz_info_title: [u16; 64],
    dw_info_flags: u32,
    guid_item: [u8; 16],
    h_balloon_icon: Hicon,
}

#[cfg(target_pointer_width = "64")]
const _: [(); 976] = [(); size_of::<NotifyIconDataW>()];

#[link(name = "user32")]
extern "system" {
    fn RegisterClassExW(wc: *const WndClassExW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: Hwnd,
        menu: Hmenu,
        instance: Hinstance,
        param: *mut c_void,
    ) -> Hwnd;
    fn DefWindowProcW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> Hresult;
    fn ShowWindow(hwnd: Hwnd, cmd: i32) -> i32;
    fn UpdateWindow(hwnd: Hwnd) -> i32;
    fn DestroyWindow(hwnd: Hwnd) -> i32;
    fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> Hresult;
    fn IsDialogMessageW(hwnd: Hwnd, msg: *mut Msg) -> i32;
    fn PostQuitMessage(code: i32);
    fn PostMessageW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> i32;
    fn SendMessageW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> Hresult;
    fn SetWindowTextW(hwnd: Hwnd, text: *const u16) -> i32;
    fn GetWindowTextW(hwnd: Hwnd, buf: *mut u16, max: i32) -> i32;
    fn GetWindowTextLengthW(hwnd: Hwnd) -> i32;
    fn SetFocus(hwnd: Hwnd) -> Hwnd;
    fn EnableWindow(hwnd: Hwnd, enable: i32) -> i32;
    fn InvalidateRect(hwnd: Hwnd, rect: *const Rect, erase: i32) -> i32;
    fn BeginPaint(hwnd: Hwnd, ps: *mut PaintStruct) -> Hdc;
    fn EndPaint(hwnd: Hwnd, ps: *const PaintStruct) -> i32;
    fn GetClientRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
    fn FillRect(hdc: Hdc, rect: *const Rect, brush: Hbrush) -> i32;
    fn SetProcessDPIAware() -> i32;
    fn LoadIconW(instance: Hinstance, name: *const u16) -> Hicon;
    fn LoadCursorW(instance: Hinstance, name: *const u16) -> Hcursor;
    fn LoadImageW(instance: Hinstance, name: *const u16, ty: u32, cx: i32, cy: i32, flags: u32) -> Handle;
    fn GetSystemMetrics(index: i32) -> i32;
    fn SetWindowLongPtrW(hwnd: Hwnd, index: i32, value: isize) -> isize;
    fn GetWindowLongPtrW(hwnd: Hwnd, index: i32) -> isize;
    fn AdjustWindowRectEx(rect: *mut Rect, style: u32, menu: i32, ex_style: u32) -> i32;
    fn SetForegroundWindow(hwnd: Hwnd) -> i32;
    fn GetCursorPos(pt: *mut Point) -> i32;
    fn CreatePopupMenu() -> Hmenu;
    fn AppendMenuW(menu: Hmenu, flags: u32, id: usize, text: *const u16) -> i32;
    fn TrackPopupMenuEx(menu: Hmenu, flags: u32, x: i32, y: i32, hwnd: Hwnd, params: *mut c_void) -> i32;
    fn DestroyMenu(menu: Hmenu) -> i32;
    fn RegisterWindowMessageW(name: *const u16) -> u32;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strikeout: u32,
        charset: u32,
        out_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch: u32,
        face: *const u16,
    ) -> Hfont;
    fn DeleteObject(obj: Handle) -> i32;
    fn CreateSolidBrush(color: u32) -> Hbrush;
    fn CreatePen(style: i32, width: i32, color: u32) -> Handle;
    fn SelectObject(hdc: Hdc, obj: Handle) -> Handle;
    fn SetBkMode(hdc: Hdc, mode: i32) -> i32;
    fn SetBkColor(hdc: Hdc, color: u32) -> u32;
    fn SetTextColor(hdc: Hdc, color: u32) -> u32;
    fn GetDeviceCaps(hdc: Hdc, index: i32) -> i32;
    fn GetDC(hwnd: Hwnd) -> Hdc;
    fn ReleaseDC(hwnd: Hwnd, hdc: Hdc) -> i32;
    fn RoundRect(hdc: Hdc, left: i32, top: i32, right: i32, bottom: i32, w: i32, h: i32) -> i32;
    fn MoveToEx(hdc: Hdc, x: i32, y: i32, pt: *mut c_void) -> i32;
    fn LineTo(hdc: Hdc, x: i32, y: i32) -> i32;
    fn GetStockObject(index: i32) -> Handle;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Hinstance;
    fn GetCurrentProcess() -> Handle;
    fn SetProcessWorkingSetSize(process: Handle, min: usize, max: usize) -> i32;
    fn LoadLibraryW(name: *const u16) -> Handle;
    fn GetProcAddress(module: Handle, name: *const u8) -> *mut c_void;
}

#[link(name = "shell32")]
extern "system" {
    fn Shell_NotifyIconW(msg: u32, data: *const NotifyIconDataW) -> i32;
}

// ---- 小工具 ----
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}

fn sc(v: i32, dpi: i32) -> i32 {
    (v * dpi + 48) / 96
}

fn lock_hid() -> MutexGuard<'static, ()> {
    HID_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn spawn_thread<F: FnOnce() + Send + 'static>(f: F) {
    let _ = std::thread::Builder::new().stack_size(THREAD_STACK).spawn(f);
}

/// 从 exe 内嵌资源加载应用图标（任务栏/窗口用大图标，托盘用小图标）；
/// 万一资源缺失则退回系统默认图标。
unsafe fn load_app_icon(hinstance: Hinstance, cx_metric: i32, cy_metric: i32) -> Hicon {
    let cx = GetSystemMetrics(cx_metric);
    let cy = GetSystemMetrics(cy_metric);
    let h = LoadImageW(hinstance, APP_ICON_ID as *const u16, IMAGE_ICON, cx, cy, LR_SHARED);
    if !h.is_null() {
        return h;
    }
    let h = LoadImageW(hinstance, APP_ICON_ID as *const u16, IMAGE_ICON, cx, cy, 0);
    if !h.is_null() {
        return h;
    }
    LoadIconW(null_mut(), IDI_APPLICATION as *const u16)
}

/// 隐藏到托盘后收回工作集：物理内存立刻归还给系统，重新打开窗口时按需换回。
unsafe fn trim_working_set() {
    SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
}

/// 界面只有数字输入框，不需要输入法：禁用本进程的 IME/TSF，
/// 避免系统把输入法（如搜狗拼音）的动态库注入进来，能省下几十 MB 内存。
unsafe fn disable_ime() {
    let m = LoadLibraryW(wide("imm32.dll").as_ptr());
    if m.is_null() {
        return;
    }
    let p = GetProcAddress(m, b"ImmDisableIME\0".as_ptr());
    if !p.is_null() {
        let f: unsafe extern "system" fn(u32) -> i32 = std::mem::transmute(p);
        f(0xFFFF_FFFF); // 对本进程所有线程生效
    }
}

/// 让单个输入框彻底脱离输入法上下文（双保险）。
unsafe fn detach_ime(hwnd: Hwnd) {
    let m = LoadLibraryW(wide("imm32.dll").as_ptr());
    if m.is_null() {
        return;
    }
    let p = GetProcAddress(m, b"ImmAssociateContext\0".as_ptr());
    if !p.is_null() {
        let f: unsafe extern "system" fn(Hwnd, Handle) -> Handle = std::mem::transmute(p);
        f(hwnd, null_mut());
    }
}

unsafe fn set_text(h: Hwnd, s: &str) {
    let w = wide(s);
    SetWindowTextW(h, w.as_ptr());
}

unsafe fn get_text(h: Hwnd) -> String {
    let n = GetWindowTextLengthW(h);
    if n <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (n + 1) as usize];
    let got = GetWindowTextW(h, buf.as_mut_ptr(), n + 1);
    String::from_utf16_lossy(&buf[..got.max(0) as usize])
}

unsafe fn make_font(dpi: i32, pt: i32, weight: i32) -> Hfont {
    let face = wide("Microsoft YaHei UI");
    let height = -(pt * dpi / 72);
    CreateFontW(
        height,
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        1, // DEFAULT_CHARSET
        0, // OUT_DEFAULT_PRECIS
        0, // CLIP_DEFAULT_PRECIS
        5, // CLEARTYPE_QUALITY
        0, // DEFAULT_PITCH
        face.as_ptr(),
    )
}

unsafe fn child(
    parent: Hwnd,
    dpi: i32,
    class: &str,
    text: &str,
    style: u32,
    ex_style: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: usize,
    font: Hfont,
) -> Hwnd {
    let cls = wide(class);
    let txt = wide(text);
    let hwnd = CreateWindowExW(
        ex_style,
        cls.as_ptr(),
        txt.as_ptr(),
        WS_CHILD | WS_VISIBLE | style,
        sc(x, dpi),
        sc(y, dpi),
        sc(w, dpi),
        sc(h, dpi),
        parent,
        id as Hmenu,
        GetModuleHandleW(null()),
        null_mut(),
    );
    if !font.is_null() {
        SendMessageW(hwnd, WM_SETFONT, font as usize, 1);
    }
    hwnd
}

fn copy_wide(src: &str, dst: &mut [u16]) {
    let w: Vec<u16> = src.encode_utf16().take(dst.len().saturating_sub(1)).collect();
    for (i, c) in w.iter().enumerate() {
        dst[i] = *c;
    }
    if w.len() < dst.len() {
        dst[w.len()] = 0;
    }
}

/// 托盘气泡提醒（仅当 WinRT Toast 发送失败时的降级方案）。
unsafe fn show_balloon(hwnd: Hwnd, title: &str, body: &str) {
    let mut nid: NotifyIconDataW = zeroed();
    nid.cb_size = size_of::<NotifyIconDataW>() as u32;
    nid.hwnd = hwnd;
    nid.u_id = TRAY_ID;
    nid.u_flags = NIF_INFO;
    nid.dw_info_flags = NIIF_WARNING;
    copy_wide(title, &mut nid.sz_info_title);
    copy_wide(body, &mut nid.sz_info);
    Shell_NotifyIconW(NIM_MODIFY, &nid);
}

// ---- 界面状态 ----
struct App {
    hwnd: Hwnd,
    dpi: i32,
    busy: bool,
    // 设备状态
    battery: Option<u8>,
    charging: bool,
    battery_voltage_mv: Option<u16>,
    dpi_current: u16,
    active_slot: Option<u8>,
    onboard_mode: Option<u8>,
    slots: [u16; DPI_SLOTS],
    slots_ok: bool,
    range: (u16, u16, u16),
    low_notified: bool,
    need_reload: bool,
    // 界面状态
    status_kind: u8, // 0 普通 1 成功 2 错误
    cur_slot_highlight: bool,
    // 托盘
    tray_added: bool,
    tray_icon: Hicon,
    taskbar_msg: u32,
    // 字体与画刷
    f_title: Hfont,
    f_huge: Hfont,
    f_big: Hfont,
    f_body: Hfont,
    f_small: Hfont,
    f_edit: Hfont,
    br_white: Hbrush,
    // 控件
    c_device: Hwnd,
    c_transport: Hwnd,
    c_batt_cap: Hwnd,
    c_batt_pct: Hwnd,
    c_batt_note: Hwnd,
    c_cur_cap: Hwnd,
    c_cur_dpi: Hwnd,
    c_cur_slot: Hwnd,
    c_range: Hwnd,
    c_slots_cap: Hwnd,
    c_slots_hint: Hwnd,
    c_row_labels: [Hwnd; DPI_SLOTS],
    c_edits: [Hwnd; DPI_SLOTS],
    c_slot_btns: [Hwnd; DPI_SLOTS],
    c_write: Hwnd,
    c_refresh: Hwnd,
    c_autostart: Hwnd,
    c_status: Hwnd,
}

impl App {
    unsafe fn new(hwnd: Hwnd, dpi: i32, tray_icon: Hicon, taskbar_msg: u32) -> App {
        App {
            hwnd,
            dpi,
            busy: false,
            battery: None,
            charging: false,
            battery_voltage_mv: None,
            dpi_current: 0,
            active_slot: None,
            onboard_mode: None,
            slots: [0; DPI_SLOTS],
            slots_ok: false,
            range: (0, 0, 0),
            low_notified: false,
            need_reload: false,
            status_kind: 0,
            cur_slot_highlight: false,
            tray_added: false,
            tray_icon,
            taskbar_msg,
            f_title: make_font(dpi, 11, 700),
            f_huge: make_font(dpi, 24, 700),
            f_big: make_font(dpi, 20, 700),
            f_body: make_font(dpi, 10, 400),
            f_small: make_font(dpi, 9, 400),
            f_edit: make_font(dpi, 11, 400),
            br_white: CreateSolidBrush(rgb(255, 255, 255)),
            c_device: null_mut(),
            c_transport: null_mut(),
            c_batt_cap: null_mut(),
            c_batt_pct: null_mut(),
            c_batt_note: null_mut(),
            c_cur_cap: null_mut(),
            c_cur_dpi: null_mut(),
            c_cur_slot: null_mut(),
            c_range: null_mut(),
            c_slots_cap: null_mut(),
            c_slots_hint: null_mut(),
            c_row_labels: [null_mut(); DPI_SLOTS],
            c_edits: [null_mut(); DPI_SLOTS],
            c_slot_btns: [null_mut(); DPI_SLOTS],
            c_write: null_mut(),
            c_refresh: null_mut(),
            c_autostart: null_mut(),
            c_status: null_mut(),
        }
    }

    unsafe fn create_controls(&mut self) {
        let p = self.hwnd;
        let d = self.dpi;
        // 顶部：设备名与连接方式
        self.c_device = child(p, d, "STATIC", "正在读取设备…", SS_LEFT | SS_CENTERIMAGE, 0, 20, 10, 440, 26, 0, self.f_title);
        self.c_transport = child(p, d, "STATIC", "", SS_LEFT, 0, 20, 36, 440, 36, 0, self.f_small);
        // 电量
        self.c_batt_cap = child(p, d, "STATIC", "电量", SS_LEFT | SS_CENTERIMAGE, 0, 20, 88, 100, 18, 0, self.f_small);
        self.c_batt_pct = child(p, d, "STATIC", "…", SS_LEFT | SS_CENTERIMAGE, 0, 20, 104, 108, 40, 0, self.f_huge);
        self.c_batt_note = child(p, d, "STATIC", "", SS_LEFT | SS_CENTERIMAGE, 0, 132, 140, 320, 18, 0, self.f_small);
        // 当前 DPI
        self.c_cur_cap = child(p, d, "STATIC", "当前 DPI", SS_LEFT | SS_CENTERIMAGE, 0, 20, 176, 100, 18, 0, self.f_small);
        self.c_cur_dpi = child(p, d, "STATIC", "…", SS_LEFT | SS_CENTERIMAGE, 0, 20, 192, 108, 38, 0, self.f_big);
        self.c_cur_slot = child(p, d, "STATIC", "", SS_LEFT | SS_CENTERIMAGE, 0, 132, 202, 150, 22, 0, self.f_body);
        self.c_range = child(p, d, "STATIC", "", SS_RIGHT | SS_CENTERIMAGE, 0, 290, 202, 170, 22, 0, self.f_small);
        // 档位标题
        self.c_slots_cap = child(p, d, "STATIC", "DPI 档位（写入后保存在鼠标板载内存）", SS_LEFT | SS_CENTERIMAGE, 0, 20, 248, 270, 20, 0, self.f_small);
        self.c_slots_hint = child(p, d, "STATIC", "留空或 0 = 关闭该档", SS_RIGHT | SS_CENTERIMAGE, 0, 300, 248, 160, 20, 0, self.f_small);
        // 5 行：标签 + 输入框 + “切换 / ● 当前 / 已关闭”按钮
        let y0 = 274;
        let row_h = 36;
        for i in 0..DPI_SLOTS {
            let y = y0 + row_h * i as i32;
            self.c_row_labels[i] = child(p, d, "STATIC", &format!("第 {} 档", i + 1), SS_LEFT | SS_CENTERIMAGE, 0, 20, y + 2, 60, 24, 0, self.f_body);
            self.c_edits[i] = child(
                p,
                d,
                "EDIT",
                "",
                WS_TABSTOP | ES_NUMBER | ES_CENTER | ES_AUTOHSCROLL,
                WS_EX_CLIENTEDGE,
                86,
                y,
                120,
                28,
                0,
                self.f_edit,
            );
            SendMessageW(self.c_edits[i], EM_SETLIMITTEXT, 5, 0);
            detach_ime(self.c_edits[i]);
            self.c_slot_btns[i] = child(
                p,
                d,
                "BUTTON",
                "切换",
                WS_TABSTOP | BS_PUSHBUTTON,
                0,
                218,
                y + 1,
                110,
                26,
                ID_SLOT_BASE + i,
                self.f_body,
            );
            EnableWindow(self.c_slot_btns[i], 0);
        }
        // 按钮与状态栏
        let by = y0 + row_h * DPI_SLOTS as i32 + 12; // 458
        self.c_write = child(p, d, "BUTTON", "写入到鼠标", WS_TABSTOP | BS_DEFPUSHBUTTON, 0, 20, by, 132, 34, ID_WRITE, self.f_body);
        self.c_refresh = child(p, d, "BUTTON", "刷新", WS_TABSTOP | BS_PUSHBUTTON, 0, 164, by, 92, 34, ID_REFRESH, self.f_body);
        self.c_autostart = child(
            p,
            d,
            "BUTTON",
            "开机自启（静默到托盘）",
            WS_TABSTOP | BS_AUTOCHECKBOX,
            0,
            272,
            by + 4,
            188,
            26,
            ID_AUTOSTART,
            self.f_small,
        );
        self.c_status = child(p, d, "STATIC", "正在读取鼠标状态…", SS_LEFT, 0, 20, by + 44, 440, 40, 0, self.f_small);
        // 初始化开机自启勾选状态（若程序被移动过，顺手把启动项路径更新为当前 exe）
        crate::autostart::sync_path_if_enabled();
        if crate::autostart::is_enabled() {
            SendMessageW(self.c_autostart, BM_SETCHECK, BST_CHECKED, 0);
        }
        SetFocus(self.c_edits[0]);
    }

    unsafe fn set_status(&mut self, text: &str, kind: u8) {
        self.status_kind = kind;
        set_text(self.c_status, text);
        InvalidateRect(self.c_status, null(), 1);
    }

    /// 根据 busy / 档位状态统一刷新按钮可用性。
    unsafe fn update_enabled(&self) {
        let idle = !self.busy;
        EnableWindow(self.c_write, if idle { 1 } else { 0 });
        EnableWindow(self.c_refresh, if idle { 1 } else { 0 });
        for i in 0..DPI_SLOTS {
            let usable = idle && self.slots_ok && self.slots[i] != 0 && self.active_slot != Some(i as u8);
            EnableWindow(self.c_slot_btns[i], if usable { 1 } else { 0 });
        }
    }

    /// 档位按钮文案：当前档 → “● 当前”，关闭档 → “已关闭”，其余 → “切换”。
    unsafe fn update_slot_buttons(&self) {
        for i in 0..DPI_SLOTS {
            let text = if !self.slots_ok {
                "切换"
            } else if self.slots[i] == 0 {
                "已关闭"
            } else if self.active_slot == Some(i as u8) {
                "● 当前"
            } else {
                "切换"
            };
            set_text(self.c_slot_btns[i], text);
        }
        self.update_enabled();
    }

    fn battery_note_text(&self) -> String {
        if self.battery.is_some() && self.charging {
            "充电中".to_string()
        } else if let Some(mv) = self.battery_voltage_mv {
            format!("电池电压 {mv} mV")
        } else if self.battery.is_some() {
            "电池供电".to_string()
        } else {
            String::new()
        }
    }

    unsafe fn refresh_battery_texts(&self) {
        match self.battery {
            Some(p) => set_text(self.c_batt_pct, &format!("{p}%")),
            None => set_text(self.c_batt_pct, "—"),
        }
        set_text(self.c_batt_note, &self.battery_note_text());
    }

    unsafe fn refresh_cur_slot_text(&self) {
        let note = match (self.onboard_mode, self.active_slot) {
            (Some(1), Some(i)) => format!("当前处于第 {} 档", i + 1),
            (Some(2), _) => "板载模式未启用".to_string(),
            _ => String::new(),
        };
        set_text(self.c_cur_slot, &note);
    }

    // ---------- 托盘 ----------
    fn tip_text(&self) -> String {
        let mut s = String::from("G304 控制台");
        if let Some(p) = self.battery {
            s.push_str(&format!(" · 电量 {p}%"));
            if self.charging {
                s.push_str("（充电中）");
            }
        }
        if self.dpi_current != 0 {
            s.push_str(&format!(" · {} DPI", self.dpi_current));
            if let Some(i) = self.active_slot {
                s.push_str(&format!("（第 {} 档）", i + 1));
            }
        }
        s
    }

    unsafe fn tray_add(&mut self) {
        if self.tray_added {
            return;
        }
        let mut nid: NotifyIconDataW = zeroed();
        nid.cb_size = size_of::<NotifyIconDataW>() as u32;
        nid.hwnd = self.hwnd;
        nid.u_id = TRAY_ID;
        nid.u_flags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.u_callback_message = WM_APP_TRAY;
        nid.h_icon = self.tray_icon;
        copy_wide(&self.tip_text(), &mut nid.sz_tip);
        if Shell_NotifyIconW(NIM_ADD, &nid) != 0 {
            self.tray_added = true;
        }
    }

    unsafe fn tray_remove(&mut self) {
        if !self.tray_added {
            return;
        }
        let mut nid: NotifyIconDataW = zeroed();
        nid.cb_size = size_of::<NotifyIconDataW>() as u32;
        nid.hwnd = self.hwnd;
        nid.u_id = TRAY_ID;
        Shell_NotifyIconW(NIM_DELETE, &nid);
        self.tray_added = false;
    }

    unsafe fn update_tray_tip(&mut self) {
        if !self.tray_added {
            return;
        }
        let mut nid: NotifyIconDataW = zeroed();
        nid.cb_size = size_of::<NotifyIconDataW>() as u32;
        nid.hwnd = self.hwnd;
        nid.u_id = TRAY_ID;
        nid.u_flags = NIF_TIP;
        copy_wide(&self.tip_text(), &mut nid.sz_tip);
        Shell_NotifyIconW(NIM_MODIFY, &nid);
    }

    unsafe fn show_main(&mut self) {
        ShowWindow(self.hwnd, SW_RESTORE);
        SetForegroundWindow(self.hwnd);
        InvalidateRect(self.hwnd, null(), 1);
    }

    unsafe fn hide_to_tray(&mut self) {
        ShowWindow(self.hwnd, SW_HIDE);
        trim_working_set();
    }

    unsafe fn exit_app(&mut self) {
        self.tray_remove();
        DestroyWindow(self.hwnd);
    }

    unsafe fn show_tray_menu(&mut self) {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let info = wide(&self.tip_text());
        let show_txt = wide("显示主界面");
        let refresh_txt = wide("刷新状态");
        let exit_txt = wide("退出");
        // 顶部一行状态摘要（不可点击）
        AppendMenuW(menu, MF_STRING | MF_DISABLED | MF_GRAYED, 0, info.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, ID_TRAY_SHOW, show_txt.as_ptr());
        AppendMenuW(menu, MF_STRING, ID_TRAY_REFRESH, refresh_txt.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, ID_TRAY_EXIT, exit_txt.as_ptr());
        let mut pt = Point::default();
        GetCursorPos(&mut pt);
        // 托盘菜单标准流程：先置前台，弹出后补一条 WM_NULL，否则点击别处菜单不会消失
        SetForegroundWindow(self.hwnd);
        TrackPopupMenuEx(
            menu,
            TPM_RIGHTBUTTON | TPM_RIGHTALIGN | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            self.hwnd,
            null_mut(),
        );
        PostMessageW(self.hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
    }

    // ---------- 开机自启 ----------
    /// 勾选/取消“开机自启（静默到托盘）”：写入或删除 HKCU 的 Run 启动项。
    unsafe fn on_toggle_autostart(&mut self) {
        let checked = SendMessageW(self.c_autostart, BM_GETCHECK, 0, 0) == BST_CHECKED as isize;
        let res = if checked {
            crate::autostart::enable()
        } else {
            crate::autostart::disable()
        };
        match res {
            Ok(()) => {
                if checked {
                    self.set_status("已开启开机自启：开机后会静默启动到托盘，在后台监控鼠标电量", 1);
                } else {
                    self.set_status("已关闭开机自启", 0);
                }
            }
            Err(e) => {
                // 写注册表失败：把勾选框恢复原状，避免界面与实际状态不一致
                let revert = if checked { BST_UNCHECKED } else { BST_CHECKED };
                SendMessageW(self.c_autostart, BM_SETCHECK, revert, 0);
                self.set_status(&format!("设置开机自启失败：{}", e.replace('\n', " ")), 2);
            }
        }
    }

    // ---------- 低电量通知 ----------
    unsafe fn check_low_battery(&mut self) {
        let low = matches!(self.battery, Some(p) if p < LOW_BATTERY_PERCENT) && !self.charging;
        if low && !self.low_notified {
            self.low_notified = true;
            let p = self.battery.unwrap_or(0);
            let title = "G304 鼠标电量低".to_string();
            let body = format!("电量仅剩 {p}%，请及时更换电池。");
            let hwnd_addr = self.hwnd as isize;
            spawn_thread(move || {
                if crate::notify::show_toast(&title, &body).is_err() {
                    // WinRT 通知失败时退回托盘气泡
                    unsafe { show_balloon(hwnd_addr as Hwnd, &title, &body) };
                }
            });
        } else if !low {
            self.low_notified = false;
        }
    }

    // ---------- 后台操作 ----------
    /// 后台线程读取完整状态（HID 访问可能耗时，不阻塞界面）。
    unsafe fn start_load(&mut self) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.update_enabled();
        self.set_status("正在读取鼠标状态…", 0);
        let hwnd_addr = self.hwnd as isize;
        spawn_thread(move || {
            let res: Result<(Status, String), String> = (|| {
                let _g = lock_hid();
                let m = Mouse::open()?;
                let st = m.read_status()?;
                Ok((st, m.transport_label()))
            })();
            unsafe {
                PostMessageW(
                    hwnd_addr as Hwnd,
                    WM_APP_LOADED,
                    0,
                    Box::into_raw(Box::new(res)) as isize,
                );
            }
        });
    }

    /// 读取输入框并后台写入板载内存。
    unsafe fn start_write(&mut self) {
        if self.busy {
            return;
        }
        let mut values = [0u16; DPI_SLOTS];
        for i in 0..DPI_SLOTS {
            let raw = get_text(self.c_edits[i]);
            let t = raw.trim();
            if t.is_empty() {
                values[i] = 0;
                continue;
            }
            let v: u32 = match t.parse() {
                Ok(v) => v,
                Err(_) => {
                    self.set_status(&format!("第 {} 档“{}”不是有效数字", i + 1, t), 2);
                    SetFocus(self.c_edits[i]);
                    return;
                }
            };
            if v > 65535 {
                self.set_status(&format!("第 {} 档数值过大（最大 65535）", i + 1), 2);
                SetFocus(self.c_edits[i]);
                return;
            }
            values[i] = v as u16;
        }
        if values.iter().all(|&v| v == 0) {
            self.set_status("请至少填写一个 DPI 档位（留空或 0 表示关闭该档）", 2);
            return;
        }
        self.busy = true;
        self.update_enabled();
        self.set_status("正在写入板载内存…", 0);
        let hwnd_addr = self.hwnd as isize;
        spawn_thread(move || {
            let res: Result<DpiChange, String> = (|| {
                let _g = lock_hid();
                let m = Mouse::open()?;
                m.set_dpi_slots(values)
            })();
            unsafe {
                PostMessageW(
                    hwnd_addr as Hwnd,
                    WM_APP_WRITE_DONE,
                    0,
                    Box::into_raw(Box::new(res)) as isize,
                );
            }
        });
    }

    /// 点击某个档位的“切换”按钮：后台把鼠标当前 DPI 直接切到该档。
    unsafe fn start_switch_slot(&mut self, i: usize) {
        if self.busy || i >= DPI_SLOTS || !self.slots_ok || self.slots[i] == 0 || self.active_slot == Some(i as u8) {
            return;
        }
        self.busy = true;
        self.update_enabled();
        self.set_status(&format!("正在切换到第 {} 档（{} DPI）…", i + 1, self.slots[i]), 0);
        let hwnd_addr = self.hwnd as isize;
        spawn_thread(move || {
            let res: Result<SlotSwitch, String> = (|| {
                let _g = lock_hid();
                let m = Mouse::open()?;
                m.set_active_slot(i as u8)
            })();
            unsafe {
                PostMessageW(
                    hwnd_addr as Hwnd,
                    WM_APP_SLOT_DONE,
                    i,
                    Box::into_raw(Box::new(res)) as isize,
                );
            }
        });
    }

    // ---------- 结果处理（UI 线程） ----------
    unsafe fn on_loaded(&mut self, res: Result<(Status, String), String>) {
        self.busy = false;
        match res {
            Ok((st, transport)) => {
                self.need_reload = false;
                self.battery = st.battery_percent;
                self.charging = st.charging;
                self.battery_voltage_mv = st.battery_voltage_mv;
                self.dpi_current = st.dpi_current;
                self.onboard_mode = st.onboard_mode;
                self.active_slot = if st.onboard_mode == Some(1) { st.active_slot } else { None };
                self.slots = st.slots;
                self.slots_ok = st.slots_ok;
                if st.dpi_min != 0 {
                    self.range = (st.dpi_min, st.dpi_max, st.dpi_step);
                }
                set_text(self.c_device, &st.name);
                set_text(self.c_transport, &transport);
                self.refresh_battery_texts();
                set_text(self.c_cur_dpi, &st.dpi_current.to_string());
                self.cur_slot_highlight = self.active_slot.is_some();
                self.refresh_cur_slot_text();
                let (lo, hi, step) = self.range;
                if hi != 0 {
                    set_text(
                        self.c_range,
                        &format!("支持 {lo}–{hi} · 步进 {}", if step > 0 { step } else { 1 }),
                    );
                }
                for i in 0..DPI_SLOTS {
                    let txt = if st.slots_ok && self.slots[i] != 0 {
                        self.slots[i].to_string()
                    } else {
                        String::new()
                    };
                    set_text(self.c_edits[i], &txt);
                }
                self.update_slot_buttons();
                if !st.slots_ok {
                    self.set_status("无法读取板载 DPI 档位（运行 g304ctl diag 可查看原始数据）", 2);
                } else if st.slots_from_rom {
                    self.set_status("用户配置 CRC 无效，当前显示的是出厂配置", 0);
                } else {
                    self.set_status("就绪", 0);
                }
                self.update_tray_tip();
                self.check_low_battery();
            }
            Err(e) => {
                self.need_reload = true; // 首次读取失败（例如鼠标正在休眠）：轮询恢复后自动重读完整状态
                self.battery = None;
                self.charging = false;
                self.battery_voltage_mv = None;
                self.active_slot = None;
                self.onboard_mode = None;
                self.slots = [0; DPI_SLOTS];
                self.slots_ok = false;
                self.cur_slot_highlight = false;
                let no_receiver = e.contains("没有发现任何 Logitech HID 设备");
                if no_receiver {
                    set_text(self.c_device, "未发现 Logitech 接收器");
                    set_text(self.c_transport, "请确认接收器已插入 USB 口，或鼠标已用数据线直连；插入后点“刷新”。");
                } else {
                    // 最常见的原因：鼠标正在休眠。不报死错，等它醒来后自动重读
                    set_text(self.c_device, "等待鼠标响应…");
                    set_text(self.c_transport, "鼠标可能正在休眠：移动或点击一下鼠标即可，程序会自动重试，也可以点“刷新”。");
                }
                set_text(self.c_batt_pct, "—");
                set_text(self.c_batt_note, "");
                set_text(self.c_cur_dpi, "—");
                set_text(self.c_cur_slot, "");
                set_text(self.c_range, "");
                for i in 0..DPI_SLOTS {
                    set_text(self.c_edits[i], "");
                }
                self.update_slot_buttons();
                if no_receiver {
                    self.set_status(&e.replace('\n', " "), 2);
                } else {
                    self.set_status("鼠标暂时没有响应，正在自动重试…", 0);
                }
                self.update_tray_tip();
            }
        }
        self.update_enabled();
        InvalidateRect(self.hwnd, null(), 1);
    }

    unsafe fn on_written(&mut self, res: Result<DpiChange, String>) {
        self.busy = false;
        match res {
            Ok(ch) => {
                self.slots = ch.new_slots;
                self.slots_ok = true;
                self.onboard_mode = Some(1);
                self.dpi_current = ch.current_dpi;
                self.active_slot = Some(ch.active_index);
                for i in 0..DPI_SLOTS {
                    let txt = if self.slots[i] != 0 {
                        self.slots[i].to_string()
                    } else {
                        String::new()
                    };
                    set_text(self.c_edits[i], &txt);
                }
                set_text(self.c_cur_dpi, &ch.current_dpi.to_string());
                self.cur_slot_highlight = true;
                self.refresh_cur_slot_text();
                self.update_slot_buttons();
                let mut msg = String::from("已写入板载内存并通过回读校验 ✓");
                if ch.mode_switched {
                    msg.push_str("（已切换到板载模式）");
                }
                if ch.from_rom {
                    msg.push_str("（已基于出厂配置重建）");
                }
                if !ch.current_matches {
                    msg.push_str("；新 DPI 按一下 DPI 键后生效");
                }
                self.set_status(&msg, 1);
                self.update_tray_tip();
                self.check_low_battery();
                InvalidateRect(self.hwnd, null(), 1);
            }
            Err(e) => self.set_status(&e.replace('\n', " "), 2),
        }
        self.update_enabled();
    }

    unsafe fn on_slot_done(&mut self, res: Result<SlotSwitch, String>) {
        self.busy = false;
        match res {
            Ok(sw) => {
                self.active_slot = Some(sw.index);
                self.dpi_current = sw.current_dpi;
                self.onboard_mode = Some(1);
                set_text(self.c_cur_dpi, &sw.current_dpi.to_string());
                self.cur_slot_highlight = true;
                self.refresh_cur_slot_text();
                self.set_status(
                    &format!("已切换到第 {} 档（{} DPI）", sw.index + 1, sw.current_dpi),
                    1,
                );
                InvalidateRect(self.hwnd, null(), 1);
            }
            Err(e) => self.set_status(&e.replace('\n', " "), 2),
        }
        self.update_slot_buttons();
        self.update_tray_tip();
    }

    /// 轮询线程推送的实时状态：只更新会随鼠标按键变化的显示，不覆盖用户正在编辑的输入框。
    unsafe fn on_poll(&mut self, st: PollState) {
        let mut changed = false;
        if st.battery_percent != self.battery || st.charging != self.charging {
            self.battery = st.battery_percent;
            self.charging = st.charging;
            self.refresh_battery_texts();
            changed = true;
        }
        let new_active = if st.onboard_mode == Some(1) { st.active_slot } else { None };
        let mode_changed = st.onboard_mode != self.onboard_mode;
        if st.dpi_current != self.dpi_current || new_active != self.active_slot || mode_changed {
            self.dpi_current = st.dpi_current;
            self.active_slot = new_active;
            self.onboard_mode = st.onboard_mode;
            set_text(self.c_cur_dpi, &st.dpi_current.to_string());
            self.cur_slot_highlight = new_active.is_some();
            self.refresh_cur_slot_text();
            self.update_slot_buttons();
            if !self.busy {
                // 鼠标上的 DPI 键被按下（或其它程序切换了档位）：给出同步反馈
                let msg = match (st.onboard_mode, new_active) {
                    (Some(1), Some(i)) => format!("已同步：当前处于第 {} 档（{} DPI）", i + 1, st.dpi_current),
                    _ => format!("已同步：当前 DPI {}", st.dpi_current),
                };
                self.set_status(&msg, 0);
            }
            InvalidateRect(self.c_cur_slot, null(), 1);
            InvalidateRect(self.hwnd, null(), 1);
            changed = true;
        }
        if changed {
            self.update_tray_tip();
        }
        // 启动时如果鼠标在休眠导致完整读取失败，一旦轮询能读到数据就自动补读档位
        if self.need_reload && !self.busy {
            self.need_reload = false;
            self.start_load();
        }
        self.check_low_battery();
    }

    unsafe fn on_ctlcolor(&self, hdc: Hdc, hwnd: Hwnd) -> Hresult {
        SetBkMode(hdc, OPAQUE);
        SetBkColor(hdc, rgb(255, 255, 255));
        let color = if hwnd == self.c_status {
            match self.status_kind {
                1 => rgb(22, 140, 70),
                2 => rgb(200, 40, 40),
                _ => rgb(110, 110, 110),
            }
        } else if self.c_row_labels.contains(&hwnd)
            || hwnd == self.c_device
            || hwnd == self.c_batt_pct
            || hwnd == self.c_cur_dpi
        {
            rgb(30, 30, 30)
        } else if hwnd == self.c_cur_slot && self.cur_slot_highlight {
            rgb(0, 110, 210)
        } else {
            rgb(110, 110, 110)
        };
        SetTextColor(hdc, color);
        self.br_white as Hresult
    }

    unsafe fn on_paint(&self) {
        let mut ps: PaintStruct = zeroed();
        let hdc = BeginPaint(self.hwnd, &mut ps);

        // 三条分隔线
        let pen = CreatePen(PS_SOLID, 1, rgb(229, 231, 235));
        let old_pen = SelectObject(hdc, pen);
        for y in [78, 166, 238] {
            MoveToEx(hdc, sc(20, self.dpi), sc(y, self.dpi), null_mut());
            LineTo(hdc, sc(460, self.dpi), sc(y, self.dpi));
        }
        SelectObject(hdc, old_pen);
        DeleteObject(pen);

        // 电量条
        let (x, y, w, h) = (sc(132, self.dpi), sc(110, self.dpi), sc(290, self.dpi), sc(24, self.dpi));
        let track = CreateSolidBrush(rgb(230, 233, 238));
        let old_brush = SelectObject(hdc, track);
        let old_pen = SelectObject(hdc, GetStockObject(NULL_PEN));
        RoundRect(hdc, x, y, x + w, y + h, sc(12, self.dpi), sc(12, self.dpi));
        if let Some(p) = self.battery {
            let pad = sc(3, self.dpi);
            let inner = (w - pad * 2) * p as i32 / 100;
            if inner > 4 {
                let fill = if self.charging {
                    rgb(0, 122, 204)
                } else if p > 30 {
                    rgb(52, 168, 83)
                } else if p > 15 {
                    rgb(245, 158, 11)
                } else {
                    rgb(220, 38, 38)
                };
                let fb = CreateSolidBrush(fill);
                SelectObject(hdc, fb);
                let r = sc(9, self.dpi).min(inner / 2).max(1);
                RoundRect(hdc, x + pad, y + pad, x + pad + inner, y + h - pad, r, r);
                SelectObject(hdc, old_brush);
                DeleteObject(fb);
            }
        }
        SelectObject(hdc, old_pen);
        SelectObject(hdc, old_brush);
        DeleteObject(track);

        EndPaint(self.hwnd, &ps);
    }
}

/// 实时同步线程：常驻后台，每 600ms 轻量轮询一次当前 DPI 档位/电量；
/// 鼠标上的 DPI 键被按下或电量变化时，把新状态推给界面线程。
fn spawn_monitor(hwnd: Hwnd) {
    let hwnd_addr = hwnd as isize;
    spawn_thread(move || {
        let hwnd = hwnd_addr as Hwnd;
        let mut mouse: Option<Mouse> = None;
        let mut last: Option<PollState> = None;
        let mut fails = 0u32;
        while !MONITOR_STOP.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(POLL_INTERVAL_MS));
            if MONITOR_STOP.load(Ordering::Relaxed) {
                break;
            }
            let mut open_failed = false;
            let state: Option<PollState> = {
                let _g = lock_hid();
                if mouse.is_none() {
                    match Mouse::open() {
                        Ok(m) => {
                            mouse = Some(m);
                            fails = 0;
                        }
                        Err(_) => open_failed = true,
                    }
                }
                match mouse.as_ref() {
                    Some(m) => match m.poll_state() {
                        Ok(s) => {
                            fails = 0;
                            Some(s)
                        }
                        Err(_) => {
                            // 鼠标休眠或暂时无响应：连续失败几次后丢弃句柄，等它醒来重新枚举
                            fails += 1;
                            if fails >= 4 {
                                mouse = None;
                                fails = 0;
                            }
                            None
                        }
                    },
                    None => None,
                }
            };
            if open_failed {
                // 没找到鼠标：退避 3 秒再试，避免频繁枚举 HID 占用锁
                for _ in 0..6 {
                    if MONITOR_STOP.load(Ordering::Relaxed) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(500));
                }
                continue;
            }
            match state {
                Some(s) => {
                    if last.as_ref() != Some(&s) {
                        last = Some(s.clone());
                        unsafe {
                            PostMessageW(hwnd, WM_APP_POLL, 0, Box::into_raw(Box::new(s)) as isize);
                        }
                    }
                }
                None => {
                    // 恢复后即使状态与休眠前相同也推送一次，让界面重新同步
                    last = None;
                }
            }
        }
    });
}

unsafe extern "system" fn wnd_proc(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> Hresult {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let app = &mut *ptr;

    // 资源管理器重启后托盘图标会消失：收到 TaskbarCreated 广播时重新添加
    if app.taskbar_msg != 0 && msg == app.taskbar_msg {
        app.tray_added = false;
        app.tray_add();
        app.update_tray_tip();
        return 0;
    }

    match msg {
        WM_COMMAND => {
            let id = wparam & 0xFFFF;
            match id {
                ID_WRITE | 1 => app.start_write(), // 1 = IDOK（回车触发默认按钮）
                ID_REFRESH | ID_TRAY_REFRESH => app.start_load(),
                ID_AUTOSTART => app.on_toggle_autostart(),
                ID_TRAY_SHOW => app.show_main(),
                ID_TRAY_EXIT => app.exit_app(),
                n if n >= ID_SLOT_BASE && n < ID_SLOT_BASE + DPI_SLOTS => app.start_switch_slot(n - ID_SLOT_BASE),
                _ => {}
            }
            0
        }
        WM_APP_LOADED => {
            let res = *Box::from_raw(lparam as *mut Result<(Status, String), String>);
            app.on_loaded(res);
            0
        }
        WM_APP_WRITE_DONE => {
            let res = *Box::from_raw(lparam as *mut Result<DpiChange, String>);
            app.on_written(res);
            0
        }
        WM_APP_SLOT_DONE => {
            let res = *Box::from_raw(lparam as *mut Result<SlotSwitch, String>);
            app.on_slot_done(res);
            0
        }
        WM_APP_POLL => {
            let st = *Box::from_raw(lparam as *mut PollState);
            app.on_poll(st);
            0
        }
        WM_APP_TRAY => {
            let ev = (lparam & 0xFFFF) as u32;
            match ev {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => app.show_main(),
                WM_RBUTTONUP | WM_CONTEXTMENU => app.show_tray_menu(),
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            // 点关闭按钮不退出，最小化到托盘继续在后台同步电量与 DPI
            app.hide_to_tray();
            0
        }
        WM_PAINT => {
            app.on_paint();
            0
        }
        WM_ERASEBKGND => {
            let mut rc: Rect = zeroed();
            GetClientRect(hwnd, &mut rc);
            FillRect(wparam as Hdc, &rc, app.br_white);
            1
        }
        WM_CTLCOLORSTATIC => app.on_ctlcolor(wparam as Hdc, lparam as Hwnd),
        WM_CTLCOLORBTN => {
            // 让复选框背景与白色窗口融为一体（普通按钮仍交给系统默认绘制）
            if lparam as Hwnd == app.c_autostart {
                let hdc = wparam as Hdc;
                SetBkMode(hdc, OPAQUE);
                SetBkColor(hdc, rgb(255, 255, 255));
                SetTextColor(hdc, rgb(60, 60, 60));
                app.br_white as Hresult
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_CTLCOLOREDIT => {
            let hdc = wparam as Hdc;
            SetBkColor(hdc, rgb(255, 255, 255));
            SetTextColor(hdc, rgb(30, 30, 30));
            app.br_white as Hresult
        }
        WM_DESTROY => {
            MONITOR_STOP.store(true, Ordering::Relaxed);
            app.tray_remove();
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// 启动图形界面（阻塞直到在托盘菜单里选择“退出”）。
/// `start_hidden = true` 时为静默模式（开机自启）：只创建托盘图标并开始后台轮询，不显示主窗口。
pub fn run(start_hidden: bool) -> Result<(), String> {
    unsafe {
        SetProcessDPIAware();
        disable_ime();
        let dpi = {
            let dc = GetDC(null_mut());
            let d = GetDeviceCaps(dc, LOGPIXELSX);
            ReleaseDC(null_mut(), dc);
            if d >= 96 {
                d
            } else {
                96
            }
        };
        let hinstance = GetModuleHandleW(null());
        let cls_name = wide("G304CtlWindow");
        // 应用图标来自 exe 内嵌资源（assets/g304ctl.ico，由 build.rs 打包）：
        // 大图标用于任务栏/Alt+Tab，小图标用于标题栏与系统托盘
        let app_icon_big = load_app_icon(hinstance, SM_CXICON, SM_CYICON);
        let app_icon_small = load_app_icon(hinstance, SM_CXSMICON, SM_CYSMICON);
        let wc = WndClassExW {
            cb_size: size_of::<WndClassExW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfn_wnd_proc: Some(wnd_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: hinstance,
            h_icon: app_icon_big,
            h_cursor: LoadCursorW(null_mut(), IDC_ARROW as *const u16),
            hbr_background: null_mut(),
            lpsz_menu_name: null(),
            lpsz_class_name: cls_name.as_ptr(),
            h_icon_sm: app_icon_small,
        };
        if RegisterClassExW(&wc) == 0 {
            return Err("RegisterClassExW 失败".into());
        }
        let title = wide("G304 控制台");
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let ex_style = WS_EX_CONTROLPARENT;
        let mut rc = Rect {
            left: 0,
            top: 0,
            right: sc(480, dpi),
            bottom: sc(556, dpi),
        };
        AdjustWindowRectEx(&mut rc, style, 0, ex_style);
        let hwnd = CreateWindowExW(
            ex_style,
            cls_name.as_ptr(),
            title.as_ptr(),
            style,
            0x8000_0000u32 as i32, // CW_USEDEFAULT
            0x8000_0000u32 as i32,
            rc.right - rc.left,
            rc.bottom - rc.top,
            null_mut(),
            null_mut(),
            hinstance,
            null_mut(),
        );
        if hwnd.is_null() {
            return Err("CreateWindowExW 失败".into());
        }
        let taskbar_msg = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        let app = Box::into_raw(Box::new(App::new(hwnd, dpi, app_icon_small, taskbar_msg)));
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, app as isize);
        // 显式设置窗口图标，确保任务栏与 Alt+Tab 使用自定义图标
        SendMessageW(hwnd, WM_SETICON, ICON_BIG, app_icon_big as isize);
        SendMessageW(hwnd, WM_SETICON, ICON_SMALL, app_icon_small as isize);
        (*app).create_controls();
        if !start_hidden {
            ShowWindow(hwnd, SW_RESTORE);
            UpdateWindow(hwnd);
        }
        (*app).tray_add();
        (*app).start_load();
        spawn_monitor(hwnd);

        let mut msg: Msg = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if IsDialogMessageW(hwnd, &mut msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        Ok(())
    }
}
