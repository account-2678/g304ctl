//! HID++ 2.0 协议层：G304（LIGHTSPEED 接收器 / USB 直连）的电量、DPI 与板载配置。
//!
//! 协议参考（均已与开源实现核对）：
//!   - libratbag  src/hidpp20.c, src/driver-hidpp20.c
//!   - Solaar     lib/logitech_receiver/settings_templates.py
//!   - g304-manager (xiiiblue/g304-manager) docs/PROTOCOL.zh-CN.md
//!
//! 报文（长报文，report ID 0x11，共 20 字节）：
//!   [0x11, 设备索引, 功能索引, 功能号<<4 | 0x08(swid), 参数...]
//! 接收器通道：鼠标在索引 1..6；USB 直连：索引 0xFF。

use crate::crc::crc_ccitt;
use crate::winhid::{self, HidDevice};
use std::time::{Duration, Instant};

pub const SWID: u8 = 0x08;
pub const REPORT_LONG: u8 = 0x11;

pub const F_DEVICE_NAME: u16 = 0x0005;
pub const F_BATTERY_STATUS: u16 = 0x1000;
pub const F_BATTERY_VOLTAGE: u16 = 0x1001;
pub const F_ADJUSTABLE_DPI: u16 = 0x2201;
pub const F_ONBOARD_PROFILES: u16 = 0x8100;

/// 板载配置（0x8100）功能号
const OB_GET_INFO: u8 = 0x00;
const OB_SET_MODE: u8 = 0x10;
const OB_GET_MODE: u8 = 0x20;
const OB_READ_SECTOR: u8 = 0x50;
const OB_WRITE_START: u8 = 0x60;
const OB_WRITE_DATA: u8 = 0x70;
const OB_WRITE_END: u8 = 0x80;
const OB_GET_CURRENT_DPI_INDEX: u8 = 0xB0;
const OB_SET_CURRENT_DPI_INDEX: u8 = 0xC0;

/// 可调 DPI（0x2201）功能号（高 4 位即功能号：0x10=1, 0x20=2, 0x30=3）
const DPI_GET_LIST: u8 = 0x10;
const DPI_GET_CURRENT: u8 = 0x20;
const DPI_SET: u8 = 0x30;

/// Root（0x0000）功能号
const ROOT_GET_FEATURE: u8 = 0x00;
const ROOT_GET_PROTOCOL_VERSION: u8 = 0x10;

/// Device Name（0x0005）功能号
const NAME_GET_LENGTH: u8 = 0x00;
const NAME_GET_CHUNK: u8 = 0x10;

const MODE_ONBOARD: u8 = 0x01;

#[derive(Debug)]
pub enum HidppError {
    Timeout,
    Protocol(u8),
    Io(String),
    Unsupported(u16),
}

impl std::fmt::Display for HidppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HidppError::Timeout => write!(f, "设备无响应（超时，鼠标可能正在休眠）"),
            HidppError::Protocol(c) => write!(
                f,
                "设备返回 HID++ 错误码 0x{:02X}{}",
                c,
                if *c == 0x08 { "（设备忙/休眠）" } else { "" }
            ),
            HidppError::Io(s) => write!(f, "USB 通信失败：{s}"),
            HidppError::Unsupported(feat) => write!(f, "设备不支持功能 0x{feat:04X}"),
        }
    }
}

/// 发送一次长报文请求并等待匹配的回复，返回回复的 16 字节参数区。
fn transact(
    dev: &HidDevice,
    index: u8,
    feature_idx: u8,
    func: u8,
    params: &[u8],
    timeout_ms: u32,
) -> Result<[u8; 16], HidppError> {
    let mut msg = [0u8; 20];
    msg[0] = REPORT_LONG;
    msg[1] = index;
    msg[2] = feature_idx;
    msg[3] = func | SWID; // 功能号已在高 4 位，低 4 位为软件 ID
    let n = params.len().min(16);
    msg[4..4 + n].copy_from_slice(&params[..n]);
    dev.write(&msg, 1000).map_err(HidppError::Io)?;

    let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
    // 长报文输入固定 20 字节；用栈上缓冲避免轮询时反复分配堆内存
    let mut buf = [0u8; 64];
    let cap = (dev.input_len as usize).clamp(20, buf.len());
    loop {
        let now = Instant::now();
        if now >= deadline {
            return Err(HidppError::Timeout);
        }
        let remain = (deadline - now).as_millis().max(1) as u32;
        let got = match dev.read(&mut buf[..cap], remain) {
            Some(n) => n,
            None => return Err(HidppError::Timeout),
        };
        if got < 4 {
            continue;
        }
        if buf[0] != REPORT_LONG || buf[1] != index {
            continue; // 不是发给本设备的长回复（例如通知报文），继续等
        }
        // HID++ 2.0 错误回复：功能索引为 0xFF 或 0x8F
        if (buf[2] == 0xFF || buf[2] == 0x8F) && buf[3] == feature_idx && buf[4] == msg[3] {
            return Err(HidppError::Protocol(buf[5]));
        }
        if buf[2] == feature_idx && buf[3] == msg[3] {
            let mut out = [0u8; 16];
            let avail = (got - 4).min(16);
            out[..avail].copy_from_slice(&buf[4..4 + avail]);
            return Ok(out);
        }
    }
}

