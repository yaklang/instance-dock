# YTray Linux 版技术方案

状态：定稿；UI 使用 GPUI 0.2.2
目标版本：0.3.5 + Linux 平台
分支：`feat/platform/linux`（从 `origin/main` v0.3.5 切出）

## 1. 目标与边界

Linux 版对齐 macOS / Windows 的核心能力：

- 多身份浏览器实例：独立 `--user-data-dir`、独立 HTTP 代理、调试端口自动选择、PID、浏览器版本、停止、截图/缩略图、历史恢复。
- 本机 MCP 服务：`http://127.0.0.1:19222/mcp`，工具集与 macOS 一致。
- 插件：打包内置企业版 Yakit Browser Agent；首次启动安装并按 SHA-256 升级；支持本地目录/ZIP、启用停用、工具栏固定和 Yak 引擎 Native Messaging；代理认证插件按实例生成。
- 开机启动：XDG autostart。
- 应用内更新：检查 OSS `latest.json`，下载 AppImage 并校验 SHA-256 后原子替换；deb/rpm 安装提示用包管理器。
- 电脑操作（computer use）：同时支持 X11 与 Wayland，运行时探测后端，可显式覆盖。

不在本期：

- 托管浏览器运行时下载（macOS 的 RuntimeInstaller 镜像）。Linux 只使用系统浏览器、自定义路径与 Chrome for Testing 目录。后续可加同一套 OSS 清单逻辑。
- 托盘角标图标合成（macOS 用 NSWorkspace 图标叠加字母）。Linux 用窗口标题角标 + Chromium 自动生成主题色。
- 从 OSS 下载浏览器运行时（当前只使用系统浏览器、自定义路径与 Chrome for Testing）。

约束：

- 不修改 `darwin/` 与 `windows/` 的行为。
- 只在本 worktree 提交，不 push。
- 编译缓存与产物放 `/mnt/data`。

## 2. 现状调研结论

两端共享同一套产品语义，但实现独立：

| 关注点 | macOS | Windows | Linux 复用方式 |
| --- | --- | --- | --- |
| UI | SwiftUI + AppKit，管理台 + 托盘 + Edge Dock | WPF + WinForms，管理台 + 托盘 | GPUI 0.2.2，管理台 + StatusNotifierItem 托盘 |
| 状态 | `~/Library/Application Support/YTray/state.json` (0600) | `%LOCALAPPDATA%\YTray\state.json` (ACL) | `$XDG_DATA_HOME/ytray/state.json` (0600) |
| 启动参数 | `BrowserLauncher.BuildArguments` | 同语义 C# 实现 | 逐项对齐，见 §6 |
| 调试端口 | 从 1024 起探测可用端口 | 同上 | 同上 |
| 缩略图 | CDP `Page.captureScreenshot`，12 秒刷新 | 同上 | 同上 |
| 插件 | 解压到 `Plugins/<name>/<version>`；内置包首次启动自动安装；命令行 `--load-extension` 加载 | 命令行加载，`Extensions` CDP 域需 pipe，不作为 TCP 端口路径 | 同上 |
| 代理认证 | 生成 MV3 `webRequestAuthProvider` 插件 | 同上 | 同上 |
| MCP | 5 个工具，127.0.0.1:19222 | 同上 | 协议、工具名、参数完全一致 |
| 开机启动 | SMAppService / LaunchAgent | 注册表 Run + 启动快捷方式 | XDG autostart `.desktop` |
| 更新 | Sparkle + Ed25519 | WinSparkle + Ed25519 | `latest.json` + SHA-256 + AppImage 原子替换 |
| 电脑操作 | Accessibility + ScreenCaptureKit | UI Automation + Win32 | X11 / Wayland 双后端 |

### 2.1 现场探测（2026-12-03）

两台机器实际环境与任务描述有一处差异：当前 worktree 所在机器 hostname 是 `ryzen`，`archmini` 是 `192.168.5.17`（可 ssh）。以实测为准：

