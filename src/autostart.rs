//! 开机自启：在 HKCU\Software\Microsoft\Windows\CurrentVersion\Run 中维护本程序的启动项。
//! 启动项命令为 `"<exe 完整路径>" --tray`，开机后静默启动到系统托盘（不显示主窗口），
//! 继续在后台轮询电量并在低于 10% 时发送系统通知。

use std::ffi::c_void;
use std::ptr::null_mut;

type Hkey = isize;

const HKEY_CURRENT_USER: Hkey = (0x8000_0001u32 as i32) as isize;
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "G304Ctl";
const KEY_QUERY_VALUE: u32 = 0x0001;
const KEY_SET_VALUE: u32 = 0x0002;
const REG_SZ: u32 = 1;
const ERROR_SUCCESS: i32 = 0;
const ERROR_FILE_NOT_FOUND: i32 = 2;

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleFileNameW(module: *mut c_void, buf: *mut u16, size: u32) -> u32;
}

#[link(name = "advapi32")]
extern "system" {
    fn RegOpenKeyExW(hkey: Hkey, subkey: *const u16, options: u32, sam: u32, result: *mut Hkey) -> i32;
    fn RegSetValueExW(hkey: Hkey, name: *const u16, reserved: u32, ty: u32, data: *const u8, len: u32) -> i32;
    fn RegQueryValueExW(
        hkey: Hkey,
        name: *const u16,
        reserved: *mut u32,
        ty: *mut u32,
        data: *mut u8,
        len: *mut u32,
    ) -> i32;
    fn RegDeleteValueW(hkey: Hkey, name: *const u16) -> i32;
    fn RegCloseKey(hkey: Hkey) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 当前 exe 的完整路径。
pub fn exe_path() -> Option<String> {
    let mut buf = [0u16; 1024];
    let n = unsafe { GetModuleFileNameW(null_mut(), buf.as_mut_ptr(), buf.len() as u32) };
    if n == 0 || n as usize >= buf.len() {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..n as usize]))
}

/// 开机启动项应执行的命令行：`"<exe>" --tray`
pub fn command_line() -> Option<String> {
    exe_path().map(|p| format!("\"{p}\" --tray"))
}

/// 读取当前注册的开机启动命令；未开启返回 None。
pub fn query_command() -> Option<String> {
    unsafe {
        let mut hkey: Hkey = 0;
        let sub = wide(RUN_KEY);
        if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_QUERY_VALUE, &mut hkey) != ERROR_SUCCESS {
            return None;
        }
        let name = wide(VALUE_NAME);
        let mut ty = 0u32;
        let mut len = 0u32;
        let rc = RegQueryValueExW(hkey, name.as_ptr(), null_mut(), &mut ty, null_mut(), &mut len);
        if rc != ERROR_SUCCESS || len == 0 {
            RegCloseKey(hkey);
            return None;
        }
        let mut buf = vec![0u16; (len as usize + 1) / 2 + 1];
        let mut got = (buf.len() * 2) as u32;
        let rc = RegQueryValueExW(
            hkey,
            name.as_ptr(),
            null_mut(),
            &mut ty,
            buf.as_mut_ptr() as *mut u8,
            &mut got,
        );
        RegCloseKey(hkey);
        if rc != ERROR_SUCCESS || ty != REG_SZ {
            return None;
        }
        let chars = (got as usize) / 2;
        let slice = &buf[..chars.min(buf.len())];
        let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        Some(String::from_utf16_lossy(&slice[..end]))
    }
}

pub fn is_enabled() -> bool {
    query_command().is_some()
}

/// 开启开机自启（写入 HKCU 的 Run 启动项，不需要管理员权限）。
pub fn enable() -> Result<(), String> {
    let cmd = command_line().ok_or("无法获取本程序路径")?;
    unsafe {
        let mut hkey: Hkey = 0;
        let sub = wide(RUN_KEY);
        let rc = RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_SET_VALUE, &mut hkey);
        if rc != ERROR_SUCCESS {
            return Err(format!("打开注册表启动项失败（错误码 {rc}）"));
        }
        let name = wide(VALUE_NAME);
        let data: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
        let rc = RegSetValueExW(
            hkey,
            name.as_ptr(),
            0,
            REG_SZ,
            data.as_ptr() as *const u8,
            (data.len() * 2) as u32,
        );
        RegCloseKey(hkey);
        if rc != ERROR_SUCCESS {
            return Err(format!("写入开机启动项失败（错误码 {rc}）"));
        }
    }
    Ok(())
}

/// 关闭开机自启（删除启动项；本来就不存在也算成功）。
pub fn disable() -> Result<(), String> {
    unsafe {
        let mut hkey: Hkey = 0;
        let sub = wide(RUN_KEY);
        let rc = RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_SET_VALUE, &mut hkey);
        if rc != ERROR_SUCCESS {
            return Err(format!("打开注册表启动项失败（错误码 {rc}）"));
        }
        let name = wide(VALUE_NAME);
        let rc = RegDeleteValueW(hkey, name.as_ptr());
        RegCloseKey(hkey);
        if rc != ERROR_SUCCESS && rc != ERROR_FILE_NOT_FOUND {
            return Err(format!("删除开机启动项失败（错误码 {rc}）"));
        }
    }
    Ok(())
}

/// 程序启动时调用：若已开启自启但记录的路径不是当前 exe（例如程序被移动过），
/// 自动把启动项更新为当前路径，避免开机启动失败。
pub fn sync_path_if_enabled() {
    if let (Some(cur), Some(want)) = (query_command(), command_line()) {
        if cur != want {
            let _ = enable();
        }
    }
}
