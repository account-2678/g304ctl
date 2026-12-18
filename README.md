# g304ctl — 罗技 G304 极简开源驱动（GUI + CLI）

用 Rust 写的 G304 专用小工具，直接通过 HID++ 2.0 协议和鼠标对话，**不需要安装 G HUB / LGS**，
没有任何第三方 crate 依赖。单个 exe 约 420 KB（含内嵌的多尺寸应用图标）。

功能：

1. **看鼠标电量**
2. **看当前 DPI**（以及当前处于第几档）
3. **设置 5 档 DPI 的值**（写入鼠标板载内存，断电不丢，按 DPI 键在启用的档位间循环）
4. **关闭窗口 → 最小化到系统托盘**，托盘右键菜单：显示主界面 / 刷新状态 / 退出
5. **在界面上点击某档的“切换”按钮即可直接切换 DPI**（不用去按鼠标上的 DPI 键）
6. **实时同步**：按鼠标上的 DPI 键切换档位时，界面约 0.6 秒内自动更新
7. **低电量通知**：电量低于 10% 时通过 Windows 11 官方通知（WinRT Toast）提醒，同一低电状态只提醒一次
8. **开机自启（静默到托盘）**：界面上一键勾选，开机后不弹主界面、只驻留托盘继续监控电量
9. **内存占用小**：可见窗口时专用内存约 3 MB，隐藏到托盘后工作集约 0.5 MB

## 使用

### 图形界面（双击 `g304ctl.exe` 即可）

- 双击 `g304ctl.exe` 直接打开“G304 控制台”窗口，不再闪退；从终端运行 `g304ctl` 或
  `g304ctl gui` 同样打开界面。
- 界面显示：设备名与连接方式、电量百分比与电量条、当前 DPI 与所在档位、支持的 DPI 范围，
  以及 5 个 DPI 档位输入框。每行右侧是档位按钮：
  - **“切换”**：点击后立即把鼠标当前 DPI 切到这一档（写入板载模式，并回读确认）；
  - **“● 当前”**：当前正在使用的档位（不可点）；
  - **“已关闭”**：该档 DPI 为 0/留空（不可点）。
- 修改任意档位后点 **“写入到鼠标”**（或按回车），写入板载内存并回读校验，底部状态行给出结果；
  某档**留空或填 0 表示关闭该档**；点 **“刷新”** 重新读取鼠标状态。
- **实时同步**：后台每 600 ms 轻量轮询一次当前 DPI / 当前档位 / 电量。按鼠标 DPI 键切换档位时，
  界面的大号 DPI、档位按钮与状态行（“已同步：当前处于第 N 档（X DPI）”）会自动更新，无需手动刷新。
- **关闭到托盘**：点窗口右上角 × 只是隐藏窗口，程序继续在托盘运行并同步状态；左键单击托盘图标恢复窗口；
  右键托盘图标弹出菜单（顶部一行显示“G304 控制台 · 电量 90% · 1200 DPI（第 3 档）”），
  可选“显示主界面 / 刷新状态 / 退出”，只有点 **“退出”** 才真正结束进程。
- **低电量通知**：电量低于 10%（G304 电量以 5% 为步进，实际在 5% 时触发，且不在充电时）会弹出
  Windows 11 系统通知“G304 鼠标电量低 — 电量仅剩 5%，请及时更换电池。”；同一次低电状态只提醒一次，
  电量回到 10% 以上后再次低于阈值会重新提醒。
- **开机自启（静默到托盘）**：界面底部“写入到鼠标 / 刷新”右侧有复选框 **“开机自启（静默到托盘）”**，
  勾选后会在 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 写入启动项
  `G304Ctl = "<exe 完整路径>" --tray`（当前用户，无需管理员权限）。开机后程序以 `--tray` 参数
  **静默启动**：不显示主窗口，只在托盘区放一个图标，同时后台照常轮询电量与当前 DPI，
  电量低于 10% 时照常弹出系统通知；单击托盘图标才会打开主界面。取消勾选即删除启动项。
  如果之后移动了 exe 位置，下次运行时勾选框初始化会自动把启动项路径更新为当前位置。