| 项 | ryzen（本机） | archmini（ssh） |
| --- | --- | --- |
| 图形会话 | X11，`Xorg :0` + openbox，3840x2160 | Wayland，GNOME Shell 51.1，`wayland-0` + Xwayland `:0` |
| SSH 下环境变量 | `XDG_SESSION_TYPE=tty`，`DISPLAY` 为空 | 同左，需手动补 `XDG_RUNTIME_DIR` / `WAYLAND_DISPLAY` / `DBUS_SESSION_BUS_ADDRESS` |
| X11 访问 | `DISPLAY=:0 xprop -root _NET_CLIENT_LIST` 可用，无需 XAUTHORITY | Xwayland 可用，需 `XAUTHORITY=/run/user/1000/.mutter-Xwaylandauth.*` |
| 屏幕截图 | XGetImage 可行（X11） | portal `Screenshot` v2 非交互成功：`code=0 uri=file:///home/wlz/Pictures/Screenshot-37.png` |
| 窗口枚举 | EWMH `_NET_CLIENT_LIST` | `org.gnome.Shell.Introspect.GetWindows` → `AccessDenied`；AT-SPI 可枚举（Sublime Text、Nautilus、CopyQ 等） |
| 输入注入 | `/dev/uinput` 存在，用户在 `input` 组；无 ydotool | `ydotool` + `ydotoold` 可用；`/dev/uinput` 0666 + ACL；用户在 `input` 组 |
| 浏览器 | 无系统 Chrome；Chrome for Testing 145.0.7632.6（Playwright 缓存） | `google-chrome-stable` + Playwright chromium-1234 |
| 其它 | 无 xdotool/grim/scrot | 无 grim/slurp；有 gnome-screenshot（Shell 接口被拒） |

结论：

- X11 后端在 ryzen 验证，Wayland 后端在 archmini 验证，一台机器各覆盖一种会话，满足验收矩阵。
- GNOME Wayland 禁止 `org.gnome.Shell.Screenshot` 与 `Introspect.GetWindows`，所以 Wayland 必须走 portal + AT-SPI，不能假设 XWayland 一定在。
- Wayland 输入走 uinput（自带实现）或 ydotool；两者都不依赖 XWayland。

## 3. 技术选型

结论：**Rust + GPUI 0.2.2**，托盘用 StatusNotifierItem（`ksni`），不引入 Web 运行时。GPUI 是唯一 GUI 入口。

候选对比：

| 方案 | 优点 | 缺点 | 结论 |
| --- | --- | --- | --- |
| Rust + GPUI 0.2.2 | 与 muxterm 同栈；GPU 渲染；无 GTK 版本耦合；X11/Wayland 同一套代码 | 无内置文本输入，需要自建按键处理；依赖较新 | 采用 |
| Rust + Tauri | 前端复用容易 | 依赖 WebKitGTK；AppImage 需打包 WebKit；内存占用高；与现有原生实现风格不一致 | 否 |
| Qt6 + C++ | 原生、AppImage 友好 | 仓库无 C++ 基础设施；Qt6 在 CI 镜像需额外安装；开发效率低 | 否 |
| Electron | UI 最快 | 100MB+；与两端「原生小包」定位冲突；托盘/更新复杂 | 否 |
| Swift + GTK | 与 macOS 同语言 | SwiftUI 不可用；GTK Swift 绑定不成熟 | 否 |
| Go + gotk4 | 单二进制 | cgo + GTK 绑定生成慢；生态弱于 gtk-rs | 否 |

关键依赖（均已验证可获取）：

- `gpui 0.2.2`：默认 GUI；Linux 走 X11 或 Wayland。
- `vendor/xattr` + `[patch.crates-io]`：修复 `gpui_http_client → zed-async-tar → xattr 0.2.3` 在 Linux 使用 `ENOATTR` 的编译错误。
- `ksni 0.2`：StatusNotifierItem，纯 D-Bus，不依赖 libappindicator。
- `x11rb 0.13`（`xtest`、`randr`）：X11 输入、截图、窗口枚举。
- `zbus 5`（`blocking`）：xdg-desktop-portal 与 AT-SPI。
- `tungstenite 0.27`：CDP WebSocket。
- `ureq 3`：CDP HTTP 端点与更新检查。
- `zip 4`、`sha2`：插件安装与校验。
- `image 0.25`（`png`）：X11 截图编码。

UI 线程模型：GPUI 主线程负责界面；每秒 `tick`、12 拍缩略图、启动/停止、MCP 与桌面操作都在工作线程，通过 `mpsc` + `cx.spawn` 回到 UI。共享状态用 `Arc<Mutex<Engine>>`，锁内不做阻塞等待。