/// 带重试的请求：G304 休眠时会吞掉第一个包，接收器忙时回 0x08，都需要重试。
fn call_timeout(
    dev: &HidDevice,
    index: u8,
    feature_idx: u8,
    func: u8,
    params: &[u8],
    timeout_ms: u32,
    retries: u32,
) -> Result<[u8; 16], HidppError> {
    let mut attempt = 0;
    loop {
        match transact(dev, index, feature_idx, func, params, timeout_ms) {
            Ok(p) => return Ok(p),
            Err(HidppError::Timeout) if attempt < retries => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(HidppError::Protocol(0x08)) if attempt < retries => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(90));
            }
            Err(e) => return Err(e),
        }
    }
}

fn call(dev: &HidDevice, index: u8, feature_idx: u8, func: u8, params: &[u8]) -> Result<[u8; 16], HidppError> {
    call_timeout(dev, index, feature_idx, func, params, 1500, 3)
}

fn be16(a: u8, b: u8) -> u16 {
    u16::from_be_bytes([a, b])
}

// ---------------------------------------------------------------------------
// 纯函数（可单元测试）：DPI 列表解析、档位读写、CRC 校验
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DpiRange {
    pub min: u16,
    pub max: u16,
    pub step: u16,
    pub explicit: Vec<u16>,
}

impl DpiRange {
    pub fn is_valid(&self, dpi: u16) -> bool {
        if dpi < self.min || dpi > self.max {
            return false;
        }
        if self.step == 0 {
            return self.explicit.contains(&dpi);
        }
        dpi == self.max || (dpi - self.min) % self.step == 0
    }
}

/// 解析 0x2201 getSensorDpiList 的长回复参数区：
///   p[0] = 传感器索引；p[1..] 为大端 u16 列表，0x0000 结束。
///   普通值 = 明确支持的 DPI；0xE000|step = 范围标记（从上一个值按 step 递增到下一个值）。
pub fn parse_dpi_list(p: &[u8]) -> Option<DpiRange> {
    let mut min = u16::MAX;
    let mut max = 0u16;
    let mut step = 0u16;
    let mut explicit = Vec::new();
    let mut off = 1;
    while off + 1 < p.len() {
        let v = be16(p[off], p[off + 1]);
        if v == 0 {
            break;
        }
        if v >= 0xE000 {
            let s = v & 0x1FFF;
            if s != 0 {
                step = s;
            }
        } else {
            explicit.push(v);
            min = min.min(v);
            max = max.max(v);
        }
        off += 2;
    }
    if max == 0 || min == u16::MAX {
        return None;
    }
    Some(DpiRange { min, max, step, explicit })
}

pub const DPI_SLOTS: usize = 5; // G304 硬件有 5 个 DPI 档位槽，0 表示该档关闭

/// 从配置扇区读取 5 个 DPI 档位（偏移 0x03 起，5 个小端 u16，0 表示关闭）。
pub fn parse_slots(sector: &[u8]) -> [u16; DPI_SLOTS] {
    let mut slots = [0u16; DPI_SLOTS];
    for (i, slot) in slots.iter_mut().enumerate() {
        let lo = sector[3 + 2 * i] as u16;
        let hi = sector[4 + 2 * i] as u16;
        *slot = lo | (hi << 8);
    }
    slots
}

pub fn crc_ok(sector: &[u8], size: usize) -> bool {
    if size < 2 || sector.len() < size {
        return false;
    }
    let stored = be16(sector[size - 2], sector[size - 1]);
    crc_ccitt(&sector[..size - 2]) == stored
}

pub struct PatchResult {
    pub old_slots: [u16; DPI_SLOTS],
    pub new_slots: [u16; DPI_SLOTS],
    pub active_index: u8,
    pub default_index_fixed: bool,
}

/// 就地修改配置扇区：写入 5 个 DPI 档位（0 表示关闭该档），修正指向已关闭档位的
/// 默认档位 / 切换档位索引，并重算 CRC。
pub fn patch_sector_dpi(sector: &mut [u8], size: usize, values: [u16; DPI_SLOTS]) -> PatchResult {
    let old_slots = parse_slots(sector);
    for (i, &v) in values.iter().enumerate() {
        let le = v.to_le_bytes();
        sector[3 + 2 * i] = le[0];
        sector[4 + 2 * i] = le[1];
    }

    // 默认档位必须指向一个启用的档位，否则回退到第一个启用的档位
    let mut default_index_fixed = false;
    let cur = sector[1] as usize;
    if cur >= DPI_SLOTS || values[cur] == 0 {
        let first = values.iter().position(|&v| v != 0).unwrap_or(0);
        if cur != first {
            default_index_fixed = true;
        }
        sector[1] = first as u8;
    }
    // DPI-shift 目标档位同理，必须指向启用的档位
    let sw = sector[2] as usize;
    if sw >= DPI_SLOTS || values[sw] == 0 {
        sector[2] = sector[1];
    }

    let active_index = sector[1];
    let crc = crc_ccitt(&sector[..size - 2]);
    sector[size - 2] = (crc >> 8) as u8;
    sector[size - 1] = crc as u8;

    PatchResult {
        old_slots,
        new_slots: parse_slots(sector),
        active_index,
        default_index_fixed,
    }
}

