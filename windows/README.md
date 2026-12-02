# YTray for Windows

Windows 原生实现（C# / WPF / .NET Framework 4.7.2），与 macOS 版本（`darwin/`）分别维护各自的托盘、窗口、进程管理和浏览器路径逻辑。使用 Windows 自带的 .NET Framework，用户无需另装 .NET 或开发工具。

系统基线为 Windows 10 1809（build 17763）及以上、Windows 11。Win8 / 8.1、Win7 和 XP 不支持。电脑控制与主程序一同编译为 x64 / x86，直接使用 Windows 原生 API。当前完整桌面链路已在 Win11 验证，旧 Win10/LTSC 仍需实机验收。

## MCP 服务

小组件底部的“MCP 配置”和管理器的“MCP”页面是统一入口：

- **YTray MCP**（`ytray`，`http://127.0.0.1:19222/mcp`）：管理浏览器运行时与实例。
- **电脑控制 MCP**（`ytray-system`，`http://127.0.0.1:51373/system/mcp`）：观察窗口、截图、点击与输入。
- **浏览器控制 MCP**（`ytray-browser`，`http://127.0.0.1:51374/browser/mcp`）可按实例开页，并读取和操作已接入的网页。

各服务可分别启停和复制配置。页面右上角的复制按钮显示运行中的服务数量，一次复制这些服务的连接配置。

[Windows 统一浏览器与系统控制实施任务书](docs/system-control-implementation-plan.md) 保留早期设计记录；当前实现已改用 Windows 原生 API，不再依赖 Cua Driver，实际架构和验收方式以本文为准。

## 功能

与 macOS 版本对等：

- 托盘图标 + 左键弹出小组件、右键菜单，小组件与启动向导使用正式 YTray Logo
- A/B/C/D 实例主题色：橙 / 蓝 / 绿 / 紫，继续使用 E 品红、F 青绿并循环（与 macOS 相同）
- 任务栏角标、实例列表、Profile 详情与小组件历史使用一致的身份色；设置可关闭新 Profile 自动主题
- 预设 HTTP 代理配置（协议/Host/端口/认证/检测/历史）
- 无代理启动 / 使用 HTTP 代理启动 / 自定义启动向导
- 每个 Chrome 实例使用独立 `--user-data-dir`，Cookie/缓存/登录态天然隔离
- 独立调试端口（`--remote-debugging-port` 绑定 127.0.0.1）
- 本地插件加载（`--load-extension`，仅 Chrome for Testing / Chromium / Edge）
- 代理认证（临时 MV3 扩展注入，不写入命令行）
- CDP 截图 / 缩略图 / 页面标题记录
- 运行与历史管理（停止后保留页面标题，按 Dock 角标合并历史）
- 历史恢复（继承名称/角标/用户目录/参数/插件/上次页面）
- 浏览器来源管理（系统发现 + 自定义路径 + 安装 Chrome for Testing）
- 启动设置（调试端口/启动地址/WebRTC/通知/证书/附加参数）
- `state.json` 持久化 + ACL 权限限制为当前用户（对应 macOS 0600）
- 原生电脑控制：应用/窗口发现、UIA 控件树、窗口/主屏截图、后台点击/输入/滚动、前台输入、常驻 MCP 总开关与 UAC 权限修复

## 浏览器控制与 MCP

1. 首次在「MCP → 浏览器控制 MCP」开启服务，复制并导入完整配置，保留 `Authorization` 请求头。保持开启时，YTray 下次启动会恢复服务和同一配置。
2. 从新版 YTray 启动或恢复带内置插件 0.2.11 的浏览器实例。普通 HTTP(S) 标签页首次成为活动页时自动接入。直接在任务中说「用 A 实例的百度搜索 yaklang」，Agent 可按实例角标、标题或网址找到页面。外部浏览器可以从插件选择「共享此页」。
3. `browser_list_instances` 可以查实例角标和插件就绪状态，`browser_list_runtimes` 可以查可启动的浏览器。`browser_open` 传入 `instance_id` 在该实例新开标签页，传入 `runtime_id` 则启动新 Profile。两种调用都等待插件接入目标标签页，然后返回 `page_id`。新实例可用 `use_proxy` 选择 YTray 的预设代理。客户端可为新开实例预留 70 秒的工具超时。
4. `browser_focus` 可显示已接入的标签页。节点操作在可见目标页显示短时红框，`browser_observe` 的 `feedback` 会返回可见红框的颜色和位置。同一标签页刷新或同源跳转后，继续使用原页面 ID，先用 `browser_observe` 取得新快照。跨源跳转或页面操作打开新标签页时，可在插件里接入新页面。插件的「停止共享」可暂停当前标签页的控制。

