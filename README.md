# CppEditor

基于 **Tauri 2 + React + Monaco + clangd** 的轻量 C++ 编辑器。它优先使用电脑上已有的 GCC / Clang，不重复下载编译器；真正缺少工具链时，才明确询问要系统安装、本地安装，还是加载指定目录。

## 功能

- **先探测再安装**：启动时实际编译+链接一个测试程序来验证 `g++` / `clang++`。找到可用编译器就直接使用，不弹出安装向导。
- **按需获取 GCC 16**：Windows 使用 WinLibs MinGW-w64 GCC 16.2.0 UCRT ZIP；Linux 使用 conda-forge GCC 16.2.0（固定 micromamba 版本）；macOS 使用系统 Apple clang++ / Command Line Tools。下载都校验 SHA-256 和文件大小。
- **系统安装 / 本地安装 / 加载目录**：没有可用编译器时弹出明确选择。系统安装不会修改 `PATH`；应用用绝对路径记住所选编译器。
- **clangd LSP**：实时诊断、语法/类型错误、Tab 补全和参数占位符。自动探测已安装 clangd，也可下载固定版本或指定目录。
- **告警即建议**：编译器警告与 clangd 警告都会成为可筛选的建议卡片，分为“更简洁 / 安全 / 性能 / 宏 / 其他警告”，不会把未知警告硬塞进“安全”。
- **本地简化规则**：布尔返回合并、索引循环改范围 for、去掉 `std::endl`、省略 return 后的 else、合并嵌套 if、类型宏改 `using`、函数式宏改模板、常量宏改 `inline constexpr`、避免 `using namespace std;`；用 `& 1` 判断奇偶时提示可读性（优先写 `% 2`）。
- **终端运行**：编译后在内置伪终端中运行，支持 `cin`、停止、退出码；快速程序的输出不会丢。
- **改动前先说明**：建议卡片同时给出原因、语义风险和适用范围；目前只有少量规则可以自动应用，宏建议始终只提示、不自动改。
- **Maple Mono 内置字体**：编辑器与终端使用打包进应用的 Maple Mono CN Regular / Bold，无需系统安装该字体。

## 环境要求

- Node.js + pnpm
- Rust 稳定版
- Tauri 2 的操作系统依赖：
  - Linux（Arch）：`sudo pacman -S --needed webkit2gtk-4.1 base-devel`
  - macOS：Xcode Command Line Tools
  - Windows：WebView2（Windows 10/11 通常已内置）
- 如果要使用中文输入法或系统原生文件对话框，Linux 桌面还需要可用的 portal / GTK 文件选择器。

## 运行与测试

```bash
pnpm install
pnpm tauri dev
```

单独检查前端和核心：

```bash
pnpm typecheck
pnpm test
pnpm build

cargo test -p cppeditor-core

# 用本机真实 g++ + clangd 跑一次 LSP 冒烟测试
cargo run -p cppeditor-core --example lsp_probe
```

构建安装包：

```bash
pnpm tauri build
```

> 本仓库的 GUI 冒烟验证在 Linux 上完成；Windows 和 macOS 的安装链路尚未在对应系统实机验证。

## 使用说明

- 打开文件夹或源文件后，状态栏会显示当前编译器、C++ 标准、clangd 状态和光标位置。
- `F5` / `Ctrl+Enter`：编译并运行；`F7`：仅编译；`Shift+F5`：停止。
- `Ctrl+S` 保存，`Ctrl+Shift+S` 另存为，`Ctrl+N` 新建，`Ctrl+O` 打开文件，`Ctrl+W` 关闭当前标签，`Ctrl+,` 打开设置。
- 在成员补全列表出现时按 `Tab` 接受补全；`Enter` 不会误接受。
- 没有可用编译器时，状态栏显示“LSP 等待编译器”，点击“编译”会重新打开工具链向导。

### 工具链与 LSP 说明

- 编译器和 clangd 均不改全局 `PATH`，自定义路径存在应用设置中。
- clangd 用 `--query-driver` 读取所选编译器的系统头文件搜索路径。Linux 上强制使用 C 消息 locale，避免非英文 GCC 输出让标准头探测失败。
- 当系统只装了 clangd 而缺少 clang 自带头文件（如 `stddef.h`）时，应用会把编译器的内置头目录作为低优先级 `-idirafter` 回退加入 clangd 编译数据库，因此标准库代码不会出现假错误。
- 用户级 `~/.config/clangd/config.yaml` 不参与本应用的 LSP，避免它静默覆盖已选 C++ 标准或注入编译参数；项目目录里的 `.clangd` 仍生效。
- v1 的 LSP 范围是实时诊断和补全；暂不包含 hover、跳转定义、代码操作、重命名和格式化。