/// 设备名（0x0005）回复存在两种已知布局：[count, chars...] 与 [chars...]，这里做兼容。
pub fn parse_name_chunk(p: &[u8], remaining: usize) -> Vec<u8> {
    let take = remaining.min(16);
    let count = p[0] as usize;
    if count >= 1 && count <= 15 && count <= remaining && 1 + count <= p.len() {
        p[1..1 + count].to_vec()
    } else {
        p[..take].to_vec()
    }
}

// ---------------------------------------------------------------------------
// 设备对象
// ---------------------------------------------------------------------------

#[derive(Default, Clone)]
pub struct Status {
    pub name: String,
    pub battery_percent: Option<u8>,
    pub charging: bool,
    pub battery_voltage_mv: Option<u16>,
    pub dpi_current: u16,
    pub dpi_default: Option<u16>,
    pub dpi_min: u16,
    pub dpi_max: u16,
    pub dpi_step: u16,
    pub slots: [u16; DPI_SLOTS],
    pub slots_ok: bool,
    pub slots_from_rom: bool,
    pub active_slot: Option<u8>,
    pub onboard_mode: Option<u8>,
}

pub struct DpiChange {
    pub old_slots: [u16; DPI_SLOTS],
    pub new_slots: [u16; DPI_SLOTS],
    pub active_index: u8,
    pub current_dpi: u16,
    pub current_matches: bool,
    pub mode_switched: bool,
    pub default_index_fixed: bool,
    pub from_rom: bool,
}

/// 轻量轮询结果（界面实时刷新用）：只包含会随鼠标按键变化的状态。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PollState {
    pub battery_percent: Option<u8>,
    pub charging: bool,
    pub dpi_current: u16,
    pub active_slot: Option<u8>,
    pub onboard_mode: Option<u8>,
}

/// 在界面上点击某个档位后直接切换的结果。
pub struct SlotSwitch {
    pub index: u8,
    pub current_dpi: u16,
}

pub struct Mouse {
    dev: HidDevice,
    pub index: u8,
    pub name: String,
    pub wired: bool,
    features: Vec<(u16, u8, u8)>, // (feature id, feature index, version)
}

impl Mouse {
    /// 枚举所有 Logitech 厂商 HID 接口，在接收器通道 1..6 与直连索引 0xFF 上寻找
    /// 真正支持 0x2201（DPI）的鼠标。
    pub fn open() -> Result<Mouse, String> {
        let devs = winhid::enumerate_logitech()?;
        if devs.is_empty() {
            return Err(
                "没有发现任何 Logitech HID 设备（VID 046D）。\n请确认接收器已插入 USB 口，或鼠标已用数据线直连。"
                    .into(),
            );
        }
        for dev in devs {
            for &idx in &[1u8, 2, 3, 4, 5, 6, 0xFF] {
                // 先用 root.getProtocolVersion（功能 0，功能号 1）探测该索引是否有 HID++ 2.0 设备
                let ver = match call_timeout(&dev, idx, 0x00, ROOT_GET_PROTOCOL_VERSION, &[], 350, 1) {
                    Ok(p) => p,
                    Err(_) => continue,
                };
                if ver[0] < 2 {
                    continue;
                }
                let mut features = Vec::new();
                for &f in &[
                    F_DEVICE_NAME,
                    F_BATTERY_STATUS,
                    F_BATTERY_VOLTAGE,
                    F_ADJUSTABLE_DPI,
                    F_ONBOARD_PROFILES,
                ] {
                    if let Ok(p) = call(&dev, idx, 0x00, ROOT_GET_FEATURE, &[(f >> 8) as u8, f as u8]) {
                        if p[0] != 0 {
                            features.push((f, p[0], p[2]));
                        }
                    }
                }
                let has = |id: u16| features.iter().any(|f| f.0 == id);
                if !has(F_ADJUSTABLE_DPI) {
                    continue; // 这是接收器本身或别的设备，不是我们要找的鼠标
                }
                let mut name = String::new();
                if let Some(&(_, fi, _)) = features.iter().find(|f| f.0 == F_DEVICE_NAME) {
                    if let Some(n) = read_name(&dev, idx, fi) {
                        name = n;
                    }
                }
                if name.is_empty() {
                    name = dev.product.clone();
                }
                if name.is_empty() {
                    name = "Logitech 鼠标".into();
                }
                return Ok(Mouse {
                    dev,
                    index: idx,
                    name,
                    wired: idx == 0xFF,
                    features,
                });
            }
        }
        Err(
            "找到了 Logitech 接收器，但鼠标没有响应。\n\
             · 若鼠标刚休眠，请先移动或点击一下鼠标，再重新运行本命令；\n\
             · 若使用的是接收器，请确认鼠标已开机且与该接收器配对（可按一下接收器上的连接键附近的复位操作后重连）。"
                .into(),
        )
    }

    fn fidx(&self, feat: u16) -> Option<u8> {
        self.features.iter().find(|f| f.0 == feat).map(|f| f.1)
    }

    fn fver(&self, feat: u16) -> u8 {
        self.features.iter().find(|f| f.0 == feat).map(|f| f.2).unwrap_or(0)
    }