- 窗口按系统 DPI 缩放（175% 缩放下实测布局正常），支持 Tab 切换、回车写入。
- **应用图标**：蓝色圆角徽章 + 白色游戏鼠标剪影（滚轮、双侧键、DPI 指示灯条），同时用于
  资源管理器里的 exe 文件图标、任务栏 / Alt+Tab 图标、窗口标题栏图标和系统托盘图标；
  图标资源内嵌在 exe 里（16/20/24/32/40/48/64/128/256 共 9 个尺寸，随 DPI 自动选最清晰的一档），
  系统通知里的应用图标也取自 exe。
- 启动时若鼠标正在休眠，界面会显示“等待鼠标响应…”并在鼠标醒来后**自动补读**，无需手动刷新。

### 命令行（适合脚本或终端用户）

```text
g304ctl                          打开图形界面（同双击）
g304ctl --tray                   静默启动到系统托盘（不打开主界面，开机自启用）
g304ctl autostart on|off|status  开启 / 关闭 / 查看开机自启（当前用户 Run 启动项）
g304ctl status                   查看状态：电量、当前 DPI、五档 DPI
g304ctl dpi 400 800 1200 3200 6400
                                 设置 DPI 档位并写入板载内存
                                 （可只给 1–5 个值，0 表示关闭该档）
g304ctl slot 3                   直接把当前 DPI 切换到第 3 档（等同界面的“切换”按钮）
g304ctl toast 标题 内容          发送一条 Windows 系统通知（测试通知通道用）
g304ctl help / version / diag    帮助 / 版本 / 原始协议数据（排障）
```

命令行示例（实测）：

```text
> g304ctl status
设备      : G304 Lightspeed Wireless Gaming Mouse  (LIGHTSPEED 接收器 · 通道 1)
电量      : 90%  [#########-]
当前 DPI  : 1200  （第 3 档）
DPI 档位  :
    1. 400
    2. 800
    3. 1200    ← 当前
    4. 1600
    5. 3200
板载模式  : 已启用（DPI 键按板载档位循环）
DPI 范围  : 200–12000，步进 50
```

## 实现要点

传输：HID++ 2.0 长报文（report ID `0x11`，共 20 字节）
`[0x11, 设备索引, 功能索引, 功能号|0x08, 参数...]`；接收器下鼠标在通道 1–6，USB 数据线直连为 `0xFF`，
程序会自动枚举并探测。鼠标休眠时会吞掉第一个包，接收器忙时回错误码 `0x08`，均已做重试。

| 功能 | 用途 | 用到的 HID++ 功能 |
| --- | --- | --- |
| 设备名 | 显示型号 | `0x0005` Device Name |
| 电量 | 电量百分比 | `0x1000` Battery Status，功能 0 → `[电量%, 下一档%, 状态位]` |
| DPI | 范围 / 当前值 | `0x2201` Adjustable DPI：`0x00` 传感器数、`0x10` 支持的 DPI 列表、`0x20` 当前 DPI（当前值 + 默认值）、`0x30` 设置当前 DPI |
| 五档 DPI | 读取 / 写入 | `0x8100` Onboard Profiles：`0x00` getInfo、`0x10/0x20` 切换/查询板载模式、`0x50` 读扇区、`0x60/0x70/0x80` 写扇区、`0xB0/0xC0` 当前/设置 DPI 档位索引 |

板载配置（G402 内存模型）：

- 用户配置扇区 `0x0001`，扇区大小 255 字节；偏移 `0x03` 起是 5 个小端 u16 的 DPI 值（`0` 表示该档关闭），
  末尾 2 字节为大端 CRC-CCITT（初值 `0xFFFF`）；
- 本工具只改 DPI 相关字节（5 个档位 + 修正指向已关闭档位的默认档位/切换档位索引）并重算 CRC，
  回报率、按键绑定、配置名称等其它字节原样保留；
- 写入前若鼠标处于 G HUB 的“软件模式”，会自动切到“板载模式”，写入后把当前档位切到默认档位并回读校验；
- 每个非零 DPI 值都会按设备返回的列表校验（G304 为 200–12000、步进 50），非法值直接拒绝、不会写入；
- 实测 G304 出厂扇区 `0x0101` 末尾 CRC 为 `0xFFFF`（不校验），用户配置损坏时会基于它重建。

### 界面、托盘、通知与内存优化