### 建议规则说明

- `R1`（位运算可读性提示）默认开启。当代码用 `x & 1`（包括 `0x1`、`1u` 等写法）判断奇偶时，会提示优先写成 `x % 2`。说明中会指出编译器通常会自动优化、负数语义不同（例如 `-3 & 1` 与 `-3 % 2`）以及位标志检查的情况；只提示，不自动修改。
- `S2` 仅在下标只用于读容器元素，且能从当前函数中确认容器是 `vector / array / deque / string / valarray` 时自动应用；否则只给人工确认建议。`std::vector<int> v = {...}`、`static_cast<int>(v.size())` 和 `using namespace std; vector<int>` 这类常见写法也能识别。
- 所有本地规则默认启用，可在设置中逐条开关。

## GitHub Actions 自动发布

仓库包含 [`.github/workflows/release.yml`](.github/workflows/release.yml)，使用 `tauri-apps/tauri-action` 构建并发布 GitHub Release。

触发方式：

1. 同步版本号到 `src-tauri/tauri.conf.json`、`package.json`、`src-tauri/Cargo.toml`，并提交。
2. 推送与版本号一致的标签：

   ```bash
   git tag v0.1.1
   git push origin v0.1.1
   ```

   标签必须与 `src-tauri/tauri.conf.json` 中的 `version` 一致（例如版本 `0.1.0` 对应 `v0.1.0`），否则工作流会在构建前失败。
3. 也可以在 GitHub Actions 的 `release` 页面手动运行，并填写相同的标签名。

发布产物：

- Windows：`.msi` 和 NSIS `-setup.exe`
- macOS：Apple Silicon 与 Intel 的 `.dmg`
- Linux：x86_64 与 arm64 的 `.deb` 和 `.AppImage`

当前发布的安装包未做代码签名：macOS 首次打开可能需要右键“打开”，Windows SmartScreen 可能提示。配置签名时，在仓库 Secrets 中添加对应平台的证书变量（如 `APPLE_CERTIFICATE`、`APPLE_CERTIFICATE_PASSWORD`、`APPLE_SIGNING_IDENTITY`、`APPLE_ID`、`APPLE_PASSWORD`、`APPLE_TEAM_ID`）并在工作流中接入即可。

Linux 构建默认只生成 `.deb` 和 `.AppImage`；如需 RPM，可把 Linux 矩阵项的 `args` 改为 `--bundles deb,rpm,appimage`。

## 项目结构

```text
core/                 Rust 不依赖 WebView 的核心逻辑
  compiler.rs         编译器探测、真实编译验证
  build.rs            编译、警告参数、运行前构建
  diagnostics.rs      编译器输出解析
  warnings.rs         警告代码 → 分类/中文解释
  suggestions.rs      tree-sitter 本地建议规则
  lsp.rs              clangd JSON-RPC 客户端与编译数据库
  toolchain.rs        工具链下载、校验与安装
  files.rs            路径授权、读写检查
src-tauri/            Tauri 命令、LSP/PTY/进程生命周期
src/                  React + Monaco + xterm 前端
  App.tsx             启动流程、文件/标签、LSP、构建运行、快捷键
  components/         设置、工具链向导、建议面板、终端等
  lib/                类型、API、格式化和建议合并逻辑
src/assets/fonts/     内置 Maple Mono CN WOFF2
public/licenses/      Maple Mono OFL 文本
```

## 字体许可

本项目内置的 Maple Mono CN Regular / Bold 来自本机已安装的 Maple Mono，已转换为 WOFF2 以减少体积。字体版权归 **The Maple Mono Project Authors** 所有，按 **SIL Open Font License 1.1** 授权；许可证随应用分发在 `licenses/MapleMono-OFL.txt`（开发时位于 `public/licenses/MapleMono-OFL.txt`）。

- 上游项目：<https://github.com/subframe7536/maple-font>
- 许可证：<https://openfontlicense.org>

工具链和 clangd 的第三方许可证保存在各自安装目录及项目 README 中。Windows 的 WinLibs / MinGW-w64、Linux 的 conda-forge 包和 LLVM clangd 发布包分别遵循其各自许可证。