YTray 通过已注册的 Native Messaging Host 与扩展连接。工具按浏览器实例和标签页路由，节点引用绑定到当前主文档和快照。当前活动标签页的节点操作会显示短时红框。关闭浏览器控制开关会结束共享并撤销 MCP 配置。

## 电脑控制与 MCP

在“全部管理 → 电脑控制”点击“授权开启”，或直接打开小组件中的电脑控制开关。直接使用随主程序内置的原生控制能力，默认允许当前用户的全部应用、主屏截图、控件读取、点击、输入、按键和滚动，无需设置只读、应用范围或有效期。

总开关保持开启，直到用户主动关闭。没有授权期限或空闲超时；开关写入设置，YTray 重启、桌面解锁和控制组件重连后自动恢复，不会重放已投递的输入。

点击“复制电脑控制配置”，粘贴到支持 HTTP 和 Bearer 请求头的本机客户端。地址为 `http://127.0.0.1:51373/system/mcp`，与 `19222/mcp` 浏览器管理服务分开。YTray 用 Windows DPAPI 加密保存当前用户的凭据。关闭总开关会暂停 MCP 接入，重新开启后可以继续使用原配置。程序重启、组件崩溃和结束一次客户端操作也会保留凭据。若要撤销旧配置，在“全部管理 → 电脑控制”点击“刷新授权”。旧凭据立即失效，已接入的客户端需要更新为新配置。支持 MCP `2025-11-25` / `2025-06-18` 的 JSON POST 和通知 202，GET/SSE 未提供。

“修复控制权限”通过系统 `runas` 请求 UAC，确认后以管理员身份重启同一个 YTray，再检查和修复组件。取消 UAC 保持当前运行状态。重启保留总开关和 MCP 配置，已有浏览器进程继续运行。已在管理员模式时直接修复组件。锁屏、安全桌面、其他用户/会话及系统级窗口不接受输入。

小组件的电脑控制卡片包含滑动开关、状态、“复制电脑控制配置”和“高级”。复制后原位置短暂显示“已复制”。高级打开独立的电脑控制设置窗口，并复用已经打开的窗口。底部“MCP 配置”打开服务总览。管理页提供授权开启/关闭、复制电脑控制配置、刷新授权、查看工具和权限修复。

电脑控制 MCP 提供 `list_apps`、`list_windows`、`launch_app`、`open_folder`、`activate_window`、`get_window_state`、`get_desktop_state`、`click`、`type_text`、`press_key`、`scroll`、`drag`、`set_window_bounds` 和 `system_status`。通过标准 MCP 初始化和发现工具。使用控件编号或截图坐标时应同时带上该次观察的 `state_id`。

窗口观察和控件操作默认使用 `delivery_mode:"background"`。控件能力不足时返回 `BackgroundUnavailable`，前台专用操作缺少显式模式时返回 `ForegroundRequired`。只有调用传入 `delivery_mode:"foreground"` 且本机授权允许时，YTray 才能激活窗口或发送实际鼠键输入。

`drag` 在显式前台模式下，于同一个应用主窗口内按住并释放鼠标左键。先获取该窗口的截图，再传 `window_id`、`state_id`、`from_x`、`from_y`、`to_x`、`to_y`。起点和终点都使用原始截图的像素坐标。YTray 在投递前复核截图与路径，返回最新窗口状态。

`set_window_bounds` 通过 Windows 调整主窗口的位置或大小。传 `window_id` 和至少一项 `x`、`y`、`width`、`height`。位置使用桌面像素坐标，支持其他显示器上的负坐标。还原最大化或最小化的窗口须显式选择前台。未指定的字段沿用当前或还原后的窗口边界。回包中的 `applied_window_bounds` 是实际边界，`bounds_matched` 表示它与请求值是否一致。如果下一步需要截图坐标，可要求 `include_screenshot:true` 或重新观察窗口。

`open_folder({"path":"C:\\Code\\golang\\ytray","delivery_mode":"foreground"})` 请 Windows 使用已注册的文件夹处理程序打开已有目录。返回 Windows 的受理状态 `accepted` 和规范化后的 `path`。路径使用运行 YTray 的 Windows 可访问的绝对文件系统路径。用 `list_windows` 确认实际打开的窗口。