    fn has(&self, feat: u16) -> bool {
        self.fidx(feat).is_some()
    }

    fn call(&self, feat: u16, func: u8, params: &[u8]) -> Result<[u8; 16], HidppError> {
        let fi = self.fidx(feat).ok_or(HidppError::Unsupported(feat))?;
        call(&self.dev, self.index, fi, func, params)
    }

    pub fn transport_label(&self) -> String {
        if self.wired {
            "USB 直连".to_string()
        } else {
            format!("LIGHTSPEED 接收器 · 通道 {}", self.index)
        }
    }

    fn read_sector(&self, ob_idx: u8, sector: u16, size: usize) -> Result<Vec<u8>, String> {
        let mut data = vec![0u8; size];
        let mut off = 0usize;
        while off < size {
            if size - off < 16 {
                off = size - 16; // 设备不接受越界读取，最后一块向前重叠
            }
            let params = [(sector >> 8) as u8, sector as u8, (off >> 8) as u8, off as u8];
            let p = call(&self.dev, self.index, ob_idx, OB_READ_SECTOR, &params)
                .map_err(|e| format!("读取板载配置扇区 0x{sector:04X} 失败：{e}"))?;
            data[off..off + 16].copy_from_slice(&p[..16]);
            off += 16;
        }
        Ok(data)
    }

    fn write_sector(&self, ob_idx: u8, sector: u16, data: &[u8], size: usize) -> Result<(), String> {
        let start = [
            (sector >> 8) as u8,
            sector as u8,
            0,
            0,
            (size >> 8) as u8,
            size as u8,
        ];
        call(&self.dev, self.index, ob_idx, OB_WRITE_START, &start)
            .map_err(|e| format!("写入板载配置失败（起始命令）：{e}"))?;
        let mut off = 0usize;
        while off < size {
            let mut chunk = [0u8; 16];
            let n = (size - off).min(16);
            chunk[..n].copy_from_slice(&data[off..off + n]);
            call(&self.dev, self.index, ob_idx, OB_WRITE_DATA, &chunk)
                .map_err(|e| format!("写入板载配置失败（数据块）：{e}"))?;
            off += 16;
        }
        call(&self.dev, self.index, ob_idx, OB_WRITE_END, &[])
            .map_err(|e| format!("写入板载配置失败（提交）：{e}"))?;
        Ok(())
    }

    /// 优先读用户配置（0x0001），CRC 无效时退回出厂配置（0x0101）。
    fn read_profile_sector(&self, ob_idx: u8, size: usize) -> Result<(Vec<u8>, bool), String> {
        if let Ok(user) = self.read_sector(ob_idx, 0x0001, size) {
            if crc_ok(&user, size) {
                return Ok((user, false));
            }
        }
        let rom = self.read_sector(ob_idx, 0x0101, size)?;
        if crc_ok(&rom, size) {
            return Ok((rom, true));
        }
        // 实测 G304 的出厂扇区（0x0101）末尾是 0xFFFF，并不带有效 CRC；
        // 只要读取成功就接受它作为重建用户配置的底稿（与 g304-manager 的做法一致）。
        if rom[size - 2] == 0xFF && rom[size - 1] == 0xFF {
            return Ok((rom, true));
        }
        Err("用户配置与出厂配置的 CRC 均无效，无法读取 DPI 档位".into())
    }

    /// 确保配置目录扇区（0x0000）合法且第 1 个用户配置处于启用状态。
    fn ensure_directory(&self, ob_idx: u8, size: usize) -> Result<(), String> {
        if let Ok(dir) = self.read_sector(ob_idx, 0x0000, size) {
            if crc_ok(&dir, size) && dir[0] == 0x00 && dir[1] == 0x01 && dir[2] != 0 {
                return Ok(());
            }
        }
        let mut d = vec![0xFFu8; size];
        d[0] = 0x00;
        d[1] = 0x01;
        d[2] = 0x01; // 启用
        d[3] = 0x00;
        d[4] = 0xFF;
        d[5] = 0xFF; // 目录结束标记
        let crc = crc_ccitt(&d[..size - 2]);
        d[size - 2] = (crc >> 8) as u8;
        d[size - 1] = crc as u8;
        self.write_sector(ob_idx, 0x0000, &d, size)
    }

    fn read_current_dpi(&self) -> Result<(u16, Option<u16>), String> {
        let p = self
            .call(F_ADJUSTABLE_DPI, DPI_GET_CURRENT, &[0, 0, 0])
            .map_err(|e| format!("读取当前 DPI 失败：{e}"))?;
        let cur = be16(p[1], p[2]);
        let default = if self.fver(F_ADJUSTABLE_DPI) >= 1 {
            let d = be16(p[3], p[4]);
            (d != 0).then_some(d)
        } else {
            None
        };
        Ok((cur, default))
    }

    fn read_dpi_range(&self) -> Result<DpiRange, String> {
        let p = self
            .call(F_ADJUSTABLE_DPI, DPI_GET_LIST, &[0, 0, 0])
            .map_err(|e| format!("读取 DPI 范围失败：{e}"))?;
        parse_dpi_list(&p).ok_or_else(|| "无法解析设备返回的 DPI 列表".to_string())
    }

