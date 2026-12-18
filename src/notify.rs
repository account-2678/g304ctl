//! Windows 10/11 系统通知（WinRT Toast），供桌面应用直接调用，不依赖第三方 crate。
//!
//! 做法：
//!   1. 动态加载 combase.dll，解析 RoInitialize / RoGetActivationFactory / RoActivateInstance /
//!      WindowsCreateString / WindowsDeleteString；
//!   2. 在 HKCU\Software\Classes\AppUserModelId\G304Ctl.Desktop 注册本程序的 AUMID
//!      （未打包桌面应用发 Toast 必须有 DisplayName，否则通知不会显示）；
//!   3. 依次激活 Windows.Data.Xml.Dom.XmlDocument（LoadXml）、
//!      Windows.UI.Notifications.ToastNotification（CreateToastNotification）、
//!      Windows.UI.Notifications.ToastNotificationManager（CreateToastNotifierWithId → Show）。
//!
//! 所有 COM/WinRT 接口都按虚表索引直接调用（索引已与 Windows SDK 头文件逐一核对）。

#![allow(non_snake_case)]

use std::ffi::c_void;
use std::mem::transmute_copy;
use std::ptr::null_mut;

type Hresult = i32;
type Hstring = *mut c_void;

// ---- GUID ----
#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const fn guid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> Guid {
    Guid {
        data1: d1,
        data2: d2,
        data3: d3,
        data4: d4,
    }
}

/// IToastNotificationManagerStatics {50AC103F-D235-4598-BBEF-98FE4D1A3AD4}
const IID_TOAST_MANAGER_STATICS: Guid = guid(0x50AC_103F, 0xD235, 0x4598, [0xBB, 0xEF, 0x98, 0xFE, 0x4D, 0x1A, 0x3A, 0xD4]);
/// IToastNotificationFactory {04124B20-82C6-4229-B109-FD9ED4662B53}
const IID_TOAST_FACTORY: Guid = guid(0x0412_4B20, 0x82C6, 0x4229, [0xB1, 0x09, 0xFD, 0x9E, 0xD4, 0x66, 0x2B, 0x53]);
/// IXmlDocumentIO {6CD0E74E-EE65-4489-9EBF-CA43E87BA637}
const IID_XML_DOCUMENT_IO: Guid = guid(0x6CD0_E74E, 0xEE65, 0x4489, [0x9E, 0xBF, 0xCA, 0x43, 0xE8, 0x7B, 0xA6, 0x37]);
/// IXmlDocument {F7F3A506-1E87-42D6-BCFB-B8C809FA5494}
const IID_XML_DOCUMENT: Guid = guid(0xF7F3_A506, 0x1E87, 0x42D6, [0xBC, 0xFB, 0xB8, 0xC8, 0x09, 0xFA, 0x54, 0x94]);

// ---- 应用标识（AUMID） ----
const AUMID: &str = "G304Ctl.Desktop";
const AUMID_KEY: &str = r"Software\Classes\AppUserModelId\G304Ctl.Desktop";
const AUMID_NAME: &str = "G304 控制台";

// ---- Win32 ----
type Handle = *mut c_void;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> Handle;
    fn GetProcAddress(module: Handle, name: *const u8) -> *mut c_void;
    fn GetModuleFileNameW(module: Handle, buf: *mut u16, size: u32) -> u32;
}

#[link(name = "advapi32")]
extern "system" {
    fn RegCreateKeyExW(
        hkey: isize,
        subkey: *const u16,
        reserved: u32,
        class: *mut u16,
        options: u32,
        sam: u32,
        security: *mut c_void,
        result: *mut isize,
        disposition: *mut u32,
    ) -> i32;
    fn RegSetValueExW(hkey: isize, name: *const u16, reserved: u32, ty: u32, data: *const u8, len: u32) -> i32;
    fn RegCloseKey(hkey: isize) -> i32;
}

const HKEY_CURRENT_USER: isize = (0x8000_0001u32 as i32) as isize;
const KEY_WRITE: u32 = 0x20006;
const REG_SZ: u32 = 1;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// ---- combase 入口 ----
type RoInitializeFn = unsafe extern "system" fn(i32) -> Hresult;
type RoUninitializeFn = unsafe extern "system" fn();
type RoGetActivationFactoryFn = unsafe extern "system" fn(Hstring, *const Guid, *mut *mut c_void) -> Hresult;
type RoActivateInstanceFn = unsafe extern "system" fn(Hstring, *mut *mut c_void) -> Hresult;
type WindowsCreateStringFn = unsafe extern "system" fn(*const u16, u32, *mut Hstring) -> Hresult;
type WindowsDeleteStringFn = unsafe extern "system" fn(Hstring) -> Hresult;

