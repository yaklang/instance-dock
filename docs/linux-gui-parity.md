# Linux GPUI 与 Windows WPF 界面对照

本文件以 `windows/src` 为唯一 UI 基准。macOS 仅用于核对 MCP 协议，不参与布局。
Linux 实现位于 `linux/src/gpui_ui/`，窗口尺寸、分区比例、字段顺序与文案逐项对齐。

## 1. 窗口骨架

| 项目 | Windows（WPF） | Linux（GPUI 0.2.2） | 状态 |
| --- | --- | --- | --- |
| 窗口尺寸 | 1280×804 | 1280×804 | 一致 |
| 最小尺寸 | 1060×680 | 1060×680 | 一致 |
| 标题栏 | 48 px，自绘，可拖动 | 48 px，自绘，`start_window_move` | 一致 |
| 标题栏左侧 | Logo + YTray + 「· 多身份工作台」+ 版本 pill | 同左 | 一致 |
| 标题栏右侧 | 主题按钮、最小化、最大化、关闭 | 同左；关闭走 `Action::Quit` | 一致 |
| 左侧栏 | 206 px，分组导航 | 206 px，分组导航 | 一致 |
| 内容区 | 左右 26 px、上下 20 px | 同左 | 一致 |
| 底部状态栏 | 38 px | 38 px | 一致 |
| 窗口边框 | `WindowChrome` 自绘 | `WindowDecorations::Client` | 平台差异 |
| 字体 | Segoe UI / Cascadia Mono | Noto Sans / JetBrains Mono | 平台差异 |
| 图标 | Segoe MDL2 / 矢量 Path | DejaVu Sans 字符 + 自绘 Chrome 圆标 | 平台差异 |

## 2. 左侧导航

| 分组 | 项目 | Windows Tag | Linux Page |
| --- | --- | --- | --- |
| 工作台 | 概览 | `overview` | `Page::Overview` |
| 工作台 | 实例（运行数 badge） | `instances` | `Page::Instances` |
| 浏览器环境 | 环境模板 | `environments` | `Page::Environments` |
| 浏览器环境 | 浏览器 | `runtimes` | `Page::Runtimes` |
| 浏览器环境 | 网络与代理 | `launch` | `Page::Network` |
| 浏览器环境 | 插件 | `plugins` | `Page::Plugins` |
| 智能与系统 | MCP | `mcp` | `Page::Mcp` |
| 智能与系统 | 电脑控制（状态点） | `system` | `Page::System` |
| 智能与系统 | 设置 | `settings` | `Page::Settings` |

Windows 的「开机启动」页在 0.3.5 中 `Visibility="Collapsed"`，Linux 不提供该页；
开机启动改在设置页第一组，与 Windows 设置项同名。

## 3. 概览（QuickLaunchPage）

| 区域 | Windows 控件 | Linux 控件 |
| --- | --- | --- |
| 标题 | 「运行中心」+ 说明 | 相同 |
| 运行数 | 绿点 + 「N 个实例运行中」 | 相同 |
| 运行表标题 | 「运行中的实例 · 独立用户目录与调试端口」+ 共 N 个 | 相同 |
| 运行表列 | 浏览器 / 实例 / 页面标题·地址 / 网络模式 / 调试端口 / 运行时长 / 操作 | 相同，顺序与宽度比例一致 |
| 行操作 | 聚焦、停止 | 相同 |
| 最近会话 | 「最近可恢复会话 · 完整保留…」+ 清除全部 | 相同 |
| 最近列 | 上次活跃 / 浏览器 / 实例 / 最后页面·地址 / 网络路径 / 调试端口 / 操作 | 相同 |
| 新建实例卡 | 浏览器下拉、网络二选一、启动地址、启动实例、自定义向导… | 相同；下拉以点击循环实现 |
| 默认地址 | `chrome://newtab` | `chrome://newtab` |
| 端口 | 自动避让 | `Engine::next_debug_port` |

## 4. 实例（InstancesPage）

| 区域 | Windows | Linux |
| --- | --- | --- |
| 标题区 | 「浏览器实例」+ 说明 | 相同 |
| 右侧 | N 运行中、N 历史、新建实例 | 相同 |
| 过滤 | 全部 / 运行中 / 历史 | 相同 |
| 搜索 | 实例名、网页标题或地址 | 相同，`Field::Search` |
| 运行列表 | 身份卡：图标、名称、Profile、状态、标题、URL、网络、端口、PID、聚焦、停止 | 相同 |
| 历史列表 | 名称、最后页面、最后使用、状态、恢复、删除 | 相同 |
| 详情 | 图标、名称、Profile badge、缩略图、浏览器/实例名/AppUserModelID/目录/端口/代理/插件、聚焦窗口/截图/打开目录 | 相同 |
| 左右比例 | 约 1.56 : 1 | 同左；详情 360 px |