    pub fn read_status(&self) -> Result<Status, String> {
        let mut st = Status {
            name: self.name.clone(),
            ..Default::default()
        };

        // ---- 电量 ----
        if self.has(F_BATTERY_STATUS) {
            let p = self
                .call(F_BATTERY_STATUS, 0, &[])
                .map_err(|e| format!("读取电量失败：{e}"))?;
            if p[0] <= 100 {
                st.battery_percent = Some(p[0]);
                st.charging = p[2] & 0x01 != 0;
            }
        }
        if self.has(F_BATTERY_VOLTAGE) {
            if let Ok(p) = self.call(F_BATTERY_VOLTAGE, 0, &[]) {
                let mv = be16(p[0], p[1]);
                if mv > 0 {
                    st.battery_voltage_mv = Some(mv);
                }
            }
        }

        // ---- DPI ----
        let (cur, default) = self.read_current_dpi()?;
        st.dpi_current = cur;
        st.dpi_default = default;
        let range = self.read_dpi_range()?;
        st.dpi_min = range.min;
        st.dpi_max = range.max;
        st.dpi_step = range.step;

        // ---- 板载配置（4 档 DPI 与当前档位）----
        if let Some(ob_idx) = self.fidx(F_ONBOARD_PROFILES) {
            if let Ok(info) = self.call(F_ONBOARD_PROFILES, OB_GET_INFO, &[]) {
                let size = be16(info[7], info[8]) as usize;
                if (64..=1024).contains(&size) {
                    st.onboard_mode = self
                        .call(F_ONBOARD_PROFILES, OB_GET_MODE, &[])
                        .ok()
                        .map(|p| p[0]);
                    if let Ok((sector, from_rom)) = self.read_profile_sector(ob_idx, size) {
                        st.slots = parse_slots(&sector);
                        st.slots_ok = true;
                        st.slots_from_rom = from_rom;
                    }
                    st.active_slot = self
                        .call(F_ONBOARD_PROFILES, OB_GET_CURRENT_DPI_INDEX, &[])
                        .ok()
                        .map(|p| p[0])
                        .filter(|&i| (i as usize) < DPI_SLOTS);
                }
            }
        }
        Ok(st)
    }

    /// 轻量轮询（供界面实时刷新）：只读电量、当前 DPI、板载模式与当前档位，共 4 次短报文。
    /// 使用更短的超时与更少的重试，鼠标休眠时不会长时间阻塞调用线程。
    pub fn poll_state(&self) -> Result<PollState, String> {
        let mut st = PollState::default();
        let fast = |feat: u16, func: u8, params: &[u8]| -> Result<[u8; 16], HidppError> {
            let fi = self.fidx(feat).ok_or(HidppError::Unsupported(feat))?;
            call_timeout(&self.dev, self.index, fi, func, params, 600, 1)
        };
        // 当前 DPI 是实时刷新的核心：先读它，失败则视为本次轮询失败（鼠标可能休眠），
        // 不再浪费时间去读其它字段
        let p = fast(F_ADJUSTABLE_DPI, DPI_GET_CURRENT, &[0, 0, 0]).map_err(|e| e.to_string())?;
        st.dpi_current = be16(p[1], p[2]);
        // 电量读不到不影响其它字段
        if self.has(F_BATTERY_STATUS) {
            if let Ok(p) = fast(F_BATTERY_STATUS, 0, &[]) {
                if p[0] <= 100 {
                    st.battery_percent = Some(p[0]);
                    st.charging = p[2] & 0x01 != 0;
                }
            }
        }
        if let Some(_ob) = self.fidx(F_ONBOARD_PROFILES) {
            if let Ok(p) = fast(F_ONBOARD_PROFILES, OB_GET_MODE, &[]) {
                st.onboard_mode = Some(p[0]);
            }
            if let Ok(p) = fast(F_ONBOARD_PROFILES, OB_GET_CURRENT_DPI_INDEX, &[]) {
                let i = p[0];
                if (i as usize) < DPI_SLOTS {
                    st.active_slot = Some(i);
                }
            }
        }
        Ok(st)
    }