- **界面**：纯 Win32（`user32` + `gdi32` + `shell32`，静态链接）手写窗口、标准控件与 GDI 自绘电量条。
  所有 HID 操作（完整读取、写入板载内存、切换档位、后台轮询）都放在小栈（256 KB）后台线程里，
  通过 `PostMessageW` 回到界面线程；一个全局互斥锁串行化所有 HID 访问，避免请求互相串包。
- **实时同步**：常驻“监视线程”持有设备句柄，每 600 ms 调 `poll_state()` 只读 4 个短报文
  （当前 DPI、电量、板载模式、当前档位索引，超时 600 ms / 重试 1 次，鼠标休眠时不至于长时间阻塞），
  状态有变化才推给界面；连续失败 4 次丢弃句柄，鼠标醒来后重新枚举并自动补读完整状态。
- **点击切换档位**：`set_active_slot()` 先读扇区确认该档已启用（`0` 则拒绝），必要时自动切回板载模式，
  发 `0x8100 0xC0` 设置当前档位索引，回读当前 DPI；若固件未立即刷新则补发一次 `0x2201 0x30`。
- **托盘**：`Shell_NotifyIconW`（NIM_ADD / NIM_MODIFY / NIM_DELETE），回调消息 `WM_APP+3`；
  `WM_CLOSE` 改为 `ShowWindow(SW_HIDE)`；右键菜单用 `CreatePopupMenu` + `TrackPopupMenuEx`
  （先 `SetForegroundWindow`、弹出后补 `WM_NULL`，点击别处菜单才会正常消失）；
  监听 `TaskbarCreated` 广播，资源管理器重启后自动重新添加托盘图标；托盘提示随电量/DPI 实时更新。
- **系统通知（WinRT Toast，无第三方库）**：运行时动态加载 `combase.dll` 解析
  `RoInitialize` / `RoGetActivationFactory` / `RoActivateInstance` / `WindowsCreateString` /
  `WindowsDeleteString`，按虚表索引直接调用
  `Windows.Data.Xml.Dom.XmlDocument`（`IXmlDocumentIO::LoadXml`）、
  `Windows.UI.Notifications.ToastNotification`（`IToastNotificationFactory::CreateToastNotification`）、
  `Windows.UI.Notifications.ToastNotificationManager`（`CreateToastNotifierWithId` → `IToastNotifier::Show`）。
  未打包桌面应用发 Toast 需要 AUMID，程序会自动在
  `HKCU\Software\Classes\AppUserModelId\G304Ctl.Desktop` 写入 `DisplayName`（“G304 控制台”）和
  `IconUri`（exe 路径）；若 WinRT 调用失败则降级为托盘气泡提醒。
- **图标资源（无 windres 也能内嵌图标）**：`tools/make_icon.py` 用 Pillow 以 2048px 超采样绘制
  `assets/icon.png` 并手写生成多尺寸 `assets/g304ctl.ico`（小尺寸 32 位 BMP、128/256 用 PNG 压缩）；
  `build.rs` 把 ICO 转成含 `.rsrc` 段的 COFF 对象（RT_ICON 每条一个资源、RT_GROUP_ICON ID=1，
  数据项 `OffsetToData` 用 `IMAGE_REL_AMD64_ADDR32NB` 重定位），通过 `cargo:rustc-link-arg` 交给
  rust-lld 链接进 exe。界面里用 `LoadImageW(hinstance, MAKEINTRESOURCE(1), IMAGE_ICON, ...)` 按
  `SM_CXICON/SM_CXSMICON` 加载大/小图标，设置窗口类图标并 `WM_SETICON`，托盘复用同一小图标。
- **开机自启**：`src/autostart.rs` 用 `RegOpenKeyExW` / `RegSetValueExW` / `RegDeleteValueW` 维护
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 下的 `G304Ctl` 值（类型 `REG_SZ`，内容为
  `"<exe>" --tray`）；界面复选框（`BS_AUTOCHECKBOX`）初始化时读取注册表状态，勾选/取消即写入/删除，
  失败时自动恢复勾选状态并在状态行提示错误。`main()` 识别 `--tray` 后调用 `gui::run(true)`，
  `gui::run` 跳过 `ShowWindow` 只创建隐藏窗口、添加托盘图标并启动轮询线程，因此不会弹出主界面。