## 4. 目录结构

```text
linux/
  Cargo.toml                 # 单 crate，lib + GPUI bin
  src/
    lib.rs                   # 对外导出
    paths.rs                 # XDG 路径、目录创建、0600
    models.rs                # 与 macOS 对齐的数据模型
    state.rs                 # state.json 原子读写
    engine.rs                # 实例生命周期、历史、缩略图调度
    runtime.rs               # 浏览器发现、版本读取、自定义路径
    launcher.rs              # 参数构造、端口选择、进程启动/停止
    proxy_auth.rs            # 每实例代理认证扩展
    extensions.rs            # 插件安装、Chromium ID、CDP loadUnpacked
    cdp.rs                   # /json/* + WebSocket 客户端
    screenshot.rs            # 全页截图与缩略图
    mcp.rs                   # MCP HTTP/JSON-RPC 服务
    autostart.rs             # XDG autostart
    update.rs                # latest.json + AppImage 替换
    desktop/
      mod.rs                 # 探测、trait、坐标换算
      x11.rs                 # XTest / XGetImage / EWMH
      wayland.rs             # uinput / portal / AT-SPI
      uinput.rs              # /dev/uinput 虚拟键鼠
      portal.rs              # Screenshot portal
      atspi.rs               # 窗口枚举
    bin/ytray_gpui.rs        # GPUI 入口
    gpui_ui/                 # 主窗口、页面、主题、图标、托盘
  packaging/
    io.yaklang.ytray.desktop
    io.yaklang.ytray.metainfo.xml
    icons/ytray.svg
    build-deb.sh
    build-rpm.sh
    build-appimage.sh
  tests/                     # 需要真实浏览器的集成测试（ignored by default）
```

## 5. 数据与存储

- 数据目录：`$YTRAY_DATA_DIR` > `$XDG_DATA_HOME/ytray` > `~/.local/share/ytray`。开发构建（`YTRAY_DEV=1`）用 `ytray-dev`。
- `state.json`：`runtimes`、`plugins`、`proxy_presets`、`settings`、`instances`、`mcp`、`computer_use`。写入走 `state.json.tmp` + rename，权限 0600。
- `Profiles/Inst<BADGE>/<uuid>/`：每个实例的 `--user-data-dir`。
- `Plugins/<name>/<version>/`：托管插件；`Plugins/local/<hash>/`：用户添加的插件。
- `ProxyAuth/<uuid>/`：代理认证扩展。
- `Screenshots/<uuid>/`：手动截图；`Thumbnails/<uuid>.jpg`：缩略图。
- `Logs/<uuid>.log`：浏览器 stdout/stderr。

## 6. 实例管理映射

### 6.1 启动参数

与 `darwin/Sources/YTray/BrowserLauncher.swift`、`windows/src/Core/BrowserLauncher.cs` 对齐：

```text
--user-data-dir=<profile>
--remote-debugging-address=127.0.0.1
--remote-debugging-port=<port>
--remote-allow-origins=http://127.0.0.1:<port>
--no-first-run
--no-default-browser-check
--hide-crash-restore-bubble
[--proxy-server=<scheme>://<host>:<port>]
[--restore-last-session]
[--install-autogenerated-theme=r,g,b]      # 仅新 profile，按角标取色
[--load-extension=<p1,p2,...>]
[--disable-extensions-except=<p1,p2,...>]
<home_url>
```

用户自定义参数逐行追加，只接受 `--` 前缀，拒绝覆盖隔离/代理/调试的保留前缀（与 macOS `blockedCustomPrefixes` 相同）。

启动流程：

1. 规范角标（1–2 个 A–Z），决定 profile 路径。
2. 从 `max(1024, settings.debug_port)` 递增，绑定 `127.0.0.1` 测试可用性。
3. 有代理账号时生成 `ProxyAuth/<uuid>` 扩展。
4. 拼参数，`setsid` 启动，stdout/stderr 重定向到 `Logs/<uuid>.log`。
5. 轮询 `http://127.0.0.1:<port>/json/version` 最多 10 秒，成功则标记 running。
6. 有插件时追加 `--load-extension` / `--disable-extensions-except`，随后尝试 CDP `Extensions` 校验；TCP 调试端口通常没有该域，失败只记警告。
7. 启动失败：终止进程、删除本次 profile（历史恢复除外）、写诊断日志。

