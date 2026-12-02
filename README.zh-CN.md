<p align="center">
  <img src="assets/app-icon/nanopdf.svg" alt="NanoPDF logo" width="88">
</p>

<h1 align="center">NanoPDF</h1>

<p align="center">
  <b>基于 Rust 构建的原生开源 PDF 阅读与编辑器 —— 集成可选的 NanoDoc 智能版面与表格解析能力。</b>
</p>

<p align="center">
  <a href="https://github.com/NanoDocAI/NanoPDF/releases"><img src="https://img.shields.io/github/v/release/NanoDocAI/NanoPDF?include_prereleases&amp;label=release" alt="Release"></a>
  <a href="LICENSE-MIT"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg" alt="License: MIT OR Apache-2.0"></a>
  <img src="https://img.shields.io/badge/rust-1.95%2B-orange.svg" alt="Rust 1.95+">
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows-lightgrey.svg" alt="Platforms: macOS | Windows">
</p>

<p align="center">
  <a href="README.md">English</a> | <b>简体中文</b>
</p>

<p align="center">
  <a href="#nanopdf-新增核心能力">新增核心能力</a> ·
  <a href="#开源基础能力">开源基础能力</a> ·
  <a href="#快速开始">快速开始</a> ·
  <a href="#命令行与-mcp-自动化">CLI 与 MCP</a> ·
  <a href="#文档与参与贡献">文档与贡献</a> ·
  <a href="#开源协议与致谢">协议与致谢</a>
</p>

---