struct Combase {
    ro_initialize: RoInitializeFn,
    ro_uninitialize: RoUninitializeFn,
    ro_get_activation_factory: RoGetActivationFactoryFn,
    ro_activate_instance: RoActivateInstanceFn,
    create_string: WindowsCreateStringFn,
    delete_string: WindowsDeleteStringFn,
}

impl Combase {
    unsafe fn load() -> Result<Combase, String> {
        let m = LoadLibraryW(wide("combase.dll").as_ptr());
        if m.is_null() {
            return Err("无法加载 combase.dll".into());
        }
        let sym = |name: &[u8]| -> Result<*mut c_void, String> {
            let p = GetProcAddress(m, name.as_ptr());
            if p.is_null() {
                Err(format!(
                    "combase.dll 缺少函数 {}",
                    String::from_utf8_lossy(&name[..name.len().saturating_sub(1)])
                ))
            } else {
                Ok(p)
            }
        };
        Ok(Combase {
            ro_initialize: transmute_copy(&sym(b"RoInitialize\0")?),
            ro_uninitialize: transmute_copy(&sym(b"RoUninitialize\0")?),
            ro_get_activation_factory: transmute_copy(&sym(b"RoGetActivationFactory\0")?),
            ro_activate_instance: transmute_copy(&sym(b"RoActivateInstance\0")?),
            create_string: transmute_copy(&sym(b"WindowsCreateString\0")?),
            delete_string: transmute_copy(&sym(b"WindowsDeleteString\0")?),
        })
    }

    unsafe fn hstring(&self, s: &str) -> Result<Hstring, String> {
        let w: Vec<u16> = s.encode_utf16().collect();
        let mut h: Hstring = null_mut();
        let hr = (self.create_string)(w.as_ptr(), w.len() as u32, &mut h);
        if hr < 0 {
            return Err(format!("WindowsCreateString 失败（HRESULT 0x{:08X}）", hr as u32));
        }
        Ok(h)
    }
}

// ---- COM 虚表小工具 ----
unsafe fn release(obj: *mut c_void) {
    if !obj.is_null() {
        let vt = *(obj as *const *const *const c_void);
        let f: unsafe extern "system" fn(*mut c_void) -> u32 = transmute_copy(&*vt.add(2));
        f(obj);
    }
}

unsafe fn query_interface(obj: *mut c_void, iid: &Guid, out: *mut *mut c_void) -> Hresult {
    let vt = *(obj as *const *const *const c_void);
    let f: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hresult = transmute_copy(&*vt.add(0));
    f(obj, iid, out)
}

/// 取虚表第 idx 个方法的函数指针（已核对索引：6 = 第一个业务方法，7/8 依次顺延）。
unsafe fn vfunc<F: Copy>(obj: *mut c_void, idx: usize) -> F {
    let vt = *(obj as *const *const *const c_void);
    transmute_copy(&*vt.add(idx))
}

fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

/// 在 HKCU 注册 AUMID（幂等）。未打包的桌面应用如果没有注册 DisplayName，
/// CreateToastNotifierWithId + Show 会返回成功但系统不会显示通知。
unsafe fn register_aumid() {
    let mut hkey: isize = 0;
    let sub = wide(AUMID_KEY);
    let rc = RegCreateKeyExW(
        HKEY_CURRENT_USER,
        sub.as_ptr(),
        0,
        null_mut(),
        0,
        KEY_WRITE,
        null_mut(),
        &mut hkey,
        null_mut(),
    );
    if rc != 0 {
        return;
    }
    let name_key = wide("DisplayName");
    let name_val = wide(AUMID_NAME);
    RegSetValueExW(
        hkey,
        name_key.as_ptr(),
        0,
        REG_SZ,
        name_val.as_ptr() as *const u8,
        (name_val.len() * 2) as u32,
    );
    let mut path = [0u16; 512];
    let n = GetModuleFileNameW(null_mut(), path.as_mut_ptr(), path.len() as u32);
    if n > 0 {
        let mut exe: Vec<u16> = path[..n as usize].to_vec();
        exe.push(0);
        let icon_key = wide("IconUri");
        RegSetValueExW(
            hkey,
            icon_key.as_ptr(),
            0,
            REG_SZ,
            exe.as_ptr() as *const u8,
            (exe.len() * 2) as u32,
        );
    }
    RegCloseKey(hkey);
}

