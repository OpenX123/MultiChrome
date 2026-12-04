# MultiChrome GPUI 账号首页原型

这是独立的 Windows 桌面原型。用于验证 GPUI Kit 的虚拟表格，以及去掉 WebView2 后账号首页的启动和运行开销。

## 运行

从仓库根目录执行。构建用 Rust 1.100.1 的 Windows x64 MSVC 工具链和带 `fxc.exe` 的 Windows SDK。首次运行会编译 GPUI 和依赖。

```powershell
rustup toolchain install 1.100.1 --profile minimal
powershell.exe -NoProfile -ExecutionPolicy Bypass -File prototypes/gpui-account-home/run.ps1 -Fixture 1000
```

`-Fixture 1000` 载入 1,000 条合成账号，打开按钮只反馈所选数量。省略该参数时，首页读取本机 MultiChrome 的已有账号数据，只有点击打开才会请求启动所选 Chrome 资料。使用 `-BuildOnly` 只生成 Windows 可执行文件。

产物位于 `.output/gpui-account-home-target/release/multichrome-gpui.exe`。

## 性能测试

测试脚本为每端和每种数据规模先预热一轮，再交替重启进程测量五轮。它记录首次显示账号表的时间、进程树私有工作集、空闲 CPU 和搜索结果绘制时间。搜索使用合成账号专用的输入文件，在界面更新后核对可见行数。

双端比较需要另行准备历史 Tauri 测试壳的发布构建。该测试壳运行 React 账号页，使用与 GPUI 原型相同的合成数据。当前仓库可独立运行 GPUI 原型及其基准测试。

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File prototypes/gpui-account-home/benchmark.ps1 `
    -GpuiExe .output/gpui-account-home-target/release/multichrome-gpui.exe `
    -TauriExe src-tauri/target/x86_64-pc-windows-msvc/release/multichrome-tauri-bench.exe `
    -MeasureSearch
```

原始采样和汇总保存在 `.output/gpui-account-home-benchmark.json`。单独传入 GPUI 可执行文件可只测原型。