- **内存优化**（针对原来“占用 24 MB”的问题）：
  - 界面只有数字输入框，启动时调用 `ImmDisableIME(-1)` 并对每个输入框 `ImmAssociateContext(hwnd, NULL)`，
    阻止系统把中文输入法（测试机上的搜狗拼音，约 30 MB 动态库）注入本进程——这是之前内存偏大的主因；
  - 收发报文改用栈上 `[u8; 64]` 缓冲，去掉每次 HID 收发的堆分配；
  - 后台线程栈从默认 1 MB 降到 256 KB；
  - 隐藏到托盘时调用 `SetProcessWorkingSetSize(-1, -1)` 收回工作集。
  - 实测（测试机 2880×1800 @175%，Windows 11）：窗口可见时工作集 15.8 MB、**专用提交内存 2.9 MB**、
    句柄 189 个；隐藏到托盘后工作集 0.45 MB、提交 2.9 MB。禁用输入法前同一界面工作集 68.5 MB、
    提交 39 MB（其中搜狗输入法注入占大头）。

双击不闪退：无参数运行时进入 GUI 模式；若控制台窗口只属于本进程（资源管理器双击的情况），
先 `FreeConsole()` 释放黑框再显示窗口，从已有终端启动时则保留终端。窗口关闭只隐藏到托盘，
在托盘菜单点“退出”才真正结束进程。

## 目录结构

```text
g304ctl/
├─ Cargo.toml            零依赖；release 配置 opt-level="z" + LTO + strip
├─ .cargo/config.toml    指定 rust-lld 链接（GNU ld 不支持中文路径）
├─ build.rs              把 assets/g304ctl.ico 打包成 COFF 资源对象并传给链接器
├─ build.bat             一键编译并复制 exe 到根目录
├─ g304ctl.exe           编译好的可执行文件（约 415 KB，内嵌图标）
├─ assets/
│  ├─ g304ctl.ico        多尺寸应用图标（9 个尺寸）
│  ├─ icon.png           1024px 图标预览
│  └─ icon_sheet.png     各尺寸放大对比（检查小尺寸辨识度用）
├─ tools/
│  └─ make_icon.py       图标绘制脚本（Pillow，零额外依赖）
└─ src/
   ├─ main.rs            入口：无参数进 GUI；--tray 静默进托盘；命令行子命令与输出
   ├─ gui.rs             原生 Win32 图形界面 + 系统托盘 + 实时轮询 + 低电量触发 + 开机自启勾选
   ├─ autostart.rs       开机自启：读写 HKCU Run 启动项（"<exe>" --tray）
   ├─ notify.rs          WinRT Toast 系统通知（动态调用 combase，自动注册 AUMID）
   ├─ hidpp.rs           HID++ 2.0 协议：设备探测、电量、DPI、板载配置、轻量轮询 + 单元测试
   ├─ winhid.rs          Win32 HID：SetupDi 枚举、带超时的 OVERLAPPED 读写
   └─ crc.rs             CRC-CCITT（板载配置校验）
```

重新生成图标（改颜色/造型后）：

```powershell
python tools/make_icon.py   # 重新生成 assets/g304ctl.ico 与预览图
cargo build --release       # build.rs 自动把新图标打进 exe
```

## 编译与测试

需要 Rust stable（GNU 工具链，目标 `x86_64-pc-windows-gnu`），无需 MSVC / Windows SDK / C 编译器；
`cargo` 需在 PATH 中（rustup 默认安装到 `%USERPROFILE%\.cargo\bin`）。在项目根目录下执行：

```text
cargo test            # 9 个单元测试：CRC、DPI 列表解析、5 档改写、索引修正、CRC 破坏检测等
cargo build --release # 产物 target\release\g304ctl.exe
```

也可以直接运行 `build.bat`（编译并把 exe 复制到工程根目录）。
Win32 API 的用法：`kernel32` / `user32` / `gdi32` / `shell32` / `advapi32` 静态链接，
`hid.dll` / `setupapi.dll` / `imm32.dll` / `combase.dll` 运行时通过 `LoadLibraryW` + `GetProcAddress`
动态解析，因此不需要任何 `.lib` 导入库。

## 实测记录（G304 + LIGHTSPEED 接收器）