### 6.2 PID 与停止

- PID 取直接子进程；`/proc/<pid>` 存在且 `/proc/<pid>/stat` 状态非 `Z` 视为运行。
- 停止：`SIGTERM`，等 3 秒，仍存活则 `SIGKILL`；标记 `stopped`，保留历史与 profile。
- 启动时对历史记录做一次进程探活，状态与 `/proc` 不一致则纠正。

### 6.3 代理

- 代理地址解析支持 `http://host:port`、`https://host:port`、`host:port`、`user:pass@host:port`。
- 无账号：只用 `--proxy-server`。
- 有账号：`--proxy-server` + 实例专属 MV3 扩展，在 `onAuthRequired` 里只对匹配 host/port 的代理挑战应答一次；失败第二次 `cancel`。
- 代理连通性检查：对预设目标发 `CONNECT`（HTTPS）或 `GET`（HTTP），5 秒超时，结果进 UI；不阻塞启动。

### 6.4 截图与缩略图

- 页面列表：`GET /json/list`，优先 `type=page` 且 URL 非 `about:blank` 的可见目标。
- 标题：CDP `Runtime.evaluate` 读 `document.title`、`location.href`。
- 截图：`Page.captureScreenshot`，`format=png`，`captureBeyondViewport=false`，`fromSurface=true`。
- 缩略图：同接口 `format=jpeg`、`quality=68`，宽 480；运行中每 12 秒刷新一次，串行排队。
- 手动截图存 `Screenshots/<uuid>/<timestamp>.png`，UI 可打开目录。

### 6.5 历史恢复

- 历史记录保留 `profile_path`、`dock_badge`、`start_url`、`last_page_url`、`settings`。
- 恢复：复用原 profile，按原角标和新端口重启，带 `--restore-last-session`；成功后状态回 running。
- 删除历史：只删记录；profile 目录保留，UI 提供“打开目录”。

## 7. 插件

- 安装来源：目录选择、ZIP 选择、`usr/share/ytray/BundledExtension/yakit-browser-agent.zip`（打包时放入）。
- ZIP 校验：拒绝绝对路径、`..`、符号链接；解压后寻找 `manifest.json`（允许一层嵌套）。
- 插件记录：`name`、`version`、`path`、`manifest_version`、`enabled`、`pin_to_toolbar`。
- Chromium 扩展 ID：manifest 有 `key` 时用 base64 解码后的字节做 SHA-256；否则用规范路径字节。取前 16 字节，每字节高/低 4 位映射到 `a`–`p`。
- 加载：Chromium / Chrome for Testing 用 `--load-extension`。CDP `Extensions.loadUnpacked` 只在 `--remote-debugging-pipe` 下可用，与实例调试端口互斥，因此只作为可选校验；失败不终止实例。
- 插件执行证据：启动后检查 `chrome-extension://<id>/` target；缺失时记录警告，内置插件场景回退到启动页，避免停在 bootstrap 页面。
- 工具栏固定：启动前把启用且 `pin_to_toolbar` 的扩展 ID 写入 profile `Default/Preferences` 的 `extensions.pinned_extensions`，保留无关条目。
- Native Messaging：在 profile `NativeMessagingHosts/com.yaklang.ytray_engine.json` 注册当前可执行文件；Chrome 以 `chrome-extension://<id>/` 参数启动，host 只接受 `a`–`p` 的 32 位扩展 ID。
- Yak 引擎发现与中继：`/tmp/yak-be-<uid>` 下 0700 目录、0600 socket/JSON；校验文件所有者、socket 类型、`SO_PEERCRED` pid/uid；`yak_engine_discover` 返回候选，`yak_engine_open` 原样中继 stdin/stdout。
- 托管插件升级：内置 ZIP 的 SHA-256 变化时安装新版本并删除旧版本目录；用户“移除”写入 `.yakit-browser-agent.removed` 标记，后续启动不自动恢复，手动重新导入会清除标记。
- 兼容边界：Google Chrome 137+ 官方移除命令行加载，且 CDP 扩展域要求 pipe；YTray 不伪造加载成功，日志记录回退。

## 8. MCP 服务

