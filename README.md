# MultiChrome

MultiChrome 是一款 Windows x64 桌面应用。首页按 Chrome 个人资料逐行管理账号，也可以在「环境管理」对整个 Chrome 数据目录执行关闭、排列和工作区恢复。

## 安装和开始使用

- 从 [GitHub Releases](https://github.com/OpenX123/MultiChrome/releases/latest) 下载 Windows x64 的 `MultiChrome-win-x64-setup.exe` 或 `MultiChrome-win-x64-portable.zip`。
- 安装包为当前 Windows 用户安装应用。使用便携 ZIP 时，解压到可写目录并运行 `MultiChrome.exe`。两种分发包均使用 GPUI 渲染桌面界面。
- 首页自动显示本机 Chrome 默认目录、运行中及已登记环境中的个人资料。新增资料进入「未分组」。可以组合邮箱域名和账号归属条件，找出待整理账号。
- 账号页工具栏支持跨字段搜索、可折叠的视图分组、满足所有或任一条件的筛选，以及多级排序。分组和折叠状态、筛选条件、排序规则会在本机自动保存。使用「移动分组」可改变账号的实际归属。
- 多选后可批量分组、归档和打开。批量打开默认同时处理 2 条打开请求，在任务队列可取消尚未处理的请求。
- 「归档」只在 MultiChrome 的 SQLite 写入标记，Chrome 原始资料留在原位置。去左侧「已归档」可恢复，也可以继续按条件筛选。
- 同一数据根目录下的 Default、Profile 1 等共用浏览器运行环境。批量关闭、工作区和完整备份以数据目录为单位。也可以手动选择数据根目录或导入 `.lnk`。在 `chrome://version` 查看 Profile Path，它的父目录就是要登记的数据根目录。

程序数据位于 `%LOCALAPPDATA%\local.chromedesk.desktop`。MultiChrome 沿用原 ChromeDesk 的数据目录，安装版和便携版都能读取已有的分组、备注和工作区。Chrome 资料保存在各环境原有的数据目录。

从 ChromeDesk 切换时，先退出旧程序，再运行 MultiChrome。Windows 可能将两个名称分别列为已安装应用。若卸载 ChromeDesk，请保留其应用数据。

## 应用内更新

MultiChrome 启动时和运行期间每 10 分钟检查一次 GitHub 正式版，托盘运行时也会检查。左侧导航底部的「检查更新」可以立即查询。出现「更新到 v…」时，点击即可下载当前分发形式的更新包。程序会校验下载、备份本地数据库、安装并重新打开。任务队列有活动任务时，请等待任务完成后更新。

更新前的数据库快照保存在应用数据目录的 `update-backups` 文件夹。Chrome 资料继续由各自的浏览器数据目录管理。使用 v0.2.1 或更早版本时，先退出旧应用并从 Releases 手动切换到支持应用内更新的版本。

## 关闭和恢复工作区

选中需要关闭或排列的环境，再执行批量操作。关闭超时后检查 Chrome 是否弹出确认或仍有后台进程。需要 Chrome 浏览器级正常退出及网页核验时，可在设置开启增强管理，再由 MultiChrome 启动支持的非默认数据目录。Windows 上的默认 Chrome 目录使用基础管理。

在「工作区」保存快照，之后可以重新打开缺失环境并恢复能确定归属的窗口布局。网页会话由 Chrome 原生机制恢复，工作区结果会显示未匹配的窗和未核验的页面。自动恢复在设置中启用。

## 备份和恢复

在侧栏的「备份与恢复」可用以下操作。

- **仅导出 MultiChrome 管理配置**保存环境名单、分组、备注、账号排序、归档状态、设置和工作区，ZIP 内只有配置和清单。可在 Chrome 运行时进行，也可以给 ZIP 加密。导入旧备份时保留本机已归档标记。
- **备份精简 Chrome 数据**适合日常导出。打包时跳过标准 Profile 目录中的可重建缓存，保留站点离线存储、书签、历史、扩展、会话文件及管理配置。精简包同样加密并进行写入后校验。
- **备份完整 Chrome 数据**直接显示本机可发现的数据目录及资料数。选择目录和保存位置，设置备份密码，确认所选 Chrome 可以正常退出。完整包包含管理配置和 `data/` 条目，覆盖所选数据根目录的 `Local State` 和各 Profile 的持久化数据。同一数据根里的已归档资料也包含在完整备份里。
- **从 ZIP 恢复**先校验文件并提供预览。精简包和完整包的 Chrome 资料都恢复到新目录，通过管理器重新绑定。打开精简包需要支持精简备份的版本。如果导入后提示待绑定，在详情中重新选择本机 Chrome 程序和数据目录。可将管理配置回退到最近一次导入之前。

操作队列分阶段显示扫描、写入 ZIP、校验 ZIP 和复核源目录。写入与校验按各阶段处理的原始数据量显示进度。生成的 ZIP 可以手动上传百度网盘，恢复时下载到本机再导入。密码是打开加密 ZIP 所必需的。换电脑、修改 Windows 用户或重装系统后，网站可能要求重新登录。

## 开发和打包

### GPUI Windows 客户端

使用 Windows x64 MSVC 工具链、Visual Studio C++ Build Tools 和包含 `fxc.exe` 的 Windows SDK。

```powershell
rustup toolchain install 1.100.1-x86_64-pc-windows-msvc --profile minimal
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/build-gpui-windows.ps1
& ".\.output\MultiChrome-GPUI.exe"
```

GPUI 客户端沿用 `%LOCALAPPDATA%\local.chromedesk.desktop\chromedesk.sqlite3` 和现有备份格式。默认配置同一时间由一个桌面客户端使用。验收时可以用 `--data-dir <目录>` 启用独立 SQLite 配置，隔离运行会跳过启动时自动恢复工作区。

### 旧版 Tauri 开发

准备 Node.js 24、Rust 的 Windows x64 MSVC 工具链、Visual Studio C++ Build Tools 和 WebView2。

```powershell
npm.cmd ci
npm.cmd run check
npm.cmd run tauri -- dev
cargo test --locked --manifest-path src-tauri/Cargo.toml --no-default-features --lib
```

进程控制与完整备份可用专用测试目录验证。 [Windows 验收记录](TESTING.md)

## 自动构建与发布

推送到 `main` 或提交 Pull Request 会触发 GitHub Actions。工作流在 Windows 上构建 GPUI 客户端、运行 Rust 测试，并打包 NSIS 安装程序、便携 ZIP 和 `SHA256SUMS.txt`。构建产物可从对应的 [Actions 运行](https://github.com/OpenX123/MultiChrome/actions) 下载。

发布时更新 `src-gpui/Cargo.toml` 和 `src-gpui/Cargo.lock` 的版本号。提交后推送与版本一致的 `vX.Y.Z` 标签，工作流会将同一组产物发布到 GitHub Releases。两个包使用固定资产名称，应用通过正式版的 GitHub 资产摘要验证下载。

## 开源许可

MultiChrome 源码采用 [MIT 许可证](LICENSE)。Windows 下载包附带第三方依赖的许可说明。