## 5. 设置（SettingsPage）

标题右侧固定「重置默认」「保存设置」。

| 列 | 分组 | 字段/行为 | Linux |
| --- | --- | --- | --- |
| 左 | 系统与桌面驻留 | 开机自动启动开关 | 相同（XDG autostart） |
| 左 | 系统与桌面驻留 | 屏幕边缘悬浮条、左缘/右缘 | Windows 专属，Linux 不提供 |
| 左 | 界面外观主题 | 跟随系统 / 浅色模式 / 深色模式 三张卡 | 相同 |
| 左 | 默认启动参数与命令行 Flags | 默认起始地址、基准调试端口（自动避让）、附加参数多行框、填入推荐参数 | 相同 |
| 右 | 隔离实例默认行为（全局默认 pill） | 允许 Yakit 自动确认配对 | 相同 |
| 右 | 同上 | 独立身份主题色（A/B/C/D） | 相同 |
| 右 | 同上 | 限制 WebRTC 非代理 UDP 泄漏 | 相同，启动参数已落地 |
| 右 | 同上 | 忽略 HTTPS 证书校验错误 | 相同，启动参数已落地 |
| 右 | 同上 | 屏蔽浏览器桌面通知弹窗 | 相同，启动参数已落地 |
| 右 | 同上 | 启用测试模式（--test-type） | 相同，启动参数已落地 |

左右宽度按 Windows 的 1.02 : 1 分配（Linux 内容区 1026 px → 514 / 496）。

## 6. 自定义启动向导（CustomLaunchWizard）

| 项目 | Windows | Linux |
| --- | --- | --- |
| 窗口 | 740×590，独立窗口，标题栏 44 | 740×590 模态层，标题栏 44 |
| 顶部 | 「配置本次隔离实例」+ 说明 | 相同 |
| 步骤条 | 1 运行时 / 2 网络与参数 / 3 插件 / 4 确认 | 相同，顺序与副标题一致 |
| 第 1 步 | 环境模板、选择浏览器、实例数据根目录 | 相同 |
| 第 2 步 | 网络、启动地址、调试端口、Flags、四个隔离开关、隔离实例开关 | 相同 |
| 第 3 步 | 插件复选列表 | 相同 |
| 第 4 步 | 浏览器/模板/数据目录/网络/地址/端口/插件/模式复核 | 相同 |
| 底部 | 取消（左）；上一步、下一步/启动实例（右） | 相同；第 1 步隐藏上一步 |
| 按钮尺寸 | 36 px 高 | 36 px 高 |

## 7. 其他页面

| 页面 | Windows 结构 | Linux 实现 |
| --- | --- | --- |
| 环境模板 | 左列表 + 右编辑器（名称、地区、语言、时区、视口、权限） | 相同；模板持久化到 `state.json`，Ctrl+S 保存、Ctrl+Enter 应用为默认；权限写入 Chrome Preferences。向导第 1 步可直接选择模板，启动时写入语言、时区、窗口尺寸和权限 |
| 浏览器 | 重新扫描、添加本地浏览器、运行时列表、默认标记、路径、移除 | 相同；添加使用文本框，未接原生文件选择器 |
| 网络与代理 | 协议、主机、端口、备注、认证、检测连接、预设库 | 合并为代理地址、备注、认证、保存、预设库；未实现端口探测 |
| 插件 | 添加目录、插件表、默认加载、工具栏固定、详情、移除 | 目录、启停、移除；工具栏固定未实现 |
| MCP | 三个服务卡（实例编排、电脑控制、浏览器页面控制） | 单一 HTTP 服务卡；Linux 将实例编排与 8 个 desktop_* 合并 |
| 电脑控制 | 授权、Inspector、Trace、能力矩阵 | 授权、输入/截图后端、能力矩阵；无 UIA Inspector/Trace |

## 8. 托盘菜单

