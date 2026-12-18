//! 极简 Win32 HID 层（仅 Windows）：
//!   - 枚举 HID 设备接口（SetupDi*，动态加载 setupapi.dll）
//!   - 读取 VID/PID、产品名、Usage Page 与报告长度（动态加载 hid.dll）
//!   - 以 OVERLAPPED 方式做带超时的读写（kernel32，静态链接）
//!
//! 之所以动态加载 hid.dll / setupapi.dll：这样只需 Rust 自带的 GNU 工具链即可编译，
//! 不依赖 MSVC、Windows SDK 或任何 C 编译器。

#![allow(non_snake_case, non_camel_case_types)]

use std::ffi::c_void;
use std::mem::{size_of, transmute_copy, zeroed};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

pub type Handle = *mut c_void;
type Bool = i32;
type NtStatus = i32;

const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
const ERROR_IO_PENDING: u32 = 997;
const WAIT_OBJECT_0: u32 = 0;
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const FILE_SHARE_READ: u32 = 1;
const FILE_SHARE_WRITE: u32 = 2;
const OPEN_EXISTING: u32 = 3;
const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
const DIGCF_PRESENT: u32 = 0x02;
const DIGCF_DEVICEINTERFACE: u32 = 0x10;
const HIDP_STATUS_SUCCESS: NtStatus = 0x0011_0000;
const LOGITECH_VID: u16 = 0x046D;
const VENDOR_USAGE_PAGE: u16 = 0xFF00;

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    d1: u32,
    d2: u16,
    d3: u16,
    d4: [u8; 8],
}

/// {4D1E55B2-F16F-11CF-88CB-001111000030}
const GUID_DEVINTERFACE_HID: Guid = Guid {
    d1: 0x4D1E_55B2,
    d2: 0xF16F,
    d3: 0x11CF,
    d4: [0x88, 0xCB, 0x00, 0x11, 0x11, 0x00, 0x00, 0x30],
};

#[repr(C)]
struct SpDeviceInterfaceData {
    cb_size: u32,
    interface_class_guid: Guid,
    flags: u32,
    reserved: usize,
}

#[repr(C)]
struct HiddAttributes {
    size: u32,
    vendor_id: u16,
    product_id: u16,
    version_number: u16,
}

#[repr(C)]
struct HidpCaps {
    usage: u16,
    usage_page: u16,
    input_report_byte_length: u16,
    output_report_byte_length: u16,
    feature_report_byte_length: u16,
    reserved: [u16; 17],
    number_link_collection_nodes: u16,
    number_input_button_caps: u16,
    number_input_value_caps: u16,
    number_input_data_indices: u16,
    number_output_button_caps: u16,
    number_output_value_caps: u16,
    number_output_data_indices: u16,
    number_feature_button_caps: u16,
    number_feature_value_caps: u16,
    number_feature_data_indices: u16,
}

#[repr(C)]
struct Overlapped {
    internal: usize,
    internal_high: usize,
    offset: u32,
    offset_high: u32,
    event: Handle,
}

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> Handle;
    fn GetProcAddress(module: Handle, name: *const u8) -> *mut c_void;
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: *mut c_void,
        creation: u32,
        flags: u32,
        template: Handle,
    ) -> Handle;
    fn ReadFile(h: Handle, buf: *mut c_void, n: u32, read: *mut u32, ov: *mut Overlapped) -> Bool;
    fn WriteFile(h: Handle, buf: *const c_void, n: u32, written: *mut u32, ov: *mut Overlapped) -> Bool;
    fn CreateEventW(attr: *mut c_void, manual_reset: Bool, initial: Bool, name: *const u16) -> Handle;
    fn ResetEvent(h: Handle) -> Bool;
    fn WaitForSingleObject(h: Handle, ms: u32) -> u32;
    fn GetOverlappedResult(h: Handle, ov: *mut Overlapped, transferred: *mut u32, wait: Bool) -> Bool;
    fn CancelIoEx(h: Handle, ov: *mut Overlapped) -> Bool;
    fn CloseHandle(h: Handle) -> Bool;
    fn GetLastError() -> u32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

unsafe fn sym<T: Copy>(module: Handle, name: &[u8]) -> Result<T, String> {
    let p = GetProcAddress(module, name.as_ptr());
    if p.is_null() {
        return Err(format!(
            "无法解析函数 {}",
            String::from_utf8_lossy(&name[..name.len().saturating_sub(1)])
        ));
    }
    Ok(transmute_copy::<*mut c_void, T>(&p))
}

struct HidApi {
    get_attributes: unsafe extern "system" fn(Handle, *mut HiddAttributes) -> u8,
    get_product_string: unsafe extern "system" fn(Handle, *mut u16, u32) -> u8,
    get_preparsed_data: unsafe extern "system" fn(Handle, *mut *mut c_void) -> u8,
    free_preparsed_data: unsafe extern "system" fn(*mut c_void) -> u8,
    get_caps: unsafe extern "system" fn(*mut c_void, *mut HidpCaps) -> NtStatus,
}