**NanoPDF** 是一款基于 Rust 与 `egui` 开发的原生桌面端 PDF 阅读、编辑与自动化工具。本项目基于开源项目 [PdfCraft](https://github.com/storytold/pdfcraft) 演进而来：所有本地 PDF 工作流均**完全离线可用、无需登录**；在此基础上，我们重点增强了**原生文本选区与跨页复制**、**跨平台结构化表格复制**，并引入可选的 **NanoDoc** 在线版面解析服务，实现复杂文档与扫描件的整段、跨页整表一键复制。

## NanoPDF 新增核心能力

在继承 PdfCraft 原生 Rust 引擎的基础上，NanoPDF 针对复杂 PDF 阅读、选区与内容提取中的高频痛点进行了深度增强：

### 1. 可选的 NanoDoc 智能阅读与整块复制
- **悬停即显整块范围**：鼠标悬停在已识别的段落或表格上，自动高亮完整复制范围并标注元素类型（如 `paragraph`、`table`）；点击元素右侧外缘顶部对齐的固定尺寸复制按钮，即可一键复制整段或整表（低缩放比例下同样清晰易点）。
- **与原生选区互不干扰**：无论是否开启增强模式，在元素内部拖拽仍保持原生 PDF 文本选择及原有操作栏（批注、高亮、下划线、删除线、替换文本）。
- **支持无文本层扫描件**：对于没有内嵌文本层的扫描版 PDF，解析完成后同样支持整块内容复制。
- **严格按需上传与隐私保护**：未登录或关闭增强时零网络请求；未保存、加密文档及动态 XFA 表单不会上传；支持最大 200 MiB 的 PDF 解析（与 NanoDoc Web 端对齐）。

### 2. 结构化与跨页表格复制
- **跨平台多格式剪贴板**：在 macOS 与 Windows 上同时写入 **HTML**、**RTF**、**TSV** 与**纯文本**，粘贴至 Word、Excel、WPS、Notion 或代码编辑器均可保持良好排版。
- **高保真还原复杂表格**：完整保留合并单元格（`rowspan`/`colspan`）、空单元格、空行以及可用的原始列宽比例。
- **跨页续表合并复制**：明确关联的跨页表格会在所有可见页同步高亮，并作为同一张逻辑表格整体复制。

### 3. 原生 PDF 文本选区全面增强（100% 离线可用）
- **按视觉行序选区**：修复换行表格与多栏排版中的选区错乱问题，支持从空白区域起拖选择。
- **干净的选区高亮**：保留表格单元格之间的宽间距，不再跨列粘连。
- **跨页选择与页眉页脚过滤**：支持流畅的跨页文本选择，并在高亮与复制时共享过滤逻辑，自动剔除识别到的页眉、页脚与页码。

### 4. 无损阅读纠偏与版面可视化检查
- **非破坏性旋转与纠偏**：将 NanoDoc 识别的页面旋转与纠偏应用到阅读视图、缩略图与文本选区，同时保持纸面矩形，不改写原始 PDF 文件（多次保存后依然保持阅读方向）。
- **版面块叠层检查**：支持开启 **Show NanoDoc layout blocks** 查看识别到的元素边界与阅读顺序编号；叠层仅用于视图展示，绝不写入保存的 PDF。

### 5. 智能缓存、任务恢复与透明状态反馈
- **文档快照级本地缓存**：按文档快照、账号与网关隔离缓存解析结果，重新打开文档或重启应用时直接复用。
- **任务续传与一键重解析**：自动恢复进行中的远程任务、自动重传缺失的远程任务，并支持在编辑保存或解析失败后右键 **Reparse current file** 重新解析。
- **实时状态与排障引导**：工具栏徽标与状态栏实时展示当前页的增强可用状态、处理阶段（准备 → 上传 → 解析 → 下载），以及可操作的保存/重试引导。

### 6. 区域自适应浏览器登录与独立发布体系
- **无缝 OAuth 登录**：浏览器登录根据当前 IP 区域自动选择微信（中国大陆）或 Google（其他地区）授权；刷新令牌安全存储于本地受保护区域，访问令牌仅驻留内存，且自动清理失效网关的旧登录态。
- **独立品牌与 CJK 字体支持**：独立的 NanoPDF 应用标识与品牌资产、内置审计合规的开源协议文档、注册内置韩文 UI 回退字体（配合可选 `craft-fonts` 完整 CJK 支持），并提供 macOS（Apple Silicon / Intel）与 Windows 签名安装包。

---

## 开源基础能力

NanoPDF 继承了 [PdfCraft](https://github.com/storytold/pdfcraft) 的纯 Rust PDF 核心引擎，以下本地能力均无需登录即可离线使用。各项功能的详细成熟度与测试覆盖情况见 [`parity/acrobat-features.toml`](parity/acrobat-features.toml)。

| 工作流 | 核心能力 |
| --- | --- |
| **阅读与导航** | 缩放、连续/单页/双页视图、视图旋转、缩略图、书签、全文搜索、明暗主题与阅读模式。 |
| **页面组织** | 页面旋转、重排、插入、删除、合并、提取与拆分，支持完整撤销/重做。 |
| **审阅与表单** | 高亮、批注、绘图注释、讨论串、AcroForm 表单填写、图层、附件及 XFDF 导入导出。 |
| **内容编辑** | 文本与图片编辑、页面裁剪、页眉页脚、水印与背景。*（复杂版式保真度仍在持续完善中）* |
| **保护与保存** | 密码与权限控制、密文涂黑（Redaction）、数字签名、原子保存与增量保存。 |
| **创建与转换** | 图片/文本生成 PDF、本地 OCR、导出、PDF 体积优化与打印。 |
| **自动化集成** | 无头 CLI 批处理脚本、统一引擎工具表、按需启动的 MCP 服务与桌面 `--control` 控制通道。 |

---

## 快速开始

### 下载安装包

前往 [GitHub Releases](https://github.com/NanoDocAI/NanoPDF/releases) 下载 **macOS** 与 **Windows** 桌面安装包。

> **说明**：发行版默认连接 NanoDoc 国内外生产网关；NanoPDF 未配置自动更新源。

### 从源码构建

安装 **Rust 1.95+** 及对应平台的原生编译依赖（参见 [`docs/development.md`](docs/development.md#prerequisites)），随后执行：

```sh
git clone https://github.com/NanoDocAI/NanoPDF.git
cd NanoPDF
cargo build --locked -p nanopdf -p nanopdf-cli -j 2
cargo run --locked -p nanopdf -- /path/to/document.pdf
```

编译产物位于 `target/debug/nanopdf` 与 `target/debug/nanopdf-cli`（Windows 为 `.exe`）。如需通过 [`craft-fonts`](https://github.com/storytold/craft-fonts) 打包可选日文字体，请参考[字体配置说明](docs/development.md#build-and-run)。

### 开启 NanoDoc 智能阅读

1. 打开已保存的 PDF 文档，点击工具栏中位于「选择」与「抓手」之间的 **NanoDoc** 图标。
2. 在浏览器中完成自动匹配的微信或 Google 授权登录。
3. 鼠标悬停在已识别的段落或表格上，点击右上外缘的复制按钮即可复制完整元素。
   - 再次点击 **NanoDoc** 图标可随时关闭增强模式。
   - 右键点击图标可进行账号管理、开启 **Show NanoDoc layout blocks** 或执行 **Reparse current file**。

关于上传规则、缓存策略与各平台剪贴板兼容性，请查阅 [NanoDoc 阅读指南](docs/nanodoc.md) 与 [技术规范](docs/nanodoc-selection.md)。

---

## 命令行与 MCP 自动化

所有核心引擎能力均可通过 `nanopdf-cli` 在无头模式下调用：

```sh
# 常用 PDF 批处理命令
nanopdf-cli combine report.pdf appendix.pdf --out combined.pdf
nanopdf-cli extract report.pdf --pages 1,3,5-8 --out highlights.pdf
nanopdf-cli split report.pdf --every 10 --out-dir parts/

# 查看全部引擎工具并运行脚本化工作流
nanopdf-cli tools
nanopdf-cli run --script steps.json --root /trusted/workspace

# 按需启动 MCP 服务（默认不会自动启动）
nanopdf-cli mcp --root /trusted/workspace
```

- MCP 服务仅在显式运行 `nanopdf-cli mcp` 时启动。
- 桌面端 UI 控制通道仅在传入 `--control <file>` 时开启（仅绑定本地回环地址，每次启动生成随机令牌）。
- 无头模式调用 NanoDoc 解析需单独配置账号/令牌并显式传入 `accept_upload: true`。

详见 [自动化文档](crates/automation/README.md)、[MCP 配置指南](docs/mcp.md) 与 [NanoDoc 无头接口说明](docs/nanodoc-selection.md#headless-api)。

---

## 文档与参与贡献

- **文档索引**：[`docs/README.md`](docs/README.md) — 使用指南、架构说明、开发手册与发布流程。
- **参与贡献**：提交 PR 前请阅读 [`AGENTS.md`](AGENTS.md) 与 [`CLAUDE.md`](CLAUDE.md)。
- **问题反馈**：欢迎在 [NanoPDF Issues](https://github.com/NanoDocAI/NanoPDF/issues) 提交 Bug 或功能建议。

---

## 开源协议与致谢

NanoPDF 基于 ArtCraft Team 与社区贡献者开发的 **[PdfCraft](https://github.com/storytold/pdfcraft)** 演进而来，保留了上游版权声明与来源引用。NanoPDF 使用独立品牌标识，不包含 ArtCraft 受限品牌美术资产。

- **代码协议**：采用 [MIT](LICENSE-MIT) 或 [Apache-2.0](LICENSE-APACHE) 双重许可。
- **版权声明与资产归属**：必需声明见 [NOTICE](NOTICE)；所有内置资产及其许可记录于 [ATTRIBUTION.toml](ATTRIBUTION.toml)（自动生成汇总见 [ATTRIBUTION.md](ATTRIBUTION.md)）。
- **品牌说明**：NanoPDF 图标来源记录于 [`docs/branding.md`](docs/branding.md)。