先用 `list_windows(app)` 查找已打开的应用，再用 `get_window_state` 从后台观察。`activate_window` 和 `launch_app` 都要求显式传入 `delivery_mode:"foreground"`。`launch_app` 默认复用同一应用的现有窗口，返回 `reused_window:true`，可恢复最小化窗口。需要新窗口时传 `new_window:true`。也可传 `url` 打开浏览器页面。

`list_apps` 对可授权的应用返回 `running` 和 `window_status`。原生通知区控件与应用登记名称或可执行文件元数据唯一匹配时可返回 `in_tray`，只确认进程时返回 `running_without_window`。在允许操作主屏和前台的会话中，`launch_app` 的复用模式可调用匹配的通知区控件。读回窗口属于原进程时返回 `restored_from_tray:true` 和 `window_id`。

观察和动作返回 Windows 原生控件、焦点和窗口列表。UI Automation 控件视图只提供容器或窗口标题栏时，在同一时间预算内再查原始视图。只有窗口框架时，`get_window_state` 标记 `layout_status:window_only` 并尝试直接从目标窗口取图。后台截图失败时返回 `screenshot_error` 和可取得的控件。显式选择前台且获得授权的观察请求可切换到目标主窗口重试，返回 `foreground_for_capture:true`。`include_screenshot:false` 仅读控件。需要自绘区域的画面时，可传 `include_screenshot:true`。截图坐标与同一回包的 `state_id` 一起使用。

默认后台单击使用控件的调用、切换或选择能力，滚动使用控件的滚动能力。`type_text` 在后台通过 `element_index` 定位可读、可写的控件，默认追加文字。传入 `replace:true` 可替换整个值，传入空字符串可清空。YTray 会读回控件确认替换结果。结果无法确认时返回 `TextNotVerified`，此时先重新观察，再决定是否需要重试。`press_key`、`submit:true` 和 `input_method` 需要显式前台模式。前台默认使用 Unicode 键盘输入，兼容的窗口可选 `input_method:"window_message"` 并分步选择、输入、核对和提交。

前台操作会收起 YTray 的置顶小组件。控制进程收到目标窗口的名称或值变化事件后读回状态，也会在短时间内未收到事件时读回。窗口标题在观察后从 HWND 重新读取，避免页面跳转后仍显示旧标题。组件退出、底层连接失效和桌面重新可用时自动恢复。

每次成功的观察在文字和 `structuredContent` 中返回 `state_id`。`click`、`type_text`、`press_key` 和 `scroll` 都可携带该字段。控件编号的观察有效期为 30 秒，桌面坐标和截图滚动的坐标有效期为 10 秒。同一窗口出现更新的观察、窗口移动或控制进程重连后，旧状态会被拒绝，客户端可从错误返回的最新界面重新选取目标。用截图坐标时，按原截图的像素尺寸选点。

`launch_app` 和 `activate_window` 的读回默认先读原生控件，只有窗口框架时再取图。可直接复用读回的 `state_id`。传 `include_screenshot:false` 可只读控件。

`click` 同时传应用窗口的 `window_id`、`state_id` 和截图像素坐标时，YTray 会在点击前刷新同一来源的画面并复核。只要对应截图仍是该窗口的最新观察并保留在内存里，超过 10 秒仍可复核。默认对比客户区和落点附近的像素。可用 `target_region` 指定包含落点的可见按钮或输入框边界，再用 `verify_regions` 指定最多四个图片像素矩形以核对会话标题、输入草稿等上下文。匹配后返回 `visual_verification:matched`。画面变动时返回 `ViewChanged`、新的 `state_id` 和可取得的最新截图，点击仍处于未投递状态。Trace 的「复核差异」会标出第一处变化的区域、像素数量和边界。

可能由光标引起的局部变化可触发一次限时复核。YTray 优先参考 Win32 焦点和光标位置。缺少系统光标时，远离落点的窄条变化也可触发短暂重读。只有受检像素重新完整匹配、焦点保持一致时才投递点击，Trace 会记录复核结果。

窗口观察和操作读回会通过 `related_windows` 返回当前可见的同进程关联弹层，例如微信的搜索结果。YTray 先读弹层的原生控件，只有窗口框架时再按该 HWND 取图。`include_screenshot:false` 适用于主窗口和弹层。每个弹层都有自己的 `window_id`、`owner_window_id` 和 `state_id`，`image_content_index` 是对应图像在 `content` 里的从零开始的索引。坐标点击使用弹层的状态和图片坐标，并在当前窗口组仍位于前台时复核归属、画面和命中位置。弹层消失时返回 `PopupChanged`，并在主窗口可用时读回其状态。

