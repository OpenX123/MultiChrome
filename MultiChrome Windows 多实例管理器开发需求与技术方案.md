# MultiChrome Windows 多实例管理器开发需求与技术方案

MultiChrome 是一个个人自用的 Windows 桌面工具，用来统一管理已有的 50 个以上 Chrome 独立实例。在一个列表里完成查找、分组、启动、正常关闭、恢复和窗口排列，现有浏览器继续使用各自的数据目录。

首版采用 Rust、Tauri 2、React/TypeScript、SQLite 和 Windows 原生 API。界面借鉴 GPT 的侧栏和深浅色主题，为大量环境保留紧凑的列表和批量操作。首版提供管理配置与完整 Chrome 数据的 ZIP 导出和恢复，导出的文件可手动上传百度网盘。自动云备份在后续版本复用同一种归档格式。

# 一 用户需求与首版交付

使用条件为 Windows 单机单用户，管理 50 个以上 Chrome 独立环境。

| 编号 | 需求 | 首版具体行为 |
| - | - | - |
| R01 | 接入现有环境 | 扫描正在运行的 Chrome、选择已有用户数据根目录、导入 Chrome 快捷方式。只登记路径，不搬迁登录数据。 |
| R02 | 启动和关闭 | 单个启动、定位窗口、正常关闭；重复启动转为定位已有窗口；关闭超时显示原因。 |
| R03 | 运行状态 | 显示运行、后台运行、启动中、关闭中、已停止、未知、失败；显示窗口数量和最后使用时间。 |
| R04 | 分组与查找 | 创建、重命名、删除分组，设置颜色，批量移动环境；按名称、账号备注和分组筛选。删除分组不删除浏览器数据。 |
| R05 | 批量操作 | 启动选中、关闭选中、启动当前组、关闭当前组；队列限流，可取消尚未执行的项目，逐项反馈结果。 |
| R06 | 自动恢复 | 管理器重开后重新识别仍在运行的实例；支持恢复上次保存的运行环境集合和窗口布局；正常退出后的网页会话由 Chrome 原生机制恢复。 |
| R07 | 账号识别 | 尽力读取 Chrome 配置中的名称、邮箱和头像元数据；允许手填账号标签，手填内容优先。不能识别时显示未知。 |
| R08 | 窗口排列 | 对选中的环境或当前分组排列窗口，支持两列、四宫格、六宫格、自定义行列、选择显示器和保存布局。 |
| R09 | 本地持久化 | 分组、环境绑定、备注、设置、快照和操作结果保存在本机 SQLite。移除管理项不删除 Chrome 用户数据目录。 |
| R10 | 管理配置 ZIP | 手动导出环境清单、分组、手填标签、设置和工作区布局，支持密码加密、导入预览、路径重绑和回退到导入前的配置。 |
| R11 | 完整 Chrome 数据 ZIP | 用户可选单个、多个或全部环境，在目标 Chrome 完全退出后导出加密 ZIP。恢复到新数据目录后可在管理器中重新绑定。 |

首版提供中文界面和 Windows x64 便携包，目标覆盖受所用 WebView2 和 Chrome Stable 支持的 Windows 10/11 版本。按当前用户运行，交付时记录实际验证的系统版本与安装权限。

50 个以上指管理规模，不代表工具能够降低这些浏览器本身的资源消耗。软件应支持至少 60 个环境条目；真实并发容量必须在用户硬件上测量。

# 二 技术选型

| 部分 | 固定方案 | 用途 |
| - | - | - |
| 语言和桌面框架 | Rust stable 与 Tauri 2 | 桌面进程、系统操作、持久化和后台任务 |
| 桌面界面 | React、TypeScript、Vite、WebView2 | 侧栏、虚拟化列表、详情抽屉、设置和任务进度 |
| 本地数据库 | SQLite 与启用 `bundled` 的 `rusqlite` | 配置、分组、快照和日志，随程序链接 SQLite |
| 进程发现 | WMI/COM 与 `Win32_Process` | 批量获取命令行、可执行文件路径、PID、父 PID 和创建时间 |
| Windows 互操作 | 微软 `windows` crate | Win32 窗口 API、目录身份、显示器与 DPI、Shell Link COM |
| 浏览器增强 | Tokio WebSocket 客户端与 `serde_json` | 直接调用少量 CDP 方法 |
| 备份归档 | `zip` crate，启用 AES 与 ZIP64 | 加密、流式导出、预览校验和恢复 |
| 测试 | Rust 单元和集成测试、Windows 实机验收 | 参数解析、身份判定、选择范围、恢复和备份 |
| 发布 | Tauri CLI，`x86_64-pc-windows-msvc` | Windows x64 便携 ZIP 与内置 WebView2 安装程序的离线安装包 |