    /// 直接把当前 DPI 档位切换到第 `index` 档（0 基），用于界面上的“切换”按钮。
    /// 会先确认该档已启用；若鼠标处于软件模式则自动切回板载模式。
    pub fn set_active_slot(&self, index: u8) -> Result<SlotSwitch, String> {
        let ob_idx = self
            .fidx(F_ONBOARD_PROFILES)
            .ok_or("设备不支持板载配置（0x8100），无法切换 DPI 档位")?;
        if index as usize >= DPI_SLOTS {
            return Err("档位索引超出范围".into());
        }
        let info = self
            .call(F_ONBOARD_PROFILES, OB_GET_INFO, &[])
            .map_err(|e| format!("读取板载配置信息失败：{e}"))?;
        let size = be16(info[7], info[8]) as usize;
        if !(64..=1024).contains(&size) {
            return Err(format!("设备返回了异常的板载扇区大小：{size}"));
        }
        let mode = self
            .call(F_ONBOARD_PROFILES, OB_GET_MODE, &[])
            .map_err(|e| format!("读取板载模式失败：{e}"))?[0];
        if mode != MODE_ONBOARD {
            self.call(F_ONBOARD_PROFILES, OB_SET_MODE, &[MODE_ONBOARD])
                .map_err(|e| format!("切换到板载模式失败：{e}"))?;
            std::thread::sleep(Duration::from_millis(150));
        }
        let (sector, _) = self.read_profile_sector(ob_idx, size)?;
        let slots = parse_slots(&sector);
        let want = slots[index as usize];
        if want == 0 {
            return Err(format!(
                "第 {} 档已关闭，请先给它设置 DPI 并点击“写入到鼠标”",
                index + 1
            ));
        }
        self.call(F_ONBOARD_PROFILES, OB_SET_CURRENT_DPI_INDEX, &[index])
            .map_err(|e| format!("切换 DPI 档位失败：{e}"))?;
        std::thread::sleep(Duration::from_millis(80));
        let mut current = self.read_current_dpi().map(|(c, _)| c).unwrap_or(0);
        if current != want {
            // 少数固件切换索引后不立即刷新当前 DPI，再补一次 0x2201 设置
            let _ = self.call(
                F_ADJUSTABLE_DPI,
                DPI_SET,
                &[0, (want >> 8) as u8, want as u8],
            );
            std::thread::sleep(Duration::from_millis(80));
            current = self.read_current_dpi().map(|(c, _)| c).unwrap_or(current);
        }
        let actual = self
            .call(F_ONBOARD_PROFILES, OB_GET_CURRENT_DPI_INDEX, &[])
            .ok()
            .map(|p| p[0])
            .filter(|&i| (i as usize) < DPI_SLOTS)
            .unwrap_or(index);
        Ok(SlotSwitch {
            index: actual,
            current_dpi: current,
        })
    }

    /// 诊断：打印原始回复，便于排查固件差异。
    pub fn dump_diag(&self) {
        println!("设备索引: {}  功能表: {:?}", self.index, self.features);
        for (feat, name) in [(F_BATTERY_STATUS, "0x1000"), (F_BATTERY_VOLTAGE, "0x1001")] {
            if let Some(fi) = self.fidx(feat) {
                match call(&self.dev, self.index, fi, 0, &[]) {
                    Ok(p) => println!("{name} fn0 -> {:02X?}", &p[..8]),
                    Err(e) => println!("{name} fn0 -> 错误: {e}"),
                }
            }
        }
        if let Some(fi) = self.fidx(F_ADJUSTABLE_DPI) {
            for (f, label) in [(0x00u8, "count"), (DPI_GET_LIST, "list"), (DPI_GET_CURRENT, "current")] {
                let params: &[u8] = if f == 0x00 { &[] } else { &[0, 0, 0] };
                match call(&self.dev, self.index, fi, f, params) {
                    Ok(p) => println!("0x2201 {label} -> {:02X?}", &p[..16]),
                    Err(e) => println!("0x2201 {label} -> 错误: {e}"),
                }
            }
        }
        if let Some(ob) = self.fidx(F_ONBOARD_PROFILES) {
            let info = match call(&self.dev, self.index, ob, OB_GET_INFO, &[]) {
                Ok(p) => {
                    println!("0x8100 getInfo -> {:02X?}", &p[..11]);
                    println!("  {}", info_fields(&p));
                    p
                }
                Err(e) => {
                    println!("0x8100 getInfo -> 错误: {e}");
                    return;
                }
            };
            let size = be16(info[7], info[8]) as usize;
            for (f, label) in [(OB_GET_MODE, "mode"), (OB_GET_CURRENT_DPI_INDEX, "dpi_index")] {
                match call(&self.dev, self.index, ob, f, &[]) {
                    Ok(p) => println!("0x8100 {label} -> {:02X?}", &p[..4]),
                    Err(e) => println!("0x8100 {label} -> 错误: {e}"),
                }
            }
            if (16..=1024).contains(&size) {
                for sector in [0x0000u16, 0x0001, 0x0101] {
                    match self.read_sector(ob, sector, size) {
                        Ok(data) => {
                            let stored = be16(data[size - 2], data[size - 1]);
                            let calc = crc_ccitt(&data[..size - 2]);
                            println!(
                                "扇区 0x{sector:04X} ({} 字节): 头16字节 {:02X?} 尾16字节 {:02X?}",
                                size,
                                &data[..16],
                                &data[size - 16..]
                            );
                            println!(
                                "  存储 CRC={stored:04X} 计算 CRC={calc:04X} {}",
                                if stored == calc { "✓ 匹配" } else { "✗ 不匹配" }
                            );
                            if sector != 0x0000 {
                                let s = parse_slots(&data);
                                println!("  档位={:?} 默认档位索引={} 切换档位索引={} 回报率字节={}", s, data[1], data[2], data[0]);
                            }
                        }
                        Err(e) => println!("扇区 0x{sector:04X} 读取失败: {e}"),
                    }
                }
            }
        }
    }