- 监听 `127.0.0.1:19222`，仅 `POST /mcp`，`Content-Type: application/json`。
- 校验 `Host` 必须是 `127.0.0.1[:19222]`/`localhost[:19222]`，`Origin` 只允许空或 `http://127.0.0.1[:19222]`/`http://localhost[:19222]`。
- 协议版本：modern `2026-07-28`（`server/discover`、`resultType`、`ttlMs`）与 legacy `2025-11-25`/`2025-06-18`/`2025-03-26`。
- 工具与 macOS 完全一致：
  - `list_browser_runtimes`
  - `list_browser_instances`（`include_history`）
  - `open_browser_instance`（`instance_id` / `url` / `runtime_id` / `use_proxy`）
  - `focus_browser_instance`
  - `stop_browser_instance`
- 返回：`content: [{type:"text", text:"<json>"}]`，`isError` 按需。
- `focus_browser_instance` 不要求开启电脑操作：聚焦属于浏览器控制。`use_proxy=true` 但没有代理预设时返回错误，不静默直连。
- 电脑操作工具（设置里显式开启，默认关闭）：
  - `desktop_status`：后端、会话、依赖、权限
  - `desktop_list_windows`
  - `desktop_get_state`（整屏截图，返回 PNG base64 + 缩放）
  - `desktop_click`（x/y 为图像像素，可带 button/count）
  - `desktop_type_text`
  - `desktop_press_key`（key + modifiers）
  - `desktop_scroll`
  - `desktop_activate_window`
- 安全：只监听回环；请求体上限 1 MiB；截图响应上限 8 MiB；桌面工具默认关闭，开启后仍只允许本机 Host/Origin。

## 9. 电脑操作

### 9.1 抽象

```rust
trait InputBackend {
    fn move_to(&mut self, x: f64, y: f64) -> Result<()>;
    fn click(&mut self, button: MouseButton, count: u32) -> Result<()>;
    fn scroll(&mut self, dy: i32) -> Result<()>;
    fn type_text(&mut self, text: &str) -> Result<()>;
    fn press_key(&mut self, key: &str, modifiers: &[Modifier]) -> Result<()>;
}

trait ScreenBackend {
    fn capture(&mut self, region: Option<Rect>) -> Result<Capture>; // PNG + 逻辑尺寸 + scale
    fn windows(&mut self) -> Result<Vec<WindowInfo>>;
    fn activate(&mut self, window_id: u64) -> Result<()>;
}
```

`Capture` 同时返回 `pixel_width/pixel_height` 与 `logical_width/logical_height`，`scale = pixel/logical`。所有对外坐标统一用图像像素，后端内部换算成逻辑坐标。

### 9.2 探测顺序

1. 显式参数 `--input-backend=x11|wayland|uinput|ydotool`、`--screen-backend=x11|portal|auto`，或环境变量 `YTRAY_INPUT_BACKEND`、`YTRAY_SCREEN_BACKEND`。
2. `WAYLAND_DISPLAY` 存在且 `$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY` 是 socket → Wayland。
3. `XDG_SESSION_TYPE=wayland` → Wayland。
4. `DISPLAY` 存在且能连上 X server → X11。
5. 都不满足 → 不可用，`desktop_status` 返回原因。

Wayland 下如果 `DISPLAY` 也可用，只把它当 Xwayland 的补充（列 X 客户端窗口），不作为输入注入路径。

### 9.3 X11 后端

- 输入：XTest（`x11rb::protocol::xtest::fake_input`）。指针绝对定位、按键、滚轮（button 4/5）。
- 截图：`GetImage` 根窗口，BGRX → RGBA → PNG。
- 窗口：EWMH `_NET_CLIENT_LIST`、`_NET_ACTIVE_WINDOW`、`_NET_WM_NAME`、`_NET_WM_PID`、`WM_CLASS`，`translate_coordinates` 得到屏幕坐标。
- 焦点：`_NET_ACTIVE_WINDOW` 客户端消息 + `MapWindow`/`RaiseWindow`。
- 依赖：`DISPLAY`；不需要额外二进制。Xauthority 由环境继承。

### 9.4 Wayland 后端