| Windows | Linux（ksni / StatusNotifierItem） |
| --- | --- |
| 无代理启动 | 无代理启动 |
| 使用 HTTP 代理启动 | 使用 HTTP 代理启动 |
| 显示小组件 | 不提供（Windows 专属） |
| 全部管理 | 全部管理 |
| 电脑控制… | 不提供独立入口；使用主窗口「电脑控制」页 |
| 开启/关闭电脑控制 | 不提供 |
| 开启/关闭开机启动 | 不提供；使用设置页开关 |
| 检查 YTray 更新… | 检查 YTray 更新… |
| 显示边缘小组件 | 不提供（Windows 专属） |
| 退出 YTray | 退出 YTray |

GNOME 默认不显示 SNI；需安装 AppIndicator/KStatusNotifierItem 扩展。
未安装扩展时，主窗口底部状态栏仍显示 MCP、会话与代理信息。

## 9. 快捷键

Windows 主窗口未注册自定义快捷键，仅依赖系统 Alt+F4 与文本框编辑键。
Linux 保持一致，不新增全局快捷键。

| 场景 | Windows | Linux |
| --- | --- | --- |
| 关闭窗口 | 系统 Alt+F4 / 标题栏按钮 | 标题栏关闭 / 系统快捷键 |
| 文本框全选/复制/粘贴 | WPF 默认 | Ctrl+A / Ctrl+C / Ctrl+V（当前实现 A/V） |
| 向导关闭 | 右上角 X / 取消 | Esc / X / 取消 |
| 向导上一步 | 按钮 | 上一步 / Esc |
| 向导下一步 | 按钮 | 下一步 / Enter |

## 10. 平台差异清单

| 差异 | 原因 |
| --- | --- |
| 自绘窗口边框与标题栏 | Windows 使用 `WindowChrome`；Linux X11/Wayland 使用 `WindowDecorations::Client` |
| 字体 Noto Sans / JetBrains Mono | 系统字体回退，不打包 Segoe UI |
| 托盘 StatusNotifierItem | Linux 桌面标准；GNOME 需 AppIndicator 扩展 |
| 文件选择使用文本框 | 未引入 GTK/portal 文件选择器，避免重新依赖 GTK |
| 无边缘悬浮条/小组件 | Windows 桌面专属交互，Linux MVP 不提供 |
| 无 UIA Inspector/Trace | Linux 使用 AT-SPI + 截图，Windows UIA 工具不适用 |
| 环境模板保存快捷键 | 为规避早期 GPUI 点击命中不稳定，增加 Ctrl+S / Ctrl+Enter；按钮仍可点击 |
| MCP 单服务 | Linux 将实例编排与电脑控制合并，工具名与 macOS 一致 |
| 代理协议/主机/端口合并输入 | 现有 `ProxyPreset.server` 模型为单字段；保存时统一规范化 |

## 11. 对照截图来源

| 页面 | Windows 原图 | Linux 截图 |
| --- | --- | --- |
| 主窗口 | `windows/docs/images/overview-light.png` | `linux/docs/screenshots/gpui-overview-light.png` |
| 实例 | `windows/docs/images/instances-dark.png` | `linux/docs/screenshots/gpui-instances-light.png` |
| 设置 | 仓库无 0.3.5 Windows 运行截图；以 `windows/src/Views/Pages/SettingsPage.xaml` 为准，对照 `ytray-design-concepts/production-dark-v1/06-settings.png`（设计稿，非截图） | `linux/docs/screenshots/gpui-settings-light.png` / `-dark.png` |
| 向导 | 仓库无 Windows 向导运行截图；以 `windows/src/Views/CustomLaunchWizard.xaml` + code-behind 字段顺序为准 | `linux/docs/screenshots/gpui-wizard-light.png` / `-dark.png` / `gpui-wizard-network-*.png` |

并排图：

- `docs/linux-gui-parity-images/main-light.png`
- `docs/linux-gui-parity-images/instances-dark.png`
- `docs/linux-gui-parity-images/settings-dark.png`
- `docs/linux-gui-parity-images/wizard-light.png`

注意：`windows/docs/images/overview-light.png` 的左侧栏仍是旧的扁平导航、网络为下拉框；
当前 `ManagerView.xaml` 与 `QuickLaunchPage.xaml` 已改为分组导航与直连/HTTP 双卡。
Linux 按 **当前 XAML** 实现，因此并排图左侧截图在这两处会与源码不一致，属于截图滞后，不是 Linux 自行改版。
缺失的 Windows 运行截图不伪造；设置与向导的左侧结构图已明确标注「非截图」。