    /// 把 5 个 DPI 值写入板载配置（0 表示关闭该档），并让当前 DPI 立即切到默认档位的新值。
    pub fn set_dpi_slots(&self, values: [u16; DPI_SLOTS]) -> Result<DpiChange, String> {
        let ob_idx = self
            .fidx(F_ONBOARD_PROFILES)
            .ok_or("设备不支持板载配置（0x8100），无法保存 DPI 档位")?;

        if values.iter().all(|&v| v == 0) {
            return Err("至少需要设置一个 DPI 档位（0 表示关闭该档）".into());
        }

        // 1. 用设备返回的 DPI 列表校验输入（0 表示关闭，直接放行）
        let range = self.read_dpi_range()?;
        for (i, &v) in values.iter().enumerate() {
            if v != 0 && !range.is_valid(v) {
                let step = if range.step > 0 { range.step } else { 1 };
                return Err(format!(
                    "第 {} 档 DPI 值 {} 不受支持：设备支持 {}–{}，步进 {}",
                    i + 1,
                    v,
                    range.min,
                    range.max,
                    step
                ));
            }
        }

        // 2. 读取板载内存信息
        let info = self
            .call(F_ONBOARD_PROFILES, OB_GET_INFO, &[])
            .map_err(|e| format!("读取板载配置信息失败：{e}"))?;
        let size = be16(info[7], info[8]) as usize;
        if !(64..=1024).contains(&size) {
            return Err(format!("设备返回了异常的板载扇区大小：{size}"));
        }

        // 3. 板载配置只有在“板载模式”下才会生效；若当前是 G HUB 的软件模式则切换过来
        let mode = self
            .call(F_ONBOARD_PROFILES, OB_GET_MODE, &[])
            .map_err(|e| format!("读取板载模式失败：{e}"))?[0];
        let mut mode_switched = false;
        if mode != MODE_ONBOARD {
            self.call(F_ONBOARD_PROFILES, OB_SET_MODE, &[MODE_ONBOARD])
                .map_err(|e| format!("切换到板载模式失败：{e}"))?;
            mode_switched = true;
            std::thread::sleep(Duration::from_millis(150));
        }

        // 4. 读出原配置（以它为底稿，保留回报率、按键绑定、名称等其它字段）
        let (mut sector, from_rom) = self.read_profile_sector(ob_idx, size)?;

        // 5. 修改 DPI 档位并重算 CRC
        let patch = patch_sector_dpi(&mut sector, size, values);

        // 6. 写入用户配置扇区并确保目录扇区启用它
        self.write_sector(ob_idx, 0x0001, &sector, size)?;
        self.ensure_directory(ob_idx, size)?;

        // 7. 让当前档位切到默认档位（sector[1]），使新 DPI 立即生效
        let _ = self.call(F_ONBOARD_PROFILES, OB_SET_CURRENT_DPI_INDEX, &[patch.active_index]);
        std::thread::sleep(Duration::from_millis(80));

        // 8. 回读校验
        let verify = self.read_sector(ob_idx, 0x0001, size)?;
        if !crc_ok(&verify, size) {
            return Err("写入校验失败：回读的板载配置 CRC 不正确".into());
        }
        if verify[3..3 + 2 * DPI_SLOTS] != sector[3..3 + 2 * DPI_SLOTS] {
            return Err("写入校验失败：回读的 DPI 档位与写入值不一致".into());
        }

        // 9. 读取当前实际 DPI；若与期望不符，再尝试一次 0x2201 设置
        let expected = values[patch.active_index as usize];
        let mut current_dpi = self.read_current_dpi()?.0;
        if current_dpi != expected {
            let _ = self.call(
                F_ADJUSTABLE_DPI,
                DPI_SET,
                &[0, (expected >> 8) as u8, expected as u8],
            );
            std::thread::sleep(Duration::from_millis(80));
            current_dpi = self.read_current_dpi().map(|(c, _)| c).unwrap_or(current_dpi);
        }

        Ok(DpiChange {
            old_slots: patch.old_slots,
            new_slots: patch.new_slots,
            active_index: patch.active_index,
            current_dpi,
            current_matches: current_dpi == expected,
            mode_switched,
            default_index_fixed: patch.default_index_fixed,
            from_rom,
        })
    }
}

fn info_fields(p: &[u8]) -> String {
    format!(
        "{} {} {} {} {} {} {} {} {}",
        p[0], p[1], p[3], p[4], p[5], p[6], be16(p[7], p[8]), p[9], p[10]
    )
}