- 输入：
  - 首选自带 uinput 实现：创建虚拟键盘（`EV_KEY`）与指针。需要写权限（`input` 组或 udev 规则）。
  - 绝对指针：单独创建带 `ABS_X`/`ABS_Y` 的 uinput 设备（范围 0–65535），按截图得到的逻辑桌面宽高归一化。libinput 直接映射到逻辑坐标，不经过指针加速。
  - 按钮与滚轮：另建一个相对指针设备。GNOME 51 会转发绝对设备的 motion，但不转发按钮；实测绝对设备按下/松开均无 `wl_pointer.button`。混合设备后点击正常。
  - 按下与松开间隔 40ms。同一帧内到达的松开会被 Mutter 丢弃，按钮停留在按下状态，后续所有按下被忽略。
  - 绝对设备创建失败时回退“大负位移贴边 + 相对位移”，精度受指针加速影响。
  - 备选 `ydotool`（存在 `ydotoold` 时）。选择顺序：uinput 可用则 uinput；否则 ydotool；都不可用报错并给出配置命令。
  - 文本按 US 键位发送 keycode+shift。系统布局不是 US 时字符会变：archmini 的 `us+colemak` 实测 `wlfocus` 输出 `wtyclr`。活动输入法也会拦截并转换。当前需切到 US 布局或直通模式；布局感知映射列为后续。
- 截图：`org.freedesktop.portal.Screenshot.Screenshot(interactive=false)`，等 `org.freedesktop.portal.Request.Response`，取 `uri` 读 PNG。超时 10 秒。
  - GNOME 51 实测非交互直接成功，无需授权弹窗；若桌面环境要求授权，portal 会弹一次系统对话框，用户允许后记住。文档写明这是交互步骤。
  - 降级：`grim`（wlroots）、`spectacle -b`（KDE），都没有则报错。
- 窗口枚举：AT-SPI。`org.a11y.Bus.GetAddress` → 连接 accessibility bus → root 子节点 → 应用 → frame，读 `Name`、`org.a11y.atspi.Component.GetExtents(0)`。这是 GNOME Wayland 下唯一可用的公开窗口枚举路径（`Introspect.GetWindows` 被拒，实测 `AccessDenied`）。
  - 降级：Xwayland EWMH 只列 X 客户端窗口；`swaymsg -t get_tree`（wlroots）；都不行返回空列表 + 说明。
- 焦点：GNOME 不允许外部抢焦点。`desktop_activate_window` 在 Wayland 下尽力：Xwayland 窗口用 `_NET_ACTIVE_WINDOW`，Wayland 原生窗口返回 `unsupported` 并说明。
- 缩放：优先解析 `org.gnome.Mutter.DisplayConfig` 的逻辑显示器布局，得到逻辑宽高，再与 portal 截图的物理像素宽高相除。实测 archmini 双显示器：物理 6720x5120，逻辑 3360x2560，`scale=2.0`，`scale_source: "mutter-displayconfig"`。没有 Mutter 时退回 `YTRAY_SCREEN_SCALE`；仍无法确定则按 1.0 并标注 `scale_source: "assumed"`。

### 9.5 权限与依赖

| 后端 | 依赖 | 权限 | 失败提示 |
| --- | --- | --- | --- |
| X11 输入/截图 | X server | `DISPLAY`、必要时 `XAUTHORITY` | `无法连接 X server: ...` |
| uinput | `/dev/uinput` | `input` 组或 udev 规则；内核 `uinput` 模块 | `没有 /dev/uinput 写权限：sudo usermod -aG input $USER` |
| ydotool | `ydotoold` | 同 uinput | `ydotoold 未运行：systemctl --user enable --now ydotool` |
| portal 截图 | xdg-desktop-portal + 后端实现 | 首次可能弹授权 | `portal 未响应：检查 xdg-desktop-portal-gnome` |
| AT-SPI | at-spi2-core | 会话总线 | 返回空列表并说明 |

### 9.6 验收矩阵

| 机器 | 会话 | 输入 | 截图 | 窗口枚举 | 状态 |
| --- | --- | --- | --- | --- | --- |
| ryzen | X11 (:0 + openbox) | XTest | XGetImage | EWMH | 已验证（click/type/key/capture/list） |
| archmini | Wayland (GNOME 51) | uinput / ydotool | portal | AT-SPI | 已验证（绝对指针 click、US 布局 type；布局/输入法有限制） |
| archmini | Xwayland（补充） | 不作为注入路径 | 只列 X 客户端窗口 | EWMH | 记录 |