`no_activate:true` 表示窗口声明了 Win32 的 `WS_EX_NOACTIVATE`。它在后台时，前台按键和文字输入会返回 `KeyboardTargetUnavailable`。有关联主窗口时，回包会观察主窗口，供调用方核对焦点后选择输入目标。

MCP 客户端可发送 `notifications/cancelled`，其中 `params.requestId` 使用原请求的 JSON-RPC ID。客户端携带初始化返回的 `Mcp-Session-Id` 后，各会话可独立取消自己的请求。排队中的请求会退出队列，原生进程在每个输入阶段前检查取消。已投递的 Windows 输入可能已经生效，用下一次 `get_window_state` 确认实际界面。取消的工具调用以空响应结束，`control.timing` 记录 `error=Cancelled`。 [MCP 取消规范](https://modelcontextprotocol.io/specification/2025-11-25/basic/utilities/cancellation)

输入动作显示随 DPI 缩放的陶土红虚拟光标。键盘操作的提示直接画在目标输入框或当前焦点控件上。点击和滚动的移动动画最长 150 毫秒，动作完成时直接落到目标。提示约 10 秒后淡出。支持 UIA 的按钮和滚动区域优先调用控件动作。需要注入坐标鼠标输入时，移到目标、投递动作和恢复真实鼠标位置在同一个 Windows 输入批次内完成。透明提示层在独立线程绘制，不抢焦点，不截获鼠标，也不进入 AI 截图。

在「电脑控制 → 本机应用 → 分析应用」选择窗口，点击「分析」可查看 UI Automation 控件树和按原生边界绘制的窗口布局。当前窗口列表连续滚动，显示应用图标，并按窗口类可识别的框架分组。控件图层支持横向滚动。按住左键拖动画布，单击选择控件，Ctrl+滚轮缩放，点击比例回到 100%。「适应」旁的放大按钮在独立窗口打开同一布局，按 Esc 返回分析页。选中控件可查看角色、Automation ID、屏幕坐标和 Windows 提供的控件模式，也可在真实窗口上高亮。需要图像时点击「查看截图」。分析读取使用自己的观察，Agent 已取得的 `state_id` 可以继续用于原操作。

目标显示器的工作区顶部显示一条带箭头的任务流水线。调用较多时用两侧按钮横向查看。调用结束后，点击任一步会定位到对应 Trace，展开当时的请求、响应和执行阶段。「电脑控制 → 预览顶部卡片」打开示例卡片，再点同一个按钮关闭。

「电脑控制 → 查看 Trace」左侧列出任务与会话。右侧可按步骤或时长选择调用，详情显示目标、参数、执行结果，以及各阶段的起点和耗时。需要核对协议字段时可打开原始请求或响应。带同一个 `task_id` 的调用跨 MCP 会话合在一起，会话标识保留在每次调用详情里。省略 `task_id` 的操作按会话显示。独立的 `system_status` 连接检查保存在原始记录中。记录保存在当前用户的 YTray `ComputerControl\Trace` 目录，保留最近 300 次或 24 MiB。响应包含文本、原生界面和图像类型，图片字节留在原回包中。完成记录异步写入，重启后可继续查看。

Agent 为每个任务生成全局唯一的 `task_id`，重连后继续使用同一标识。`structuredContent.task` 返回调用历史和当前断点，`structuredContent.operation.steps` 包含实际阶段、状态和耗时。失败后可先用同一 `task_id` 读取 `get_window_state` 确认已发生的动作。窗口已关闭或启动结果不明时可读取 `list_windows`。决定下一步后，把 `task.checkpoint.id` 作为 `resume_from` 传给该调用。恢复只执行这次明确请求的操作。旧客户端省略 `task_id` 时仍可查看单次操作的流水线。

`system_status` 返回 `version`、`build_id`、`worker_build_id` 和 `worker_pid`，可核对实际加载的主程序与控制进程是否为同一构建。构建标识来自已加载程序集，重启后更新，不依赖界面中的版本号或磁盘上的文件时间。

远程观看与本地观看使用相同的操作反馈。提示层不设置 Windows 的系统级屏幕捕获排除，避免 UU 远程、远程桌面和录屏把光标、卡片及边缘光过滤掉。YTray 复制屏幕图像时只短暂隐藏与截图区域相交的提示层，截图结束立即恢复。

默认上下文为当前窗口的完整精简快照：只显示可见控件、短文本和当前值，去掉容器层级、隐藏扩展、屏幕外内容及重复标签；保留原控件编号。控件正文只在 `content[].text` 中出现一次，`structuredContent` 保留 `window_id`、标题、窗口列表、图片尺寸和裁剪信息，不再重复整棵树。读取具体控件可用 `get_window_state({"window_id":123,"query":"搜索"})`；`detail:"full"` 返回完整树，并兼容 `structuredContent.tree_markdown` 字段。快照不依赖客户端历史，也没有增量游标。

近期控件引用先核验当前控件身份和位置。组合输入只在结束后观察一次界面。默认滚动可用窗口几何定位，坐标输入可用近期有效截图，页面加载期间按文本轮询并按需截取最终画面。组合输入失败会停止后续步骤，保留底层具体错误原因和错误步骤。若提交失败但文本已输入，错误中会标记 `text_sent:true`，客户端可从当前界面确认后继续。

在 `%LOCALAPPDATA%\YTray\Logs\ytray.log` 中搜索 `control.timing` 可查看工具耗时、预检与读回次数、截图次数、错误码和控制进程 PID。记录内容仅包含阶段和结果元数据。

每次应用窗口的最终观察带一行焦点与文本选区摘要，例如 `Focus: [45] | selected: "yaklang.io"`。选中文字最多显示 160 字符，正文不在元数据中重复；`structuredContent.focus` 只保留状态、控件编号和选区状态。窗口未在前台时明确返回 `other_window`，控件不支持选区或提供者未及时响应时返回 `unavailable`，不会把未知选区当作空选区。补充读取有 200 ms 上限，不参与内部输入预检和加载轮询，也不会改变焦点或选区。

`get_window_state` 可传 `region:{x,y,width,height}`，按控件边界读取与区域相交的可访问控件及文字。坐标沿用整个窗口图片的像素坐标，默认长边 1400；若截图使用其他 `max_image_dimension`，区域读取传相同值。区域坐标由当前窗口尺寸计算，不依赖之前的截图或客户端状态。区域读取默认不附截图；显式 `include_screenshot:true` 仍返回完整窗口图片，便于继续使用同一坐标系。原控件编号可直接用于下一次输入；`query`、`detail:"full"` 仍可结合使用。区域外的选中文字不带入结果，区域内也只报告选区状态。缺少文字或达到读取上限时会明确标记；图片/画布未暴露的文字不会被当作 OCR 结果。

同一完整 HTTP/HTTPS 目标的标题、URL、缩略图等链接在精简快照中只保留一个原始编号，优先保留焦点链接或可读标题。不同路径、查询参数、锚点保持区分；`duplicate_links_omitted` 报告合并数量，`detail:"full"` 保留全部别名。区域读取会核对前台控件的命中位置，剔除确认被编辑框/按钮覆盖的文字及重复 URL 别名；保留有名称的主要操作控件。刷新后也不会把已确认在屏幕外的标签重新作为无坐标文字带回来。

```json
{"window_id":123,"region":{"x":100,"y":105,"width":555,"height":22}}
```

上例直接取得搜索栏附近的精简文字，不需要先创建会话。激活窗口也支持 `include_screenshot:false`；常规动作继续自动返回最新状态。

UI Automation COM 负责读控件、聚焦、调用控件和滚动。user32 负责坐标输入和按键，GDI / PrintWindow 负责截图。`YTray.exe --native-control-worker` 是同一个程序的内部工作模式，不加载托盘、用户配置或浏览器服务；私有 stdio 与创建时绑定的 kill-on-close Job Object 保证控制进程可独立恢复。无需下载或安装控制组件，没有外部驱动会话、授权租期或空闲超时。

提供 x64 / x86 构建，分别使用同架构的原生控制工作进程，UIA 支持跨应用进程访问；未单独构建原生 ARM64 版本。RDP、跨屏与不同 DPI 仍需扩大实机覆盖。复制配置用于本机客户端，网页跨来源接入尚未提供设置入口。桌面端点不公开任意 shell、文件路径、JavaScript 或 raw CDP；现有 Yakit 浏览器 Pipe 保留原有消息。

### 本机验证

构建与测试使用 `windows/global.json` 指定的 .NET SDK；它仅是开发工具。目标框架是 `net472`，引用程序集通过 NuGet 恢复，发布包使用 Windows 自带的 Framework。

```powershell
pwsh -File windows/build.ps1 -Release -Test -Architecture amd64
pwsh -File windows/test-system-control.ps1 -Configuration Release -Suite Protocol
pwsh -File windows/test-system-control.ps1 -Configuration Release -Suite Lifecycle
pwsh -File windows/test-system-control.ps1 -Configuration Release -Suite Authorization
pwsh -File windows/test-system-control.ps1 -Configuration Release -Suite Desktop -Interactive
pwsh -File windows/test-system-control.ps1 -Configuration Release -Suite AlwaysOn
windows/src/bin/Release/YTray.exe --capture-control-review windows/artifacts/control-ui-review
```

`Desktop -Interactive` 仅对独立 WPF fixture 输入，覆盖后台控件点击、中文/emoji、滚动、同标题窗口、缩放坐标和前台回车读回。`AlwaysOn` 使用真实组件空闲 130 秒，再验证崩溃自动恢复、客户端结束操作及重启后沿用原配置。授权测试覆盖关闭期间拒绝连接、重新开启后复用凭据，以及刷新后拒绝旧凭据。协议/生命周期测试覆盖乱序回复、stderr 排空、坏帧、超时、父进程强杀和 Job 子进程清理。TRX 与 UI PNG 位于忽略提交的 `windows/artifacts/`。

## ★ Chrome 任务栏图标区分（AUMID）

macOS 版本通过 Dock 角标（A/B/C）区分实例图标。Windows 版本使用 **AppUserModelID (AUMID)**、窗口级 `RelaunchIconResource` 和启动前 WinEvent Hook 实现等价效果：

1. **启动前生成稳定实例身份**：AUMID 由浏览器类型、Dock 角标和持久化实例 UUID 组成，例如 `YTray.Chrome.InstA.<uuid>`；同一历史实例恢复后保持不变，不同实例不会合并到同一个任务栏组。
2. **启动前准备 ICO 和 `.lnk`**：`BrowserProcessIcon` 用 GDI+ 合成浏览器图标与彩色字母角标，快捷方式提前写入相同 AUMID 和 ICO。沿用 Windows 左上角布局，保留 Chrome for Testing 的右下标记；为 16–256px 输出独立 ICO 帧，按底色选择对比度至少 4.5:1 的黑字或白字。
3. **先启用 Hook，再启动 Chrome**：`BrowserWindowTaskbarController` 的独立 STA 线程先注册并运行 WinEvent 消息循环，确认 ready 后 `BrowserLauncher` 才调用 `Process.Start`，避免 Chrome 窗口抢在 Hook 前出现在任务栏。
4. **暂存首次展示**：Chrome 创建顶层窗口时使用 DWM cloak 暂时阻止画面呈现，同时临时设置 `WS_EX_TOOLWINDOW` 取消任务栏资格。这里不使用 `SW_HIDE`，不会打断 Chromium 的 GPU/DWM 首次初始化。
5. **写入并稳定窗口属性**：等待 Chrome 自己生成非空原生 AUMID 后，通过 `SHGetPropertyStoreForWindow` 写入实例 AUMID 和 `System.AppUserModel.RelaunchIconResource`。属性连续稳定 250ms 后恢复窗口样式并解除 cloak，因此第一枚任务栏图标就是带 A/B/C 角标的版本。
6. **持续管理新窗口**：控制器在浏览器进程生命周期内继续处理 `Ctrl+N` 等后续新窗口；进程退出或 YTray 关闭时恢复所有暂存窗口并释放 Hook。

如果当前系统无法建立 WinEvent/DWM 暂存，程序会回退到窗口可见后的 AUMID/ICO 设置，不影响浏览器实例启动。

## 目录结构

```text
windows/
├── YTray.sln
├── build.ps1                           # 构建 + 测试脚本
├── src/
│   ├── YTray.csproj
│   ├── App.xaml / App.xaml.cs           # 入口、命令行模式（--probe-aumid / --smoke-browser）
│   ├── Models/Models.cs                  # 数据模型（对等 Models.swift）
│   ├── Native/                           # P/Invoke（Win32 / ShellLink / WindowEnum）
│   ├── Core/                            # 核心逻辑
│   │   ├── InstanceStore.cs             # 状态管理 + 进程生命周期
│   │   ├── BrowserLauncher.cs           # 参数构建 + 进程启动
│   │   ├── AumidResolver.cs            # ★ 稳定实例 AUMID + Chromium 原生 AUMID 回退解析
│   │   ├── BrowserProcessIcon.cs        # 图标合成 + .lnk 创建
│   │   ├── BrowserWindowTaskbarController.cs # 启动前 Hook + DWM cloak + 窗口属性稳定
│   │   ├── SystemBrowserDiscovery.cs    # 浏览器发现（注册表 + Program Files）
│   │   ├── ScreenshotService.cs          # CDP 截图/导航/页面状态
│   │   ├── ProxyConnectivityChecker.cs  # 代理检测
│   │   ├── ProxyAuthenticationExtension.cs
│   │   ├── RuntimeInstaller.cs           # Chrome for Testing 下载安装
│   │   └── StatePersistence.cs           # state.json + ACL
│   └── Views/                           # WPF UI
│       ├── TrayApp.xaml.cs              # 托盘 + 菜单 + 小组件
│       ├── WidgetView.xaml              # 托盘小组件
│       ├── ManagerView.xaml             # 管理窗口
│       ├── CustomLaunchWizard.xaml      # 4 步启动向导
│       └── Pages/                       # 快速配置/运行时/设置/运行与历史/插件
└── tests/YTray.Tests/                   # MSTest（对等 BrowserLauncherTests）
```

## 构建与验证

### 依赖

- .NET 10 SDK 和 PowerShell 7.2+；不要求 Visual Studio，.NET Framework 4.7.2 引用程序集通过 NuGet 自动恢复
- NuGet 包在构建时自动还原（Newtonsoft.Json / MSTest 等）
- `-Package` 使用 Costura 嵌入 HandyControl / Newtonsoft.Json 等托管依赖，输出 `YTray.exe` 与很小的 `.exe.config`；不打包 .NET 运行时或外部电脑控制引擎
- `-Package` 使用 Node.js 22 和 pnpm 从 `browser-extension/` 构建 Yakit Browser Agent 的企业版，校验并嵌入 EXE。
- 正式版启动后会读取 YTray OSS `latest.json`；用户可在设置页查看下载进度，安装包通过大小与 SHA-256 校验后由 Inno Setup 静默替换并自动重启

### 构建

```powershell
pwsh -File windows/build.ps1
# Release:
pwsh -File windows/build.ps1 -Release
# 生成单文件 windows/artifacts/amd64/YTray-{版本}-windows-amd64.exe：
pwsh -File windows/build.ps1 -Release -Test -Package
# 构建 + 测试:
pwsh -File windows/build.ps1 -Test
```

或直接使用 SDK：

```powershell
dotnet build windows\YTray.sln -c Debug
```

### 测试

```powershell
pwsh -File windows/build.ps1 -Test
```

测试覆盖：应用更新版本比较与架构选择、Dock 角标序列/校验、浏览器类型推断、HTTP 代理规范化、代理探测请求/响应解析、启动参数隔离边界、自定义参数防护、插件加载、Chrome for Testing 标志、会话恢复、命令行扩展能力、稳定实例 AUMID、Windows Shell PropertyKey 和 PROPVARIANT 生命周期。

Windows 便携产物为 `YTray.exe` 与 `.exe.config`，同时带有经过大小和 SHA-256 校验的 Yakit Browser Agent。安装包包含完整电脑控制功能；启动或开启控制时不再下载组件。目标机器使用系统内置的 .NET Framework 4.7.2 或更高的就地兼容版本。浏览器插件首次启动会默认启用，之后仍可在插件页更新、重新下载或移除。安装包明确拒绝 Windows 10 1809 以前的系统。

### 发布体积

完整离线产物不携带独立 .NET 运行时或外部控制引擎。原生控制工作进程复用同一个 EXE，Windows 10 1809 与更新系统内置的 Framework 提供执行环境。构建时限制 EXE 不超过 20 MiB，并输出 EXE 和安装包大小，防止大依赖重新进入分发包。

2026-11-09 本地完整离线产物对比（MiB，包含浏览器插件与原生电脑控制）：

| 架构 / 产物 | 原自带 .NET 10 和外部引擎版本 | 原生版本 |
| --- | ---: | ---: |
| x64 EXE | 117.6 | 5.27 |
| x64 安装包 | 109.2 | 4.65 |
| x86 安装包 | — | 4.52 |

x64 安装包减少约 95.7%。这些是完整首装体积，没有把必需的运行时或控制组件转移到首次下载。

便携模式请将 `.exe.config` 与 EXE 放在一起；正常用户直接安装单个 `-setup.exe` 即可。

### 命令行模式

```powershell
# 探测 Chrome 窗口的真实 AUMID 并与 Chromium 规则复算值比对
YTray.exe --probe-aumid "C:\Program Files\Google\Chrome\Application\chrome.exe"

# 端到端冒烟：启动真实 Chrome 实例，验证 AUMID 解析 + CDP 截图
YTray.exe --smoke-browser "C:\Program Files\Google\Chrome\Application\chrome.exe"
```

## 实例主题与外观验证

新 Profile 默认接收与角标相同的 Chromium 自动主题。设置中的“使用 A/B/C/D 独立主题色”只影响之后创建的 Profile；历史恢复（包括代理认证的启动流程）不会重新安装主题，因此保留用户已有的外观选择。关闭此选项也不会去掉任务栏和列表中的彩色身份标识。

```powershell
# 使用隔离的 A–F 测试数据，渲染所有页面、向导、明暗小组件、下拉菜单、历史、空状态和缩略图
windows/src/bin/Release/YTray.exe --capture-design-review windows/artifacts/design-review

# 本机 Chrome 真机验证：A–D 颜色落盘、窗口 AUMID/图标资源、CDP 页面及修改主题后的历史恢复
windows/src/bin/Release/YTray.exe --smoke-identities "C:\Program Files\Google\Chrome\Application\chrome.exe" windows/artifacts/identity-smoke
```

设计验证输出 `capture-complete.txt`、截图索引与联系表；真机验证输出 `identity-smoke.json`、浏览器截图和 `smoke-complete.txt`。失败返回非零退出码并输出错误文件。两种模式的测试状态只保存在指定目录；真机模式会关闭自己启动的测试浏览器，保留测试 Profile 供复核。自动测试另外验证原有小组件在明暗/系统主题间切换后仍使用正确的文字、操作图标和输入框边框颜色。

## Chrome 插件加载与故障恢复

YTray 不再按浏览器名称直接拒绝加载插件。启动后使用浏览器级 CDP `Extensions.getExtensions` 检查已启用的插件；缺失或禁用的插件通过 `Extensions.loadUnpacked` 加载，并核对返回的 ID、目录和启用状态。已加载插件不会重复加载。普通新版 Chrome 不再携带会干扰新接口的旧 `--disable-extensions-except` 参数；支持旧命令行方式的浏览器保留原有路径。

启动期间先停留在空白页，插件就绪后再打开内置插件初始化页或目标页面。Chrome 的代理认证插件也使用同一加载机制。自定义向导允许普通 Chrome 选择插件，历史恢复保留现有 Profile 和主题。

仅在实际加载失败后显示完整错误原因。选择“不加载插件并启动”会关闭未完成的浏览器，并重新启动本次配置；同时禁用该次运行中的扩展，避免旧 Profile 或部分成功加载的插件残留。全局插件设置不变。取消会清理未完成的实例、保留旧历史。代理认证插件未就绪时不允许跳过，防止认证失效后仍打开目标页。

本地真实 Chrome 验证可在测试前设置以下环境变量（使用独立临时 Profile，并关闭自己创建的浏览器）：

```powershell
$env:YTRAY_TEST_CHROME = 'C:\Program Files\Google\Chrome\Application\chrome.exe'
$env:YTRAY_TEST_CAPTURE = "$PWD\windows\artifacts\extension-fallback-review"
pwsh -File windows/build.ps1 -Test
```

该验证实际点击小组件、向导和确认弹窗，检查直连、自定义启动、历史恢复的插件启用状态、页面脚本注入、内置插件的实例身份绑定及截图。代理测试使用不会向外转发的本地测试服务器，真实返回 HTTP 407 并核对 Chrome 提交的认证信息。还覆盖部分插件加载失败后的取消、重试、历史保留和认证阻断。输出包含明暗弹窗截图和 `extension-api-smoke.txt`。详情见 [接口验证说明](docs/chrome-extension-api-review.md)。

## 数据位置

```text
%LOCALAPPDATA%\YTray\
├── state.json              # 运行时/插件/实例/设置（ACL 限制为当前用户）
├── Profiles\Inst{Badge}\   # 每个 Chrome 实例的独立用户目录
├── ProcessIcons\           # 合成图标 .ico/.png + 实例 .lnk
├── Thumbnails\             # 自动缩略图
├── ProxyAuth\              # 代理认证临时扩展
├── Runtimes\               # 安装的 Chrome for Testing
└── Logs\                   # 实例启动日志
```

手动截图保存在 `%USERPROFILE%\Pictures\YTray\`。
