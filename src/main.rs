//! g304ctl — 罗技 G304 轻量 HID++ 2.0 驱动（电量 / 当前 DPI / 五档 DPI）
//! 不依赖 G HUB / LGS，也不依赖任何第三方 crate。
//!
//! 无参数运行（例如双击 exe）会打开图形界面；带子命令运行则是命令行工具。

mod autostart;
mod crc;
mod gui;
mod hidpp;
mod notify;
mod winhid;

use hidpp::{DpiChange, Mouse, Status, DPI_SLOTS};
use std::process::ExitCode;

#[link(name = "kernel32")]
extern "system" {
    fn FreeConsole() -> i32;
    fn GetConsoleProcessList(process_list: *mut u32, count: u32) -> u32;
}

#[link(name = "user32")]
extern "system" {
    fn MessageBoxW(hwnd: *mut core::ffi::c_void, text: *const u16, caption: *const u16, kind: u32) -> i32;
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        // 无参数：打开图形界面（解决“双击闪退”）
        return launch_gui(false);
    }
    // --tray / --silent：开机自启用，静默启动到系统托盘，不打开主界面
    if args.len() == 1 && matches!(args[0].as_str(), "--tray" | "-tray" | "tray" | "--silent" | "--minimized") {
        return launch_gui(true);
    }
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("\n[错误] {msg}");
            ExitCode::from(1)
        }
    }
}