impl HidApi {
    fn load() -> Result<&'static HidApi, String> {
        static API: OnceLock<Result<HidApi, String>> = OnceLock::new();
        API.get_or_init(|| unsafe {
            let m = LoadLibraryW(wide("hid.dll").as_ptr());
            if m.is_null() {
                return Err("加载 hid.dll 失败".into());
            }
            Ok(HidApi {
                get_attributes: sym(m, b"HidD_GetAttributes\0")?,
                get_product_string: sym(m, b"HidD_GetProductString\0")?,
                get_preparsed_data: sym(m, b"HidD_GetPreparsedData\0")?,
                free_preparsed_data: sym(m, b"HidD_FreePreparsedData\0")?,
                get_caps: sym(m, b"HidP_GetCaps\0")?,
            })
        })
        .as_ref()
        .map_err(|e| e.clone())
    }
}

struct SetupApi {
    get_class_devs: unsafe extern "system" fn(*const Guid, *const u16, Handle, u32) -> Handle,
    enum_device_interfaces:
        unsafe extern "system" fn(Handle, *mut c_void, *const Guid, u32, *mut SpDeviceInterfaceData) -> Bool,
    get_device_interface_detail:
        unsafe extern "system" fn(Handle, *mut SpDeviceInterfaceData, *mut c_void, u32, *mut u32, *mut c_void) -> Bool,
    destroy_device_info_list: unsafe extern "system" fn(Handle) -> Bool,
}

impl SetupApi {
    fn load() -> Result<&'static SetupApi, String> {
        static API: OnceLock<Result<SetupApi, String>> = OnceLock::new();
        API.get_or_init(|| unsafe {
            let m = LoadLibraryW(wide("setupapi.dll").as_ptr());
            if m.is_null() {
                return Err("加载 setupapi.dll 失败".into());
            }
            Ok(SetupApi {
                get_class_devs: sym(m, b"SetupDiGetClassDevsW\0")?,
                enum_device_interfaces: sym(m, b"SetupDiEnumDeviceInterfaces\0")?,
                get_device_interface_detail: sym(m, b"SetupDiGetDeviceInterfaceDetailW\0")?,
                destroy_device_info_list: sym(m, b"SetupDiDestroyDeviceInfoList\0")?,
            })
        })
        .as_ref()
        .map_err(|e| e.clone())
    }
}

/// 一个已打开的、属于 Logitech 的厂商自定义 HID 接口（usage page 0xFF00）。
pub struct HidDevice {
    handle: Handle,
    event: Handle,
    pub product: String,
    pub input_len: u16,
    pub output_len: u16,
}