/// 读取 0x0005 Device Name（分段读取，每次最多 16 字节）。
fn read_name(dev: &HidDevice, idx: u8, feature_idx: u8) -> Option<String> {
    let p = call(dev, idx, feature_idx, NAME_GET_LENGTH, &[]).ok()?;
    let len = p[0] as usize;
    if len == 0 || len > 64 {
        return None;
    }
    let mut out: Vec<u8> = Vec::with_capacity(len);
    let mut guard = 0;
    while out.len() < len && guard < 8 {
        guard += 1;
        let p = call(dev, idx, feature_idx, NAME_GET_CHUNK, &[out.len() as u8]).ok()?;
        let chunk = parse_name_chunk(&p, len - out.len());
        if chunk.is_empty() {
            break;
        }
        out.extend_from_slice(&chunk);
    }
    out.truncate(len);
    let s = String::from_utf8_lossy(&out).trim_matches(char::from(0)).trim().to_string();
    if s.is_empty() || !s.chars().all(|c| c.is_ascii_graphic() || c == ' ') {
        None
    } else {
        Some(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_dpi_reply() -> [u8; 16] {
        // 传感器 0：200，范围标记(步进 50)，12000
        let mut p = [0u8; 16];
        p[0] = 0x00;
        p[1..3].copy_from_slice(&200u16.to_be_bytes());
        p[3..5].copy_from_slice(&(0xE000u16 | 50).to_be_bytes());
        p[5..7].copy_from_slice(&12000u16.to_be_bytes());
        p
    }

    #[test]
    fn dpi_list_range_is_parsed() {
        let r = parse_dpi_list(&sample_dpi_reply()).unwrap();
        assert_eq!(r.min, 200);
        assert_eq!(r.max, 12000);
        assert_eq!(r.step, 50);
        assert!(r.is_valid(200));
        assert!(r.is_valid(400));
        assert!(r.is_valid(1600));
        assert!(r.is_valid(12000));
        assert!(!r.is_valid(225));
        assert!(!r.is_valid(100));
        assert!(!r.is_valid(12100));
    }

    #[test]
    fn dpi_list_explicit_values_only() {
        let mut p = [0u8; 16];
        p[1..3].copy_from_slice(&400u16.to_be_bytes());
        p[3..5].copy_from_slice(&800u16.to_be_bytes());
        p[5..7].copy_from_slice(&1600u16.to_be_bytes());
        let r = parse_dpi_list(&p).unwrap();
        assert_eq!(r.step, 0);
        assert!(r.is_valid(800));
        assert!(!r.is_valid(1200));
        assert!(!r.is_valid(200));
    }

    fn sample_sector() -> Vec<u8> {
        let size = 255;
        let mut s = vec![0u8; size];
        s[0] = 0x01; // 回报率 1ms
        s[1] = 0x02; // 默认档位：第 3 档（0 基）
        s[2] = 0x01; // DPI-shift 目标
        let old = [400u16, 800, 1600, 3200, 6400];
        for (i, v) in old.iter().enumerate() {
            let le = v.to_le_bytes();
            s[3 + 2 * i] = le[0];
            s[4 + 2 * i] = le[1];
        }
        s[0x20] = 0xAA; // 假装是按键绑定数据，验证不会被改动
        s[0x60] = 0xBB;
        let crc = crc_ccitt(&s[..size - 2]);
        s[size - 2] = (crc >> 8) as u8;
        s[size - 1] = crc as u8;
        s
    }

    #[test]
    fn patch_writes_all_five_slots() {
        let size = 255;
        let mut s = sample_sector();
        assert!(crc_ok(&s, size));
        let res = patch_sector_dpi(&mut s, size, [400, 800, 1200, 3200, 6400]);
        assert_eq!(res.old_slots, [400, 800, 1600, 3200, 6400]);
        assert_eq!(res.new_slots, [400, 800, 1200, 3200, 6400]);
        assert_eq!(res.active_index, 2);
        assert!(!res.default_index_fixed);
        // 其它字段原样保留
        assert_eq!(s[0], 0x01);
        assert_eq!(s[0x20], 0xAA);
        assert_eq!(s[0x60], 0xBB);
        // CRC 已更新且有效
        assert!(crc_ok(&s, size));
        // 小端存储：第 5 档在偏移 3+2*4=11
        assert_eq!(&s[3..5], &400u16.to_le_bytes());
        assert_eq!(&s[5..7], &800u16.to_le_bytes());
        assert_eq!(&s[11..13], &6400u16.to_le_bytes());
    }

    #[test]
    fn patch_can_disable_slots_with_zero() {
        let size = 255;
        let mut s = sample_sector();
        // 默认档位是第 3 档（索引 2），这次把它关闭（0）
        let res = patch_sector_dpi(&mut s, size, [400, 800, 0, 3200, 0]);
        assert_eq!(res.new_slots, [400, 800, 0, 3200, 0]);
        assert!(res.default_index_fixed);
        assert_eq!(res.active_index, 0); // 回退到第一个启用的档位
        assert_eq!(s[1], 0);
        assert_eq!(s[2], 1); // 原切换目标（第 2 档 800）仍启用，保持不变
        assert!(crc_ok(&s, size));
    }

    #[test]
    fn patch_fixes_switch_target_when_disabled() {
        let size = 255;
        let mut s = sample_sector();
        s[1] = 0; // 默认档位：第 1 档
        s[2] = 4; // 切换目标：第 5 档（本次关闭）
        let res = patch_sector_dpi(&mut s, size, [400, 800, 1600, 3200, 0]);
        assert_eq!(res.active_index, 0);
        assert!(!res.default_index_fixed);
        assert_eq!(s[2], 0); // 切换到默认档位
        assert!(crc_ok(&s, size));
    }

    #[test]
    fn corrupted_sector_fails_crc() {
        let size = 255;
        let mut s = sample_sector();
        assert!(crc_ok(&s, size));
        s[5] ^= 0x01;
        assert!(!crc_ok(&s, size));
    }

    #[test]
    fn name_chunk_supports_both_layouts() {
        // [count, chars...] 布局
        let mut a = [0u8; 16];
        a[0] = 4;
        a[1..5].copy_from_slice(b"G304");
        assert_eq!(parse_name_chunk(&a, 4), b"G304".to_vec());
        // [chars...] 布局
        let mut b = [0u8; 16];
        b[..4].copy_from_slice(b"G304");
        assert_eq!(parse_name_chunk(&b, 4), b"G304".to_vec());
    }
}