- `status`：识别为 G304，电量 90%，当前 DPI 1200（第 3 档），档位 400/800/1200/1600/3200；
- CLI 写入 `400 800 1600 3200`：回读校验通过，当前 DPI 立即变 1600；随后恢复原值；
- GUI：启动后正常显示；在第 5 档填入 6400 并点击“写入到鼠标”，状态行绿色提示
  “已写入板载内存并通过回读校验 ✓”，CLI 独立读取确认写入结果；
- GUI：清空全部输入框点写入 → 红色提示“请至少填写一个 DPI 档位”；点“刷新”恢复显示；
- 点击第 5 档“切换”按钮 → 2 秒内鼠标当前 DPI 变为 3200（第 5 档），界面按钮与状态行同步更新；
- 用 `g304ctl slot 3` 从外部切换（模拟按鼠标 DPI 键）→ 约 1 秒内界面自动更新为 1200 / 第 3 档，
  状态行显示“已同步：当前处于第 3 档（1200 DPI）”，无需手动刷新；
- 点关闭 → 窗口隐藏、进程保留（WS 0.45 MB）；左键单击托盘图标恢复窗口；右键托盘图标弹出菜单
  “G304 控制台 · 电量 90% · 1200 DPI（第 3 档）/ 显示主界面 / 刷新状态 / 退出”，ESC 可关闭菜单；
  菜单“退出”→ 进程以退出码 0 结束；
- 系统通知：`g304ctl toast` 与低电量路径均弹出 Windows 11 官方 Toast（应用名“G304 控制台”），
  低电量强制测试中连续多轮轮询只弹一次通知（去重生效）；
- 鼠标休眠时启动 GUI：先显示“等待鼠标响应…”，鼠标唤醒后自动补读完成（约 6 秒），无需手动刷新；
- 175% 系统缩放下界面布局无截断、无重叠；内存见上文“内存优化”一节；
- 图标：`ExtractIconExW` 能从 exe 提取大/小图标；标题栏、任务栏按钮、托盘溢出面板、
  exe 文件图标均显示蓝色鼠标图标（`WM_GETICON` 大小图标句柄非空，PE 资源目录含
  RT_ICON 9 条 + RT_GROUP_ICON 1 条）；
- 开机自启：GUI 勾选复选框 → 注册表 `Run\G304Ctl` 写入 `"<exe>" --tray`，取消勾选即删除；
  `g304ctl --tray` 启动后主窗口 `IsWindowVisible = false`、进程常驻、状态已读取并持续轮询，
  左键单击托盘图标才显示窗口。

## 排障

- **提示“等待鼠标响应…”或“未发现 Logitech 接收器”**：G304 休眠时会吞掉第一个包，移动或点击一下鼠标即可，
  程序会自动重试并补读；若接收器未插好则重新插拔后点“刷新”；
- **低电量通知没弹出**：确认 Windows 设置里没有关闭本应用的通知/专注助手；程序会自动注册
  `HKCU\Software\Classes\AppUserModelId\G304Ctl.Desktop`，若 WinRT 调用失败会退回托盘气泡提醒；
- **想彻底退出**：点窗口 × 只会最小化到托盘，请在托盘图标右键菜单选择“退出”；
- **`g304ctl diag`**：打印功能表、getInfo、各扇区前 16 字节和 CRC 校验结果，方便确认固件差异；
- **与 G HUB 共存**：若 G HUB 正在后台运行，它可能把鼠标切回软件模式并覆盖设置，建议退出 G HUB；
- 仅针对 G304/G305 这类支持 `0x2201` + `0x8100` 的鼠标编写并在 G304 上实测，其它型号未测试。

## 参考的开源项目

调研时查阅过以下仓库的协议实现（本工具为独立编写，未复制其代码）：

- [libratbag](https://github.com/libratbag/libratbag)（C）— `src/hidpp20.c`、`src/driver-hidpp20.c`：HID++ 2.0 功能号与板载配置格式
- [Solaar](https://github.com/pwr-Solaar/Solaar)（Python）— `0x2201` / `0x8100` / `0x1000` 的请求与回复格式
- [OpenLogi](https://github.com/AprilNEA/OpenLogi)（Rust）— 其 `openlogi-hidpp` 是 `hidpp` crate 的 fork，确认了 DPI 列表的解析规则
- [xiiiblue/g304-manager](https://github.com/xiiiblue/g304-manager)（Swift，macOS）— G304 板载扇区布局、读写命令序列与 CRC 算法