/// 发送一条系统 Toast 通知（Windows 10 1809+ / Windows 11）。
/// 可在任意线程调用；线程内会自动初始化 WinRT。
pub fn show_toast(title: &str, body: &str) -> Result<(), String> {
    unsafe {
        let rt = Combase::load()?;
        // RO_INIT_MULTITHREADED = 1；S_FALSE 或 RPC_E_CHANGED_MODE 都表示已初始化过，可继续
        let hr = (rt.ro_initialize)(1);
        let need_uninit = hr >= 0;
        let res = show_toast_inner(&rt, title, body);
        if need_uninit {
            (rt.ro_uninitialize)();
        }
        res
    }
}

unsafe fn show_toast_inner(rt: &Combase, title: &str, body: &str) -> Result<(), String> {
    let mut doc_io: *mut c_void = null_mut();
    let mut doc: *mut c_void = null_mut();
    let mut factory: *mut c_void = null_mut();
    let mut toast: *mut c_void = null_mut();
    let mut manager: *mut c_void = null_mut();
    let mut notifier: *mut c_void = null_mut();

    let result: Result<(), String> = (|| {
        register_aumid();

        // 1. XmlDocument.LoadXml(toastXml)
        let xml = format!(
            "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>",
            escape_xml(title),
            escape_xml(body)
        );
        let xml_h = rt.hstring(&xml)?;
        let cls_xml = rt.hstring("Windows.Data.Xml.Dom.XmlDocument")?;
        let mut inspect: *mut c_void = null_mut();
        let hr = (rt.ro_activate_instance)(cls_xml, &mut inspect);
        (rt.delete_string)(cls_xml);
        if hr < 0 || inspect.is_null() {
            (rt.delete_string)(xml_h);
            return Err(format!("无法创建 XmlDocument（HRESULT 0x{:08X}）", hr as u32));
        }
        let hr = query_interface(inspect, &IID_XML_DOCUMENT_IO, &mut doc_io);
        let hr_load = if hr >= 0 && !doc_io.is_null() {
            let load_xml: unsafe extern "system" fn(*mut c_void, Hstring) -> Hresult = vfunc(doc_io, 6);
            load_xml(doc_io, xml_h)
        } else {
            hr
        };
        (rt.delete_string)(xml_h);
        let hr_doc = query_interface(inspect, &IID_XML_DOCUMENT, &mut doc);
        release(inspect);
        if hr_load < 0 {
            return Err(format!("通知内容 XML 解析失败（HRESULT 0x{:08X}）", hr_load as u32));
        }
        if hr_doc < 0 {
            return Err(format!("无法获取 IXmlDocument（HRESULT 0x{:08X}）", hr_doc as u32));
        }

        // 2. ToastNotificationFactory.CreateToastNotification(xmlDocument)
        let cls_toast = rt.hstring("Windows.UI.Notifications.ToastNotification")?;
        let hr = (rt.ro_get_activation_factory)(cls_toast, &IID_TOAST_FACTORY, &mut factory);
        (rt.delete_string)(cls_toast);
        if hr < 0 || factory.is_null() {
            return Err(format!("无法创建 Toast 通知对象（HRESULT 0x{:08X}）", hr as u32));
        }
        let create_toast: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> Hresult =
            vfunc(factory, 6);
        let hr = create_toast(factory, doc, &mut toast);
        if hr < 0 || toast.is_null() {
            return Err(format!("CreateToastNotification 失败（HRESULT 0x{:08X}）", hr as u32));
        }

        // 3. ToastNotificationManager.CreateToastNotifierWithId(AUMID)
        let cls_mgr = rt.hstring("Windows.UI.Notifications.ToastNotificationManager")?;
        let hr = (rt.ro_get_activation_factory)(cls_mgr, &IID_TOAST_MANAGER_STATICS, &mut manager);
        (rt.delete_string)(cls_mgr);
        if hr < 0 || manager.is_null() {
            return Err(format!("无法获取通知管理器（HRESULT 0x{:08X}）", hr as u32));
        }
        let aumid_h = rt.hstring(AUMID)?;
        let create_notifier: unsafe extern "system" fn(*mut c_void, Hstring, *mut *mut c_void) -> Hresult =
            vfunc(manager, 7);
        let hr = create_notifier(manager, aumid_h, &mut notifier);
        (rt.delete_string)(aumid_h);
        if hr < 0 || notifier.is_null() {
            return Err(format!("CreateToastNotifierWithId 失败（HRESULT 0x{:08X}）", hr as u32));
        }

        // 4. Show
        let show: unsafe extern "system" fn(*mut c_void, *mut c_void) -> Hresult = vfunc(notifier, 6);
        let hr = show(notifier, toast);
        if hr < 0 {
            return Err(format!("系统拒绝了通知（HRESULT 0x{:08X}）", hr as u32));
        }
        Ok(())
    })();

    release(notifier);
    release(manager);
    release(toast);
    release(factory);
    release(doc);
    release(doc_io);
    result
}