## 10. 开机启动

- 写 `$XDG_CONFIG_HOME/autostart/io.yaklang.ytray.desktop`：

```ini
[Desktop Entry]
Type=Application
Name=YTray
Exec=/path/to/ytray --hidden
X-GNOME-Autostart-enabled=true
```

- 关闭时删除该文件。状态以文件存在为准，不额外存布尔值。
- AppImage 运行时 `Exec` 用 `$APPIMAGE` 绝对路径。

## 11. 应用内更新

- 清单：`https://aliyun-oss.yaklang.com/ytray/latest.json`（只读提示）。
- 检查：启动 15 秒后一次，之后每 6 小时；只在正式构建（非 `YTRAY_DEV`）启用。
- 展示：版本号、发布说明链接、下载大小。
- 安装：
  - AppImage：下载到同目录临时文件，校验 `sha256`，`chmod +x`，`rename` 原子替换，提示重启。
  - deb/rpm：不自动替换，打开下载页并提示用包管理器。
  - 其他：打开下载页。
- 失败保留当前版本，不删除旧文件。

## 12. 打包与 CI

实际产物名：

- `ytray_<version>_<arch>.deb`
- `ytray-<version>-1.<arch>.rpm`
- `YTray-<version>-<arch>.AppImage`

- AppImage：`appimagetool` + AppDir；内含二进制、desktop、图标。X11/Wayland 客户端库由系统提供。
- deb：`dpkg-deb` 手工组装 `DEBIAN/control`，依赖 `libc6`、`libx11-6`、`libxkbcommon0`、`libwayland-client0`、`libfontconfig1`、`libfreetype6`。
- rpm：`rpmbuild -bb`，`Requires: libX11, libxkbcommon, wayland, fontconfig, freetype`。
- CI `.github/workflows/linux.yml`：ubuntu-24.04，安装 X11/Wayland/字体开发包，跑 `cargo fmt --check`、`cargo clippy --all-targets -D warnings`、`cargo test --no-default-features`，用 Xvfb + Chrome for Testing 跑集成测试，构建三种包、校验 desktop/metainfo 并上传 artifact。

## 13. 测试计划

单元测试（`cargo test --no-default-features`）：

- 端口选择、参数构造、保留参数拒绝、角标规范化。
- 代理地址解析、代理认证脚本生成。
- Chromium 扩展 ID（路径 / key）。
- ZIP 安装路径校验。
- 状态读写、0600、原子替换。
- MCP JSON-RPC：initialize、server/discover、tools/list、未知工具、Host/Origin 拒绝、参数校验。
- 桌面探测：会话类型判定、覆盖参数优先级。
- uinput 键位映射（字符 → keycode+shift）。

集成测试（真实浏览器，`--ignored`）：

- 启动 Chrome for Testing，检查 `/json/version`、`/json/list`、标题、PNG 截图与 PNG 缩略图。
- `--proxy-server` 生效（本地回显代理）。
- 停止后 `/proc` 消失，历史保留。
- MCP 端到端：`curl` initialize → tools/list → open → list → stop。

真实桌面测试：

- ryzen X11：`desktop_status`、`list_windows`、`get_state`、`click`、`type_text`。
- archmini Wayland：同上，输入用 uinput/ydotool，截图用 portal，窗口用 AT-SPI。

### 9.7 实现校正（2026-12-03 实测）