/// 启动图形界面。双击启动（控制台窗口只属于本进程）时先释放控制台，避免界面后面挂着一个黑框；
/// 若从已有的终端里运行 `g304ctl`，则保留那个终端窗口。
/// `start_hidden = true` 时只显示托盘图标，主窗口保持隐藏（开机自启的静默模式）。
fn launch_gui(start_hidden: bool) -> ExitCode {
    let mut pids = [0u32; 4];
    let count = unsafe { GetConsoleProcessList(pids.as_mut_ptr(), 4) };
    let detached = count <= 1;
    if detached {
        unsafe {
            FreeConsole();
        }
    }
    match gui::run(start_hidden) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            if detached {
                // 控制台已释放，用弹窗告知错误
                let text: Vec<u16> = format!("图形界面启动失败：{e}\0").encode_utf16().collect();
                let caption: Vec<u16> = "g304ctl\0".encode_utf16().collect();
                unsafe {
                    MessageBoxW(std::ptr::null_mut(), text.as_ptr(), caption.as_ptr(), 0x10);
                }
            } else {
                eprintln!("图形界面启动失败：{e}");
            }
            ExitCode::from(1)
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let first = args.first().map(String::as_str).unwrap_or("status");
    match first {
        "gui" | "界面" => gui::run(false),
        "autostart" | "开机启动" => cmd_autostart(&args[1..]),
        "status" | "info" | "电量" => cmd_status(),
        "dpi" | "档位" | "set-dpi" => {
            if args.len() == 1 {
                cmd_status()
            } else {
                cmd_set_dpi(&args[1..])
            }
        }
        "slot" | "切换档位" => cmd_set_slot(&args[1..]),
        "help" | "-h" | "--help" | "/?" => {
            print_help();
            Ok(())
        }
        "version" | "-V" | "--version" => {
            println!("g304ctl {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "diag" => {
            let mouse = Mouse::open()?;
            mouse.dump_diag();
            Ok(())
        }
        "toast" | "通知" => {
            let title = args.get(1).map(String::as_str).unwrap_or("G304 鼠标电量低");
            let body = args.get(2).map(String::as_str).unwrap_or("电量仅剩 5%，请及时更换电池。");
            notify::show_toast(title, body)?;
            println!("已发送系统通知：{title} — {body}");
            Ok(())
        }
        other => Err(format!(
            "未知命令 “{other}”。运行 `g304ctl help` 查看用法；不带参数运行可打开图形界面。"
        )),
    }
}

fn cmd_status() -> Result<(), String> {
    let mouse = Mouse::open()?;
    let st = mouse.read_status()?;
    print_status(&mouse, &st);
    Ok(())
}

fn battery_bar(percent: u8) -> String {
    let filled = ((percent as usize * 10 + 50) / 100).min(10);
    format!("[{}{}]", "#".repeat(filled), "-".repeat(10 - filled))
}

fn slot_text(v: u16) -> String {
    if v == 0 {
        "关闭".to_string()
    } else {
        v.to_string()
    }
}

fn print_status(mouse: &Mouse, st: &Status) {
    println!("设备      : {}  ({})", st.name, mouse.transport_label());

    match (st.battery_percent, st.battery_voltage_mv) {
        (Some(p), _) => println!(
            "电量      : {}%  {}{}",
            p,
            battery_bar(p),
            if st.charging { "  充电中" } else { "" }
        ),
        (None, Some(mv)) => println!("电量      : 设备未提供百分比（电池电压 {} mV）", mv),
        _ => println!("电量      : 读取失败"),
    }

    // 只有板载模式（0x01）下“当前档位”才有意义
    let active = if st.onboard_mode == Some(1) {
        st.active_slot
    } else {
        None
    };

    match active {
        Some(i) => println!("当前 DPI  : {}  （第 {} 档）", st.dpi_current, i + 1),
        None => println!("当前 DPI  : {}", st.dpi_current),
    }

    if st.slots_ok {
        println!("DPI 档位  :");
        for i in 0..DPI_SLOTS {
            let mark = if active == Some(i as u8) { "  ← 当前" } else { "" };
            println!("    {}. {:<6}{}", i + 1, slot_text(st.slots[i]), mark);
        }
        if st.slots_from_rom {
            println!("    注：用户配置 CRC 无效，以上为出厂配置");
        }
    } else {
        println!("DPI 档位  : 读取失败（设备可能不支持板载配置）");
    }

    match st.onboard_mode {
        Some(1) => println!("板载模式  : 已启用（DPI 键按板载档位循环）"),
        Some(2) => println!(
            "板载模式  : 已关闭（当前为 G HUB 软件模式；运行 `g304ctl dpi ...` 会自动切回板载模式）"
        ),
        Some(o) => println!("板载模式  : 未知状态 0x{:02X}", o),
        None => {}
    }
    if st.dpi_min != 0 {
        let step = if st.dpi_step > 0 { st.dpi_step } else { 1 };
        println!("DPI 范围  : {}–{}，步进 {}", st.dpi_min, st.dpi_max, step);
    }
}

fn print_slots_line(label: &str, slots: &[u16; DPI_SLOTS]) {
    let parts: Vec<String> = slots.iter().map(|&v| slot_text(v)).collect();
    println!("{:<9} : {}", label, parts.join(" / "));
}

fn cmd_set_dpi(args: &[String]) -> Result<(), String> {
    if args.is_empty() || args.len() > DPI_SLOTS {
        return Err(format!(
            "需要 1–{DPI_SLOTS} 个 DPI 值，例如：g304ctl dpi 400 800 1200 3200 6400（0 表示关闭该档；收到 {} 个参数）",
            args.len()
        ));
    }
    let mut values = [0u16; DPI_SLOTS];
    for (i, s) in args.iter().enumerate() {
        let v: u16 = s
            .parse()
            .map_err(|_| format!("“{s}” 不是有效的 DPI 数值（应为 0–65535 的整数）"))?;
        values[i] = v;
    }
    if values.iter().all(|&v| v == 0) {
        return Err("至少需要设置一个 DPI 档位（0 表示关闭该档）".into());
    }

    let mouse = Mouse::open()?;
    println!("设备      : {}  ({})", mouse.name, mouse.transport_label());
    println!("正在写入板载配置…");
    let ch: DpiChange = mouse.set_dpi_slots(values)?;

    print_slots_line("原档位", &ch.old_slots);
    print_slots_line("新档位", &ch.new_slots);
    println!("写入结果  : 已写入板载内存并通过回读校验 ✓");
    if ch.mode_switched {
        println!("           已将鼠标从软件模式切换为板载模式");
    }
    if ch.from_rom {
        println!("           原用户配置无效，已基于出厂配置重建");
    }
    if ch.default_index_fixed {
        println!(
            "           原默认档位指向已关闭的档位，已改为第 {} 档",
            ch.active_index + 1
        );
    }
    if ch.current_matches {
        println!(
            "当前 DPI  : {}  （第 {} 档）",
            ch.current_dpi,
            ch.active_index + 1
        );
    } else {
        println!(
            "当前 DPI  : {}  （期望 {}，尚未立即生效：按一下 DPI 键或重新开关鼠标即可）",
            ch.current_dpi, ch.new_slots[ch.active_index as usize]
        );
    }
    println!();
    println!("提示：按鼠标上的 DPI 键即可在已启用的档位之间循环切换。");
    Ok(())
}

fn cmd_autostart(args: &[String]) -> Result<(), String> {
    let action = args.first().map(String::as_str).unwrap_or("status");
    match action {
        "status" | "状态" | "" => {
            match autostart::query_command() {
                Some(cmd) => {
                    println!("开机自启  : 已开启");
                    println!("启动命令  : {cmd}");
                    println!("说明      : 开机后静默启动到系统托盘（不打开主界面），后台监控电量");
                }
                None => println!("开机自启  : 未开启"),
            }
            Ok(())
        }
        "on" | "开" | "enable" => {
            autostart::enable()?;
            println!("已开启开机自启：开机后会静默启动到系统托盘（不打开主界面），继续监控鼠标电量。");
            Ok(())
        }
        "off" | "关" | "disable" => {
            autostart::disable()?;
            println!("已关闭开机自启。");
            Ok(())
        }
        other => Err(format!("未知参数 “{other}”，用法：g304ctl autostart [on|off|status]")),
    }
}

fn cmd_set_slot(args: &[String]) -> Result<(), String> {
    let first = args
        .first()
        .ok_or("需要档位编号 1–5，例如：g304ctl slot 3")?;
    let n: usize = first
        .parse()
        .map_err(|_| format!("“{first}” 不是有效的档位编号（应为 1–5）"))?;
    if !(1..=DPI_SLOTS).contains(&n) {
        return Err(format!("档位编号必须在 1–{DPI_SLOTS} 之间"));
    }
    let mouse = Mouse::open()?;
    let sw = mouse.set_active_slot((n - 1) as u8)?;
    println!(
        "已切换到第 {} 档：当前 DPI = {}  （{}）",
        sw.index + 1,
        sw.current_dpi,
        mouse.transport_label()
    );
    Ok(())
}

fn print_help() {
    println!(
        "g304ctl {} — 罗技 G304 轻量 HID++ 驱动（无需 G HUB / LGS）

用法:
  g304ctl [gui]                 打开图形界面（直接双击 exe 也是打开界面）
  g304ctl --tray                静默启动到系统托盘（不打开主界面，开机自启用）
  g304ctl autostart [on|off|status]
                                开启/关闭/查看开机自启（写入当前用户的 Run 启动项）
  g304ctl status                查看状态：电量、当前 DPI、五档 DPI
  g304ctl dpi <1> <2> <3> <4> <5>
                                设置 DPI 档位并写入板载内存（可只给 1–5 个值，
                                写 0 表示关闭该档），例如:
                                  g304ctl dpi 400 800 1200 3200 6400
  g304ctl slot <1-5>            直接把当前 DPI 切换到第 N 档（等同于点界面上的“切换”）
  g304ctl help                  显示本帮助
  g304ctl version               显示版本
  g304ctl diag                  打印原始协议数据（排障用）
  g304ctl toast [标题] [内容]   发送一条系统通知（测试用）

说明:
  · 鼠标可通过 LIGHTSPEED 接收器或 USB 数据线连接，程序会自动识别；
  · G304 有 5 个 DPI 档位槽，0 表示关闭该档；写入后按 DPI 键在启用的档位间循环；
  · 写入时会自动启用“板载模式”，并让当前档位立即生效；
  · 图形界面下：关闭窗口会最小化到系统托盘（右键托盘图标可显示/刷新/退出）；
    点击档位右侧按钮可直接切换 DPI；按鼠标 DPI 键切换档位时界面会自动同步；
    电量低于 10% 时发送 Windows 系统通知；
    勾选界面上的“开机自启（静默到托盘）”后，开机时只启动到托盘、不弹主界面，
    在后台继续监控电量（等价于运行 `g304ctl --tray`）；
  · 鼠标休眠时首次通信可能失败，移动一下鼠标后重试即可。",
        env!("CARGO_PKG_VERSION")
    );
}