impl HidDevice {
    fn open(path: &[u16], hid: &HidApi) -> Option<HidDevice> {
        unsafe {
            let handle = CreateFileW(
                path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null_mut(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                null_mut(),
            );
            if handle == INVALID_HANDLE_VALUE || handle.is_null() {
                return None;
            }
            let mut attr: HiddAttributes = zeroed();
            attr.size = size_of::<HiddAttributes>() as u32;
            if (hid.get_attributes)(handle, &mut attr) == 0 {
                CloseHandle(handle);
                return None;
            }
            if attr.vendor_id != LOGITECH_VID {
                CloseHandle(handle);
                return None;
            }
            let mut name_buf = [0u16; 128];
            let product = if (hid.get_product_string)(handle, name_buf.as_mut_ptr(), (name_buf.len() * 2) as u32) != 0 {
                from_wide(&name_buf)
            } else {
                String::new()
            };
            let mut preparsed: *mut c_void = null_mut();
            if (hid.get_preparsed_data)(handle, &mut preparsed) == 0 || preparsed.is_null() {
                CloseHandle(handle);
                return None;
            }
            let mut caps: HidpCaps = zeroed();
            let status = (hid.get_caps)(preparsed, &mut caps);
            (hid.free_preparsed_data)(preparsed);
            if status != HIDP_STATUS_SUCCESS {
                CloseHandle(handle);
                return None;
            }
            // 只保留 HID++ 使用的厂商自定义接口，且报告长度足够放下 20 字节长报文
            if caps.usage_page != VENDOR_USAGE_PAGE
                || caps.input_report_byte_length < 20
                || caps.output_report_byte_length < 20
            {
                CloseHandle(handle);
                return None;
            }
            let event = CreateEventW(null_mut(), 0, 0, null());
            if event.is_null() {
                CloseHandle(handle);
                return None;
            }
            Some(HidDevice {
                handle,
                event,
                product,
                input_len: caps.input_report_byte_length,
                output_len: caps.output_report_byte_length,
            })
        }
    }

    /// 写入一个输出报告（带超时）。数据不足 output_len 时补零——Windows HID 要求
    /// 写入长度等于集合的输出报告长度。
    pub fn write(&self, data: &[u8], timeout_ms: u32) -> Result<(), String> {
        let need = (self.output_len as usize).max(data.len());
        // 厂商自定义 HID 接口的输出报告为 20 字节；用栈上缓冲避免每次发送都分配堆内存
        let mut buf = [0u8; 64];
        if need > buf.len() {
            return Err(format!("输出报告过长（{need} 字节）"));
        }
        let n = data.len().min(need);
        buf[..n].copy_from_slice(&data[..n]);
        let buf = &buf[..need];
        unsafe {
            ResetEvent(self.event);
            let mut ov: Overlapped = zeroed();
            ov.event = self.event;
            let mut written: u32 = 0;
            let ok = WriteFile(
                self.handle,
                buf.as_ptr() as *const c_void,
                buf.len() as u32,
                &mut written,
                &mut ov,
            );
            if ok == 0 {
                let err = GetLastError();
                if err != ERROR_IO_PENDING {
                    return Err(format!("WriteFile 失败 (Win32 错误 {err})"));
                }
                if WaitForSingleObject(self.event, timeout_ms) != WAIT_OBJECT_0 {
                    CancelIoEx(self.handle, &mut ov);
                    let mut dummy: u32 = 0;
                    GetOverlappedResult(self.handle, &mut ov, &mut dummy, 1);
                    return Err("写入超时".into());
                }
                if GetOverlappedResult(self.handle, &mut ov, &mut written, 0) == 0 {
                    return Err(format!("写入失败 (Win32 错误 {})", GetLastError()));
                }
            }
            Ok(())
        }
    }

    /// 读取一个输入报告（带超时）。返回读取到的字节数（含 report ID）；超时/出错返回 None。
    pub fn read(&self, buf: &mut [u8], timeout_ms: u32) -> Option<usize> {
        unsafe {
            ResetEvent(self.event);
            let mut ov: Overlapped = zeroed();
            ov.event = self.event;
            let mut got: u32 = 0;
            let ok = ReadFile(
                self.handle,
                buf.as_mut_ptr() as *mut c_void,
                buf.len() as u32,
                &mut got,
                &mut ov,
            );
            if ok == 0 {
                let err = GetLastError();
                if err != ERROR_IO_PENDING {
                    return None;
                }
                if WaitForSingleObject(self.event, timeout_ms) != WAIT_OBJECT_0 {
                    // 取消挂起的读，并等待它真正结束，避免 OVERLAPPED 被提前复用
                    CancelIoEx(self.handle, &mut ov);
                    let mut dummy: u32 = 0;
                    GetOverlappedResult(self.handle, &mut ov, &mut dummy, 1);
                    return None;
                }
                if GetOverlappedResult(self.handle, &mut ov, &mut got, 0) == 0 {
                    return None;
                }
            }
            Some(got as usize)
        }
    }
}

impl Drop for HidDevice {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.event);
            CloseHandle(self.handle);
        }
    }
}

/// 枚举本机所有 Logitech 的厂商自定义 HID 接口（接收器与直连鼠标都会出现）。
pub fn enumerate_logitech() -> Result<Vec<HidDevice>, String> {
    let hid = HidApi::load()?;
    let setup = SetupApi::load()?;
    let mut out = Vec::new();
    unsafe {
        let hdev = (setup.get_class_devs)(
            &GUID_DEVINTERFACE_HID,
            null(),
            null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        );
        if hdev == INVALID_HANDLE_VALUE || hdev.is_null() {
            return Err(format!("SetupDiGetClassDevs 失败 (Win32 错误 {})", GetLastError()));
        }
        let mut index = 0u32;
        loop {
            let mut did: SpDeviceInterfaceData = zeroed();
            did.cb_size = size_of::<SpDeviceInterfaceData>() as u32;
            if (setup.enum_device_interfaces)(hdev, null_mut(), &GUID_DEVINTERFACE_HID, index, &mut did) == 0 {
                break;
            }
            index += 1;
            // SP_DEVICE_INTERFACE_DETAIL_DATA_W：cbSize 之后紧跟 DevicePath（偏移 4 字节）
            let mut detail = [0u64; 64]; // 512 字节，8 字节对齐
            let cb = if cfg!(target_pointer_width = "64") { 8u32 } else { 6u32 };
            *(detail.as_mut_ptr() as *mut u32) = cb;
            let ok = (setup.get_device_interface_detail)(
                hdev,
                &mut did,
                detail.as_mut_ptr() as *mut c_void,
                (detail.len() * 8) as u32,
                null_mut(),
                null_mut(),
            );
            if ok == 0 {
                continue;
            }
            let path_ptr = (detail.as_ptr() as *const u16).add(2);
            let mut len = 0usize;
            while *path_ptr.add(len) != 0 && len < 480 {
                len += 1;
            }
            let path: Vec<u16> = std::slice::from_raw_parts(path_ptr, len)
                .iter()
                .copied()
                .chain(std::iter::once(0))
                .collect();
            if let Some(dev) = HidDevice::open(&path, hid) {
                out.push(dev);
            }
        }
        (setup.destroy_device_info_list)(hdev);
    }
    Ok(out)
}