- uinput：只发 `UI_DEV_CREATE` 会返回 `EINVAL`。必须先用 `UI_DEV_SETUP`（`0x405c5503`）提交 `UinputSetup`，再 `UI_DEV_CREATE`。修复后 GNOME 下虚拟键盘/鼠标创建成功。
- 键位：X11 后端除字符键外还支持命名修饰键 `super` / `meta` / `win` / `cmd`、`ctrl`、`alt`、`shift`。
- 缩略图改为 PNG。部分最小安装缺少 gdk-pixbuf JPEG loader。UI 用 `image` crate 解码后交给 GPUI。
- MCP `open_browser_instance` 改为非阻塞：立即返回 `launch_status: "starting"`，启动完成在后台线程执行，避免客户端等待浏览器冷启动超时。
- 启动后等待页面 URL 非空（最多 8 秒），修复新实例首帧标题/URL 为空。
- GUI 先启动 MCP 再刷新界面，避免状态栏长期显示“未运行”。新建实例对话框固定 620px 高度，否则字段被裁切。
- 停止实例后启动 `ytray-reaper-<pid>` 线程 `wait()` 回收子进程，避免僵尸进程。
- CLI 新增 `--add-runtime`、`--instances`、`--enable-computer-use`，用于自动化验收。
- `focus_browser_instance` 不再经过电脑操作开关；关闭电脑操作时仍可聚焦 X11 窗口（实测活动窗口切换）。
- `use_proxy=true` 且未配置代理预设时返回 `use_proxy requires a configured proxy preset`（与 macOS 的拒绝行为对齐），不再静默直连。
- Wayland 下 Chrome 是否原生运行取决于发行版包装。archmini 的 Arch 包装自动加 `--ozone-platform=wayland`；YTray 本身不强制该参数，XWayland 路径仍可用。
- GNOME 锁屏或显示器 DPMS Off 时，portal 截图返回全黑；测试前需唤醒屏幕。
- 实测：ryzen X11 的 click/type/key、截图、窗口枚举通过 CLI 与 MCP 验证；archmini Wayland 的绝对指针点击与 US 布局文本输入通过（点击落点与红色标记像素一致，`wayland42` 逐字符出现在测试窗口）。`us+colemak` 下文本按物理键位输出，属已知限制。
- AT-SPI `Component.GetExtents(Screen)` 在 Wayland 下对原生窗口返回 `x=0, y=0`，只保留宽高与标题。点击必须用截图坐标，不能按窗口位置推算。
- 绝对指针依赖截图得到的逻辑尺寸；MCP 的 `desktop_click` 会先截图再归一化，启动后第一次点击因此多一次 portal 调用。

## 14. 风险与后续

- GNOME 默认不显示 SNI 托盘，需要 AppIndicator 扩展；应用仍可通过主窗口使用。
- Wayland 焦点受合成器策略限制；绝对坐标已用 uinput 绝对设备解决。
- Wayland 文本注入按 US 键位发送，非 US 布局与输入法会改变字符。需要布局感知映射或剪贴板粘贴后才能通用。
- 托管浏览器下载、托盘角标图标、多显示器坐标换算为后续增量。

## 15. 桌面操作反馈与 X11 截图回退（2026-12-04）

### 15.1 反馈模型

Windows 用全局覆盖层显示陶土红边框、步骤条和虚拟光标。Linux 的 GNOME Wayland 不允许未授权应用放置全局覆盖层，因此改为两个可移植部分：

- 主窗口反馈卡：工具名、说明、步骤 chip、阶段徽标。
- 截图标注：目标矩形边框、光标环，颜色同 Windows。

颜色常量与 Windows 对齐：`#C96B50` 运行/主色、`#F7BA8E` 运行步骤、`#98DCB8` 完成、`#FF9E90` 失败。完成驻留 8 秒，失败驻留 20 秒。

反馈 ID 单调递增。慢操作返回时若 ID 已过期，忽略其完成/失败回调，避免覆盖新横幅。

### 15.2 X11 截图回退

GNOME 51 的 Xwayland 对 `XGetImage(root)` 返回 `BadMatch`，即使请求 1024×1024 小块。`X11Backend` 先尝试分块读取，失败后 `Desktop` 自动改用 `org.freedesktop.portal.Screenshot`。

回退后记录 `x11_portal_fallback=true`，后续截图直接走 portal，避免每次先触发一次 X11 错误。`desktop_status.notes` 写入回退原因。

X11 返回物理像素，Mutter 返回逻辑尺寸。回退路径和原生路径都把 `logical_width/height` 设为物理尺寸除以缩放，保证 `desktop_get_state.image_scale` 与点击坐标一致。

### 15.3 已确认限制

- Wayland 下 `desktop_activate_window` 只能报错，外部应用不能抢焦点。这是合成器安全模型，不是实现缺陷。
- 第一次 `desktop_click` 前必须先调用 `desktop_get_state`。`image_scale` 由该调用写入；否则坐标按逻辑像素解释，可能点错位置。
- portal 截图在锁屏时返回响应码 2；测试前需解锁会话并阻止空闲锁屏。
