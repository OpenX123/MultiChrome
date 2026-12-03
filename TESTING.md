# MultiChrome Windows 验收记录

以下记录来自项目更名前的 ChromeDesk 开发版。在 Windows 11 企业版 x64（10.0.28000）上开发与验证。开发机 Chrome Stable 为 158.0.8127.89，已有 WebView2 Evergreen 158.0.4370.45。Chrome 进程控制测试使用独立的临时数据目录，备份测试使用合成文件。

## 可复现命令

```powershell
npm.cmd ci
npm.cmd run check
npm.cmd run build
cargo test --locked --manifest-path src-tauri/Cargo.toml --no-default-features --lib
cargo test --locked --release --target x86_64-pc-windows-msvc --manifest-path src-tauri/Cargo.toml --features custom-protocol --lib
cargo test --locked --manifest-path src-tauri/Cargo.toml --no-default-features --lib windows_smoke_two_roots_close_and_restore -- --ignored --nocapture
cargo test --locked --manifest-path src-tauri/Cargo.toml --no-default-features --lib windows_smoke_five_independent_instances -- --ignored --nocapture
cargo test --locked --release --manifest-path src-tauri/Cargo.toml --no-default-features --lib zip64_round_trips_payload_larger_than_four_gib -- --ignored
```

Chrome 实测命令会在当前桌面打开专用临时实例。ZIP64 测试需要足够的临时磁盘空间。

## 已验证

| 场景 | 结果 |
| - | - |
| TypeScript 类型检查与 Vite 生产构建 | 通过 |
| 界面交互 | 用独立 Playwright 会话验证浅色空状态、深色折叠侧栏、紧凑布局、详情抽屉、账号搜索和切换分组后清空选区 |
| Rust 发布配置测试 | 41 项通过，包含 Chrome 参数解析、快捷方式、窗口歧义匹配、目录身份和归档校验。桌面请求层实测配置 ZIP 导出、预览、导入、重绑提示和回退，并验证 60 个已登记环境能完整读取 |
| 本地个人资料扫描 | 使用一个已登记、没有运行窗口的数据根目录复现 97 份个人资料，验证按根去重且能列出各资料，跳过缺失目录和越界路径 |
| 账号归档与恢复 | 使用独立 Chrome 目录样本调用真实桌面请求，关闭并重开 SQLite 后验证归档仍在，恢复后账号重新可见。样本的 Local State、Preferences 和文件名集合保持一致 |
| 配置升级与旧备份 | 验证旧表升级、旧备份导入、别名路径合并、归档标记优先和恢复到新目录后的标记继承 |
| 账号批量操作 | 用双工作线程验证取消时保留已发出的两条请求，尚未派发的请求取消。验证筛选内重排保留筛选外的相对顺序 |
| 账号首页交互 | Playwright 使用 97 个模拟账号验证域名与未分组叠加、按范围提交批量打开、取消队列、手动排序、归档与恢复，以及从其他筛选切入「已归档」。环境关闭的四个入口都检查了数据根范围提示 |
| 未登记 Chrome 目录的完整备份 | 用临时默认数据根验证完整包带有 `Local State` 和 `Default/Preferences`，包含供恢复识别的配置绑定。加密包恢复至新目录后核对了资料文件内容 |
| 真实 Chrome 两个独立根目录 | 各开启两个窗口，核验独立进程归属、窗口排列、拒绝过期身份和调试端点、只关闭 A、A 恢复原窗口和页面，再基础关闭 B。关闭后将其中一个根做完整加密 ZIP 往返，核对恢复的 Local State 与 Default/Preferences 和原文件一致 |
| 五个真实 Chrome 同时运行 | 核验五个不同的主进程、五个独立数据根目录和五个窗口。全部正常关闭，专用临时目录已清理 |
| ZIP AES-256 与 ZIP64 | 合成多 Profile 的哈希、加密、空目录与文件往返校验通过。在 Windows 验证单文件 4,294,971,405 字节的加密 ZIP64 往返 |
| 备份与恢复失败 | 错误密码、目录穿越、真实 Windows junction、异常条目、损坏校验、中断和最终发布检查均有覆盖 |
| Windows 桌面发布版 | 便携 ZIP 解压后在本机启动。通过 Windows UI Automation 验证导航、搜索和主题控件，并在发布版的扫描对话框收到真实 Chrome 实例的一个窗口 |
| NSIS 离线安装包 | 构建成功，检查包内同时含 ChromeDesk.exe 和 WebView2 Evergreen 独立安装程序 |

## 尚待验证

- 一台没有 WebView2 的干净 Windows 机器上的完全断网安装。
- 两台不同 DPI 显示器的实体设备测试，以及运行期间拔掉副屏。
- 用户实际长期使用数据、50 个真实 Chrome 同时运行时的容量和百度网盘手动上传下载。新建测试 Chrome 曾出现后台进程在窗口退出后继续运行的情况。应用会显示待处理，待相关进程完全退出后才能完整备份。

当前增强模式按整个 Chrome 实例核验可识别的页面集合。多窗位置按唯一窗口标题摘要匹配，标题重复或变化时会汇报未匹配的窗口。