使用兼容的稳定依赖并提交 `Cargo.lock` 与 `package-lock.json`。Windows 开发机安装 Rust MSVC 工具链、Microsoft C++ Build Tools、Node.js 和 WebView2。[Tauri 开发环境](https://v2.tauri.app/start/prerequisites/) · [微软 windows-rs](https://github.com/microsoft/windows-rs) · [rusqlite 构建说明](https://github.com/rusqlite/rusqlite#notes-on-building-rusqlite-and-libsqlite3-sys)

工程采用一个 Tauri 应用，前端在 `src/`，Rust 核心和 Windows 集成测试在 `src-tauri/`。Tauri 命令接收明确的操作、环境 ID 和用户通过文件对话框选择的路径。Rust 统一验证操作目标和权限，前端只加载随程序交付的资源。

# 三 管理对象必须分清

| 对象 | 含义 | 身份规则 |
| - | - | - |
| BrowserEnvironment | 一个 Chrome 用户数据根目录 | 应用生成的 GUID；规范化根目录用于唯一性判断 |
| ChromeProfile | 根目录下的 Default、Profile 1 等子配置 | 环境 ID 加子目录名称 |
| RuntimeInstance | 当前运行的浏览器主进程 | PID 加进程创建时间，并核对可执行文件与数据根目录 |
| BrowserWindow | 当前实例拥有的一个顶层窗口 | 当前有效 HWND；每次操作前重新验证归属 |
| WorkspaceSnapshot | 一次可恢复的运行环境集合与布局 | 快照 GUID、版本和保存时间 |

Chromium 的 Profile 是 User Data 根目录的子目录。chrome://version 中 Profile Path 的父目录才是用户数据根目录。不能把 Default 这个目录名、窗口标题或邮箱当成环境唯一标识。[Chromium 用户数据目录说明](https://chromium.googlesource.com/chromium/src/+/main/docs/user_data_dir.md)

例子：

```text
D:\ChromeEnvs\work-a\Default
D:\ChromeEnvs\work-b\Default
```

这代表两个不同的环境，因为用户数据根目录分别是 work-a 和 work-b。

```text
C:\Users\Example\AppData\Local\Google\Chrome\User Data\Default
C:\Users\Example\AppData\Local\Google\Chrome\User Data\Profile 1
```

这通常是同一个用户数据根目录下的两个 Profile。首版按共同运行环境管理，显示“共享浏览器进程”。在没有可靠归属信息时，不提供假装精确的“仅结束其中一个 Profile 的进程”功能。

持久化身份与运行时身份分离。PID、HWND、CDP targetId 和 windowId 都不能作为跨重启永久标识。

# 四 主界面和操作流程

使用原创的 GPT 风格界面，采用可折叠侧栏、清晰的层级和浅色、深色及跟随系统主题。主区域保持紧凑，集中展示运行状态和常用操作。

| 区域 | 内容 |
| - | - |
| 左侧 | 全部环境、运行中、未运行、未分组、自定义分组；分组显示数量 |
| 顶部 | 搜索、扫描现有实例、添加环境、导入快捷方式、恢复上次工作区 |
| 主表格 | 勾选框、名称、账号标签、分组、状态、窗口数、最后使用时间、操作 |
| 批量工具栏 | 启动选中、正常关闭选中、移动分组、排列选中窗口；显示实际选中数量 |
| 右侧详情抽屉 | 数据根目录、Chrome 路径、子 Profile、账号来源、最近错误、启动设置 |
| 底部 | 队列进度、成功和失败数、可展开的失败原因 |
| 设置 | 启动并发数、恢复开关、默认布局、日志目录、托盘行为、备份与恢复 |

「备份与恢复」提供「导出管理配置」「备份 Chrome 数据」和「从 ZIP 恢复」。完整备份界面显示选中范围、需退出的 Chrome 环境、估算占用和进度。导入先显示备份内容、版本、路径冲突和待重绑条目，再确认应用。

双击正在运行的环境应定位其窗口；多个窗口时弹出该环境的窗口列表。Windows 不允许抢占焦点时，闪烁任务栏或给出定位提示，不能伪造定位成功。

切换筛选条件时清空原有选择，避免隐藏条目被误批量操作。批量按钮默认作用于选中条目；“当前组”按钮必须明确显示目标组和数量。

退出管理器不关闭 Chrome。关闭主窗口是否最小化到托盘可配置；“退出管理器”和“关闭浏览器环境”是两个独立动作。

# 五 扫描和导入现有 Chrome

## 扫描运行实例

一次批量查询 Win32_Process，读取 CommandLine、ExecutablePath、ProcessId、ParentProcessId 和 CreationDate。这些字段由 Windows 官方 WMI 类提供。[Win32_Process 文档](https://learn.microsoft.com/en-us/windows/win32/cimwin32prov/win32-process)

实现要求：

1. 按 Chrome 在 Windows 上的命令行语义解析中文、空格和引号。目录参数读取同一个参数项里的 `--user-data-dir=路径`，空格后另起的路径视为独立参数。检查注册表 `UserDataDir` 策略是否覆盖目录。验收时用 `chrome://version` 的 Profile Path 对照实际目录。[Chromium 参数解析](https://chromium.googlesource.com/chromium/src/+/main/chrome/install_static/install_util.cc#840) · [Chromium Windows 目录解析](https://chromium.googlesource.com/chromium/src/+/refs/heads/main/chrome/install_static/user_data_dir.cc#120)

2. 排除带 --type=renderer、--type=gpu-process 等标记的子进程，识别浏览器主进程。

3. 依据参数、策略和可执行文件渠道确定有效的数据根目录。缺少有效参数且默认目录可以确认时才关联标准目录。路径或策略有歧义时列入待绑定。

4. 遇到相对路径、缺失路径、无权限读取的进程时，显示待确认或未知，不能猜测后执行关闭。

5. 路径转为规范化绝对路径，Windows 下大小写不敏感。对于 junction、符号链接和路径别名，使用真实目录身份或最终路径避免重复管理。

6. 只操作当前 Windows 用户和当前交互会话内、归属已确认的实例。

7. 展示待导入列表后登记环境；扫描本身不得启动、停止或迁移任何 Chrome。

刷新策略：约每 3 秒做一次批量进程快照，每 1 至 2 秒刷新窗口；在点击启动、关闭或排列时额外做一次针对性的归属核验。不要为每个环境单独启动 PowerShell 或单独执行 WMI 查询。

## 导入目录和快捷方式

支持选择已有用户数据根目录，以及解析 .lnk 的目标路径和启动参数。先显示解析结果，再登记绑定。目录校验可以检查 Local State、Default 或 Profile 子目录；空的新目录只通过明确的“新建环境”入口创建。

不递归扫描整个硬盘，不复制现有 Cookie 或密码，不把原目录迁到管理器自己的目录。初版仅移除管理记录，不提供删除用户浏览器数据的按钮。

# 六 启动和运行状态

启动使用 Rust `std::process::Command` 或 Tokio 的同类接口，直接执行登记的 Chrome 可执行文件，逐项传入参数。将 `--user-data-dir=路径` 作为一个完整参数，复用登记的用户数据根目录。启动前检查目录策略是否改变有效目标。

每个环境使用独立的异步操作锁。流程为：

1. 获取环境锁并重新扫描。

2. 已运行则定位窗口，不创建第二个同目录实例。

3. 验证目录、可执行文件与操作权限。

4. 使用参数数组启动。

5. 通过新的进程和窗口快照确认真实浏览器主进程。

6. 更新状态与最后使用时间。

启动请求可能转交已有 Chrome 进程，启动器随后退出。以重新扫描发现的浏览器主进程为准，操作前核对 PID、创建时间和环境归属。[Win32_Process 关于 PID 复用的说明](https://learn.microsoft.com/en-us/windows/win32/cimwin32prov/win32-process)

至少实现以下状态：

```text
Stopped
Starting
Running
RunningWithoutWindow
Closing
Blocked
Unknown
Failed
```

“没有找到窗口”不能直接判断进程已退出；“权限不足”不能显示为已停止。状态来自实际观测，不由按钮点击结果直接决定。

批量启动默认并发 2，可在设置中调整；单项失败不阻止其余项目。取消只停止尚未执行的项目，已经启动的浏览器保留运行。

# 七 基础管理和增强管理

| 模式 | 适用情况 | 能力 |
| - | - | - |
| 基础管理 | 已经打开且没有可用 CDP 的实例；默认数据目录等 | 扫描、登记、分组、状态、定位、排列、正常请求关闭 |
| 增强管理 | 从管理器启动的非默认独立数据目录，或已有且归属可验证的 CDP 端点 | 基础能力加浏览器级正常退出、页面集合核对和更可靠的恢复验证 |

增强管理在同一个已有独立数据目录上启动，示意参数如下：

```text
chrome.exe
  --user-data-dir=<原来的非默认用户数据根目录>
  --remote-debugging-port=0
  --restore-last-session
```

最后一个参数仅在用户要求恢复时使用，不能每次普通启动都强行恢复旧会话。

Chrome 136 起，命令行远程调试开关不接受默认 Chrome 数据目录；因此不能为了增强管理复制或迁移用户主资料。新版 Chrome 另有用户主动开启并批准的现有会话连接方式，但快速首版不依赖该交互通道，也不自动修改 Chrome 设置。[命令行调试限制](https://developer.chrome.com/blog/remote-debugging-port) · [官方现有会话授权连接说明](https://developer.chrome.com/blog/chrome-devtools-mcp-debug-your-browser-session)

## 最小 CDP 客户端

只实现必要方法：

| 方法 | 用途 |
| - | - |
| Browser.getVersion | 验证连接并记录版本 |
| Browser.close | 正常退出整个浏览器运行环境 |
| Target.getTargets | 读取可识别页面集合，用于恢复核对 |
| Browser.getWindowForTarget | 按 Chrome 窗口归集页面；不可用时回退 |
| Browser.setWindowBounds | 可选，用于已匹配 CDP 窗口的布局恢复 |

Rust WebSocket 客户端负责请求 ID、响应关联、超时和断线处理。窗口相关 CDP 方法要做能力探测；CDP windowId 不是 Windows HWND，不能强制转换。

通过目标数据根目录的 DevToolsActivePort 发现随机端口。必须核验：文件格式、浏览器 WebSocket 路径、端口监听地址、监听进程 PID、进程创建时间和数据目录归属。只接受 loopback 监听。文件存在或修改时间新鲜不能单独证明端点属于该环境。

拒绝过期端口文件、被其他进程占用的端口和身份发生变化的连接。关闭前再次检查归属。不增加 --remote-allow-origins=\* 等无关放宽参数。

参考：[Chrome DevTools Protocol](https://chromedevtools.github.io/devtools-protocol/) · [Browser domain](https://chromedevtools.github.io/devtools-protocol/tot/Browser/)

# 八 正常关闭和批量关闭

所有关闭操作默认正常退出。执行前保存关闭前快照，再重新核对环境、进程和窗口。

增强管理流程：

1. 保存目标环境的运行状态和窗口布局。

2. 校验 CDP 端点及浏览器主进程归属。

3. 调用浏览器级 Browser.close。

4. 异步等待实际进程退出。

5. 超时或进程仍存活时显示关闭未完成，不自动强杀。

基础管理流程：

1. EnumWindows 获取全部顶层窗口。

2. GetWindowThreadProcessId 将窗口关联到已确认的浏览器主进程。

3. 仅向属于目标环境的浏览器窗口发送 WM_CLOSE。

4. 等待实际关闭；遇到未保存提示或权限问题显示待处理。

Windows 允许应用在处理 WM_CLOSE 时请求确认，因此发送消息成功不代表窗口已经关闭。[EnumWindows](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-enumwindows) · [WM_CLOSE](https://learn.microsoft.com/en-us/windows/win32/winmsg/wm-close)

一个实例可能有多个窗口，不能只调用 Process.MainWindowHandle。也不能把逐个关闭窗口当成保留完整浏览器会话的等价操作：Chrome 可能将先关闭的窗口视为用户主动关闭。

强制结束是独立菜单操作，默认不用于批量正常关闭。只有用户明确选择时，才核对目标进程身份并结束该环境的进程；无可靠归属就拒绝执行。禁止按 chrome.exe 进程名全局结束，禁止使用缓存 PID 直接强杀。

管理器退出、崩溃或更新时，Chrome 必须保持运行。不要把 Chrome 放入“管理器退出即终止所有子进程”的 Job Object。

# 九 恢复上次工作区

## 恢复合同

| 场景 | 必须实现的结果 |
| - | - |
| 管理器重开，Chrome 仍在运行 | 重新识别并关联现有进程和窗口，零重复启动 |
| 经管理器正常关闭 Chrome 后恢复 | 重新启动原有环境，请求 Chrome 原生会话恢复，再恢复能够可靠匹配的窗口布局 |
| Chrome 崩溃、强杀或断电后 | 保留工作区快照并提供恢复入口，尊重 Chrome 的恢复提示，逐项报告实际结果 |
| 显示器配置改变 | 窗口回到当前可见工作区，不能恢复到已经拔除的屏幕之外 |

“自动恢复”设置在首次使用时关闭；用户启用后，管理器启动会按队列恢复所选的上次工作区，无需每次重复设置。无论此开关是否开启，都要自动重新关联仍在运行的实例。

网页会话恢复是 Chrome 原生能力。--restore-last-session 并不是崩溃后无条件恢复保证；Chromium 的注释明确避免用它强制触发崩溃恢复循环。[Chromium 会话恢复开关](https://chromium.googlesource.com/chromium/src/+/e8f9fdc8a3850c834b6994595c348f5fa3a2a6e5/chrome/common/chrome_switches.cc)

## 快照结构

快照至少保存：

- 快照 ID、结构版本、创建时间和原因。

- 应恢复的环境 ID 集合。

- 各环境的窗口数量、显示器标识、正常状态边界、最大化或最小化状态。

- 增强管理下可用的页面集合与窗口分组信息，仅用于核对和匹配。

- 最近一次恢复结果及缺失项。

实时扫描状态和恢复快照分开保存。手动快照、关闭前快照不允许被后续“运行列表为空”覆盖。普通实时检查点保留有限历史，建议最多 20 份。

恢复顺序：读取快照，扫描当前状态，关联已运行环境，限流启动缺失环境，等待 Chrome 完成初始化，重新枚举窗口，匹配布局，汇报结果。

单环境单窗口可直接匹配。同一环境多个窗口，优先根据增强模式中的页面集合匹配 CDP 窗口；基础模式只能使用确定性足够的窗口信息。标题相同、窗口数量改变或匹配有歧义时，不移动到猜测的位置；显示未匹配项，允许对这部分采用默认网格布局。

不把旧 HWND、PID 或 CDP windowId 当作恢复后的窗口身份。不会为了恢复而删除 Chrome 锁文件、修改 Preferences.exit_type 或抹掉崩溃标记。

首版不承诺恢复未提交表单、页面内存、滚动位置、下载进度和精确标签顺序。若以后要求精确保存标签组、固定标签和所有普通 Profile 的完整会话，再单独增加 MV3 扩展与 Native Messaging。

# 十 账号识别

读取 Chrome 配置文件中的账号元数据，优先容错解析 Local State 的 profile.info_cache。字段可能随 Chrome 版本变化，读取器必须容忍缺失和格式变化；文件正在写入时有限重试，不修改原文件。

每条账号信息保留来源和读取时间。用户手填标签与自动读取结果分开存储，手填内容不被刷新覆盖。

显示优先级：

1. 用户手填的环境名称和账号标签。

2. 已识别的 Chrome Profile 名称及邮箱。

3. 子 Profile 名称或目录名称。

4. 未识别。

一个环境含多个 Profile 时，在详情中列出多条，不强行选一个邮箱代表整个环境。

这里识别的是 Chrome 配置里的账号信息，可能为空或过期。网站里单独登录的 Google、Claude 或其他账号不能据此推断。首版不读取密码库、不解密 Cookie、不扫描网页内容来补猜账号。

# 十一 窗口排列与 DPI

只处理用户选中的环境或当前分组，不遍历并移动所有 Chrome 窗口。

使用 EnumWindows 与 GetWindowThreadProcessId 获取完整窗口集合，通过 SetWindowPos 或窗口位置批处理调整位置；SetForegroundWindow 用于定位，受到系统焦点规则约束时返回真实结果。[SetWindowPos 文档](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowpos)

实现要求：

- 声明 Per Monitor V2 DPI 感知。Chrome 窗口枚举和排列由 Rust 统一处理，明确区分 WebView 的 CSS 像素、Win32 坐标和显示器 DPI。

- 使用显示器工作区，保留任务栏空间。

- 正确处理副屏负坐标、125% 和 150% 缩放。

- 保存正常窗口位置和窗口状态；GetWindowPlacement 的坐标按其 API 规则转换，不能混用工作区坐标与屏幕坐标。

- 窗口最大化、最小化时不能将异常尺寸写成恢复布局。

- 显示器消失时，将边界限制到当前可见工作区。

- 50 个窗口不默认挤到一个屏幕，布局默认只针对选中项或当前组。

# 十二 模块与数据

| 文件夹或模块 | 职责 |
| - | - |
| `src/` | React 界面、主题、筛选、选择、Tauri 命令调用和任务进度 |
| `src-tauri/src/models` | 环境、Profile 元数据、运行实例、窗口、快照和操作结果 |
| `src-tauri/src/discovery` | Chrome 进程发现、参数解析、快捷方式导入、目录身份 |
| `src-tauri/src/lifecycle` | 启动、正常关闭、独立强制结束、环境锁和批量队列 |
| `src-tauri/src/windows` | 窗口枚举、归属、定位、排列、显示器和 DPI |
| `src-tauri/src/sessions` | 快照保存、恢复计划、恢复核对和缺失项 |
| `src-tauri/src/accounts` | 只读账号元数据读取、来源和手动覆盖 |
| `src-tauri/src/cdp` | 最小 CDP 客户端与端点归属验证 |
| `src-tauri/src/persistence` | SQLite、表结构迁移、一致性读取和写入事务 |
| `src-tauri/src/backup` | 备份清单、加密 ZIP、预览、完整目录归档和恢复 |
| `src-tauri/src/interop` | Win32 和 COM 封装，集中处理系统调用与资源释放 |

建议数据库保持五张表：

| 表 | 关键字段 |
| - | - |
| environments | id、name、chrome_exe_path、user_data_dir、canonical_root、launch_profile_dir、group_id、manual_account_label、profile_metadata_json、management_mode、sort_order、created_at、last_used_at |
| groups | id、name、color、sort_order |
| workspace_snapshots | id、schema_version、kind、created_at、payload_json |
| operation_logs | id、environment_id、operation、status、summary、created_at |
| settings | key、value_json |

canonical_root 建立唯一约束；环境根目录与子 Profile 分开。PID 和 HWND 是内存中的实时状态，数据库中即使保存诊断信息也不能作为下次操作依据。

便携版和安装版使用相同的 Tauri 应用标识，应用数据由 Rust 的 `app_local_data_dir()` 定位到该标识对应的 `%LOCALAPPDATA%` 子目录。程序文件和应用数据使用独立目录。浏览器数据继续保留原位。日志记录操作、状态和错误，默认不写完整网页 URL、Cookie、令牌、备份密码或启动参数中的秘密。[Tauri PathResolver](https://docs.rs/tauri/latest/tauri/path/struct.PathResolver.html#method.app_local_data_dir)

SQLite 使用短事务与串行化写入。WMI、进程等待、WebSocket、磁盘扫描和归档均在 Rust 后台执行，任务通过 Tauri 事件或通道汇报进度。主表格启用虚拟化和增量更新。应用采用单实例机制，避免两份管理器争抢同一环境。

# 十三 备份与恢复

## 首版范围与文件格式

| 导出类型 | ZIP 内容 | 使用方式 |
| - | - | - |
| 管理配置 | 环境 ID 与路径绑定、分组、手填标签、允许导出的启动选项和应用设置、工作区环境集合与窗口布局 | Chrome 可以继续运行。用户可为 ZIP 设置密码。 |
| 完整 Chrome 数据 | 一份管理配置，加上所选各环境的整个 `user-data-dir` 内的持久化文件，包含 `Local State` 和全部子 Profile 的书签、历史、扩展、站点数据与会话文件 | 可选单个、多个或全部环境。目标 Chrome 退出后打包。导出需要密码，可在另一台电脑上用该密码恢复。 |

配置通过 SQLite 一致性读事务按字段白名单导出。自动读取的账号元数据、操作日志、快照中的页面 URL、访问令牌和含秘密的启动参数不进入管理配置包。完整 Chrome 数据包按文件归档原始内容，可能包含浏览历史、站点数据和 Chrome 保存的敏感文件。还原后由 Chrome 启动时按系统保护机制读取浏览器凭据。 [SQLite 事务隔离](https://www.sqlite.org/isolation.html) · [Chromium 用户数据目录说明](https://chromium.googlesource.com/chromium/src/+/main/docs/user_data_dir.md)

ZIP 使用版本化清单和配置文档，清单记录备份类型、创建时间、环境 ID、每项文件的相对路径、大小和 SHA-256。加密包采用标准 ZIP AES-256，并使用通用文件名或数字编号，路径映射放在加密清单里。密码在本次操作中使用。归档支持 ZIP64，覆盖单个大文件、超大归档和大量文件。恢复通过应用内入口完成。 [Rust ZIP 文件选项](https://docs.rs/zip/latest/zip/write/struct.FileOptions.html)

## 完整 Chrome 数据导出

1. 按环境 ID 解析并去重数据根目录，展示选中环境、原路径、数据量、目标卷剩余空间和需要退出的实例。输出 ZIP 选择在源目录之外。
2. 对目标环境取得独占操作锁。经用户确认后，通过正常关闭流程退出原本运行的环境，并验证与目录关联的 Chrome 进程均已退出。遇到后台进程仍存活、退出超时或归属不明时报告具体环境，由用户处理后重试。
3. 在后台按根目录流式归档。清楚列出排除的运行锁、调试端口标记等临时文件，保留持久化站点数据。遇到不可读文件、符号链接或 junction 时报告具体路径，当前任务不能宣称完整成功。
4. 归档期间阻止管理器对目标环境执行启动、批量启动或工作区自动恢复。检查来源目录身份和文件变化，观察外部启动并在归档完成前重新扫描。发现目标 Chrome 被外部重新打开、来源发生变化或一致性无法确认时，中止当前归档。
5. 先写到目标卷的临时文件，完成并校验后改名为最终 ZIP，再显示路径、大小和实际结果。检查可用空间和文件系统的单文件大小上限。取消、磁盘写满或进程重开时保留已有备份，清理本次未完成文件。可由用户在任务结束后选择重新打开本次主动关闭的环境。

## 从 ZIP 恢复

1. 选包后先校验格式版本、清单、密码、归档大小与必要字段。预览环境、分组、将更新的配置、冲突和缺失路径。损坏包、错误密码和不兼容版本在提交恢复前给出明确结果。
2. 管理配置在保留恢复前副本后通过 SQLite 事务应用。以环境 ID 和规范化数据根目录查重，预览时由用户确认如何处理冲突。原目录或 Chrome 路径找不到时标记待重新绑定。导入的启动路径和参数按本机规则验证，由用户确认后再启动或启用导入的自动恢复设置。
3. 完整数据由用户选择要恢复的环境及新目录。按验证过的清单预估目标卷所需空间，先流式解压到同卷的独立暂存目录。拒绝越界路径、绝对路径、Windows 保留名、备用数据流、归一化后重名和清单外的条目。校验实际字节数及每项 SHA-256，检查归档条目、暂存路径和写入目标是否涉及符号链接或 junction。
4. 完成校验后，重新核验目标目录和浏览器运行状态，再把暂存目录改名为最终新目录。用户确认后以事务更新环境绑定。通过本地任务记录保留原绑定和提交阶段，处理目录提交与数据库更新之间的中断。原数据目录保留，可切回原绑定。
5. 用户可从新目录启动 Chrome 验证。换机时允许重选 Chrome 可执行文件与数据目录。网站登录与 Windows 用户或机器的加密状态有关，换电脑或重装后可能要重新登录。网页会话仍依赖 Chrome 的原生恢复。 [Windows DPAPI](https://learn.microsoft.com/en-us/windows/win32/api/dpapi/nf-dpapi-cryptprotectdata) · [Chrome Windows 凭据保护](https://security.googleblog.com/2024/07/improving-security-of-chrome-cookies-on.html)

## 后续自动云备份

首版将 ZIP 保存到用户选择的位置，用户用百度网盘客户端或网页手动上传。需要恢复时，先从网盘下载，随后在 MultiChrome 中导入。

后续由云端存储接口上传已校验的加密 ZIP，继续使用相同的清单和恢复逻辑。接入百度网盘时实测授权、应用可写目录、分片上传和文件大小限制。计划任务记录每次上传结果并支持失败重试。计划完整备份遇到运行中的环境时提示待处理，用户确认退出后才开始打包。 [百度网盘开放平台](https://yun.baidu.com/union/openAbility/openCapabilityDetails)

# 十四 开发顺序

## 里程碑一 验证真实实例归属

先写最小 Windows 验证程序，使用两个专用测试用户数据目录：

- 能发现两个独立实例，且二者都可包含 Default。

- 每个实例打开两个窗口，程序能完整枚举。

- 关闭 A 不影响 B，不影响已有普通 Chrome。

- 管理器退出后测试 Chrome 保持运行。

- 重开管理器不会重复启动已有实例。

增加带空格和中文的目录、空值的 `--user-data-dir` 及策略覆盖场景，确认程序识别的路径与 Chrome 实际目录一致。

这一阶段通过后再完善主界面。如果进程和窗口归属不可靠，先修复，不用视觉效果掩盖问题。

## 里程碑二 完成可用管理界面

实现环境导入、SQLite、分组、账号元数据、搜索、状态刷新、单项操作、队列、窗口排列及 GPT 风格的侧栏、列表和主题。先打通从扫描到操作结果的链路。

## 里程碑三 完成恢复与交付

实现增强管理、正常退出、关闭前快照、工作区恢复与异常反馈。完成两个测试环境各两个窗口的正常关闭与恢复实测，再扩大到五个真实环境和 60 条管理数据。

## 里程碑四 完成备份与 Windows 交付

完成配置 ZIP 和完整 Chrome 数据 ZIP 的导出、预览、校验与恢复。用专用环境实测原始文件归档、加密解密、恢复到新目录以及实际启动结果。验证 Windows 便携包和离线安装包，再发布首版。

开发测试只使用专门的测试目录和测试实例。对用户原有账号环境先做只读扫描，不拿现有会话做强杀、目录迁移或删除测试。

# 十五 验收清单

| 编号 | 验收场景 | 通过标准 |
| - | - | - |
| A01 | 两个独立根目录都含 Default | 识别为两个环境，互不混淆 |
| A02 | 同一根目录含多个 Profile | 显示共享运行环境，不伪装成可按 Profile 强杀 |
| A03 | 单实例有三个窗口 | 数量正确，能列出和排列全部窗口 |
| A04 | 实例由用户手工启动 | 能发现和登记，无需重启即可做基础管理 |
| A05 | 连续点击启动 | 只存在一个该目录的运行实例 |
| A06 | 关闭 A，B 和普通 Chrome 同时运行 | 只有 A 被请求关闭，其他环境保持运行 |
| A07 | 关闭被页面提示阻塞 | 状态为等待处理或失败，不自动强制结束 |
| A08 | 管理器退出或崩溃 | Chrome 保持运行，管理器重开后重新关联 |
| A09 | 中文、空格、路径别名、目录参数无值或被策略覆盖 | 解析与 Chrome 的实际路径一致，别名不重复登记，无法确认时进入待绑定 |
| A10 | PID 重用或旧 DevToolsActivePort | 拒绝使用错误进程或端点执行操作 |
| A11 | 增强模式下两环境各两个普通窗口 | 正常关闭后请求恢复，检查真实窗口数量和测试页面集合，逐项报告结果 |
| A12 | 崩溃后恢复或恢复失败 | 保留快照和真实错误，不仅凭启动成功就显示恢复成功 |
| A13 | 两屏不同 DPI，随后拔掉副屏 | 排列正确，恢复窗口仍在可见区域 |
| A14 | 按组筛选后关闭选中 | 只操作界面明确显示的选中项 |
| A15 | 账号字段缺失或有多个 Profile | 不崩溃、不猜邮箱，手填标签不被覆盖 |
| A16 | 60 条管理数据与五个真实环境 | 搜索和选择不卡死，批量队列可取消，界面保持响应 |
| A17 | 配置 ZIP 导出、上传百度网盘、下载后在新安装中导入 | 分组、标签、设置和布局恢复，缺失路径提示重绑，导入动作本身不启动 Chrome |
| A18 | 两个完整测试环境，其中一根目录有多个 Profile | 包含所选根目录各 Profile 和 `Local State`，经确认正常关闭后完成加密备份，恢复到新目录后用 Chrome 验证书签及测试资料，原目录仍可用 |
| A19 | 备份时目标已运行、后台进程未退出或被外部重开 | 明确显示待关闭或失败，禁止发布不完整的 ZIP。无关 Chrome 保持运行 |
| A20 | 错误密码、坏包、越界路径、异常大小或文件名冲突 | 在提交前拦截，不修改现有环境目录和运行配置 |
| A21 | ZIP64 大文件、空间不足、归档取消或恢复提交中断 | 大文件能够完成往返校验，失败保留原数据和已完成 ZIP。重开后可回退或恢复未完成任务 |
| A22 | Windows x64 便携包与离线安装程序 | 已有 WebView2 的机器解压可运行，缺少 WebView2 的验证机器断网以当前用户安装后可运行 |
| A23 | 浅色、深色、折叠侧栏及详情抽屉 | 搜索、状态、列表多选和批量操作在各主题下均可用 |

单元测试覆盖参数解析、路径身份、选择范围、恢复计划、备份清单兼容性和解压校验。用真实 Windows 集成场景验证进程和窗口行为以及还原后的浏览器数据。分别记录列表管理条目数、真实 Chrome 并发数、完整备份测试体积和实测结果，未覆盖的场景写入待验证项。

# 十六 本期范围与交付物

首版服务单机单用户，交付本机 Chrome 管理、工作区恢复、手动 ZIP 导出与导入。ZIP 可以经用户手动上传网盘或下载到另一台电脑后恢复。自动云备份在后续版本开发。代理配置、浏览器指纹、鼠标键盘同步、远程控制、插件市场、自动登录和内存休眠不进入本期开发。

需要交付：

1. 可编译的 Rust、React 与 TypeScript 源码，采用 MIT 许可证，提交依赖锁文件。

2. Windows x64 便携 ZIP，包含 `MultiChrome.exe`、需要随程序分发的文件和启动说明。解压运行需要电脑已有 WebView2 Evergreen Runtime。启动说明提供缺少运行时的处理方式。

3. Windows x64 NSIS 离线安装程序，使用 `bundle.windows.webviewInstallMode.type = "offlineInstaller"` 和 `bundle.windows.nsis.installMode = "currentUser"`。安装包内置 WebView2 Evergreen 独立安装程序。 [Tauri Windows 离线安装](https://v2.tauri.app/distribute/windows-installer/#offline-installer)

4. README，说明启动、扫描导入、数据位置、备份密码、手动上传百度网盘和从 ZIP 恢复的操作，以及换机后可能重新登录的情况。

5. TESTING，记录实际系统版本、Chrome 和 WebView2 版本、安装权限、测试项目、结果及未验证项。

6. 本规格要求的核心单元测试，以及可在 Windows 执行的最小集成验证。

7. 使用测试专用目录和虚构账号资料提供演示数据，界面清楚标注演示模式。

开发仓库的 Windows 构建入口

```powershell
npm.cmd ci
npm.cmd run check
cargo test --locked --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-msvc
npm.cmd run tauri -- build --target x86_64-pc-windows-msvc --bundles nsis
```

项目的 `check` 脚本运行前端类型检查，`tauri` 脚本调用仓库锁定的 Tauri CLI 并在构建时产出 Vite 前端资源。由仓库打包脚本将同一构建生成的程序文件和说明放入 Windows x64 便携 ZIP，将其与 NSIS 安装程序一并归集到 `artifacts/win-x64/`。运行测试与发布应在 Windows 环境完成，实测记录以实际执行结果为准。 [Tauri CLI](https://v2.tauri.app/reference/cli/#build)

# 十七 可直接交给 AI 的开工指令

```text
请依据这份 MultiChrome 规格，直接开发一个可运行的 Windows 桌面 Chrome 实例管理器。

用户已经有 50 个以上 Chrome 独立实例，需要启动和关闭、运行状态、分组、批量关闭、恢复上次窗口、账号识别和窗口排列。首版还需提供管理配置和完整 Chrome 数据的 ZIP 导出与恢复，用户会把 ZIP 手动上传百度网盘。

使用 Rust、Tauri 2、React、TypeScript、Vite、rusqlite、WMI/COM 与 Win32 API。Rust 统一处理系统操作、SQLite 和备份，前端通过明确的 Tauri 命令调用。增强模式在 Rust 中使用最小 CDP 客户端。

先检查开发环境，再用两个专用数据目录各打开两个 Chrome 窗口。识别各进程和窗口，验证关闭 A 后 B 和普通 Chrome 仍然运行。重开管理器时重新关联，管理器退出后 Chrome 保持运行。通过后实现完整界面和功能。

核心实现规则：

1. 一个实际的规范化 user-data-dir 是一个环境。Default 和 Profile N 是子 Profile。按 Windows Chrome 语义读取同一参数项中的 --user-data-dir=路径，检查 UserDataDir 策略覆盖。通过 PID、创建时间、目录与可执行文件复核进程身份。

2. 接入方式包括扫描已有进程、选择已有数据根目录、导入快捷方式。普通接入只登记路径，完整数据复制仅在用户发起备份或恢复时执行。

3. 使用 EnumWindows 获取全部顶层窗口，再按进程确认归属。不能只用 MainWindowHandle，也不能凭标题或邮箱判断归属。

4. 基础模式使用目标 HWND 的正常关闭请求；增强模式在原非默认数据目录上以随机本机调试端口启动，验证归属后调用 Browser.close。

5. 正常关闭超时就报告待处理，不能自动强杀。禁止按 chrome.exe 进程名全局结束。管理器退出或崩溃不得结束 Chrome。

6. 批量启动默认并发 2，可取消待执行项目；每项操作显示真实结果。所有阻塞操作离开 UI 线程。

7. 账号识别只读 Chrome 元数据，并允许手动标签优先。标明数据来源，识别不到时允许手填。

8. 保存运行环境集合、关闭前快照和窗口布局。重开先重新扫描，已运行的只关联；缺失的才启动。不能让关闭后的空状态覆盖恢复快照。

9. 使用 Chrome 原生会话恢复并核对实际结果；不能保证崩溃、未保存表单和所有页面状态完全恢复。CDP windowId 不等于 HWND，窗口身份不能跨重启复用。

10. 窗口排列只作用于选中环境或当前组，支持显示器选择、两列、四宫格、六宫格、自定义行列、DPI 和副屏拔除后的回退。

11. UI 使用原创的 GPT 风格、折叠侧栏、浅色与深色主题、紧凑列表和详情抽屉。保留搜索、多选、分组、状态、窗口数、账号标签及批量操作。核心按钮接入实际 Windows 功能。

12. 在设置中实现管理配置 ZIP 和完整 Chrome 数据 ZIP。配置走 SQLite 一致性读取。完整备份按所选根目录在 Chrome 完全退出后执行，采用 ZIP AES-256 和 ZIP64。实现导入预览、安全校验、恢复到新目录、重新绑定与回退，验证正常往返和中断场景。

13. 首版交付手动备份和恢复。自动云备份后续复用同一种加密归档，按规格保留本地文件导入和导出流程。

按验收清单交付源码、Windows x64 便携 ZIP、NSIS 离线安装程序、README 和实际测试记录。浏览器集成测试使用专用数据目录。因环境限制无法实施的测试在 TESTING 记录具体条件和待验证项。
```
