# 编码规范

Foldclip 的审查期标准。工具链（`cargo fmt`、`cargo clippy -- -D warnings`、`cargo test`）负责执行格式化与基础 lint；本文档定义自动化工具无法检查的仓库级覆盖约定与需要人工判断的标准。

## 仓库级覆盖约定（Rust 最佳实践）

对照 `.agents/skills/rust-best-practices/SKILL.md` 审查时，应将以下内容视为有意的仓库约定，而非违规：

- **单一 crate 错误枚举**：`foldclip-core` 中的 `FoldclipError` 有意设计为全工作区统一的错误类型，以便直接映射到 UniFFI。
- **在 `pub mod` 之外保留根级重导出**：`foldclip-core` 以 `pub mod` 暴露子模块，并在 crate 根重导出主要类型与函数以提升易用性。
- **内部 `v0.x` 演进**：工作区各 crate（`foldclip-core`、`foldclip-ffi`、`foldclip-cli`）均属本仓库内部使用；在建立对外 Semver 契约之前，公共枚举与结构体上的 `#[non_exhaustive]` 为可选项。
- **分离单元测试与集成测试**：覆盖私有或 `pub(crate)` 内部实现的轻量单元测试保留在各模块内的 `#[cfg(test)] mod tests` 中。公共 API 端到端测试、多模块流程与大型测试夹具放入 crate 的 `tests/` 目录，避免膨胀源模块。
- **FFI 与后台监听器的锁中毒恢复**：`foldclip-core` 的后台 `FileWatcher` 与 `foldclip-ffi` 边界的内部 `Mutex` 有意使用 `.unwrap_or_else(PoisonError::into_inner)` 而非 `.expect("lock poisoned")`，避免单次异常引发跨 FFI 边界或后台线程的级联 panic。

## 需人工判断的标准

### 内存与流式 I/O（< 200 MB 预算）

- **大载荷必须流式处理**：哈希校验、去重扫描与 **Reconcile**（对账）读取必须通过固定大小缓冲区流式读取文件（`File::open` + 分块读取），不得用 `fs::read` 将整个 Clip 文件载入内存。
- **批量变更必须流式处理**：不得在开启 SQLite 事务前把无限量文件载荷缓冲进 `Vec`；同步 **Reconcile** 在事务内逐条解析并持久化以保持 O(1) 个载荷峰值，后台分阶段 **Reconcile** 在锁外读取解析时必须按条数与有界字节上限（`RECONCILE_BATCH_MAX_INDEXED_BYTES`）分批并在入批前校验上限，使单批内存受严格常数约束。
- **限制按需载荷读取**：惰性加载器（如全文或图片读取）必须在分配缓冲区之前执行 `SyncConfig` 的大小上限。
- **先做低成本预过滤**：在打开文件计算 BLAKE3 哈希之前，先检查文件名元数据、扩展名白名单和 `metadata.len()`。

### Sync Folder 安全与路径卫生

- **忽略检查使用相对路径**：传给 `should_ignore_path` 的路径必须相对于 **Sync Folder** 根目录——绝不能使用绝对路径——以免以点号开头的祖先目录（如 `~/.config/foldclip`）被误判。
- **POSIX 相对路径规范化**：无论宿主操作系统为何，所有相对于 `Sync Folder` 的路径都必须以正斜杠（`/`）持久化并返回。
- **构造路径时做边界校验**：接收调用方提供的扩展名、目录名或用于构造磁盘路径的哈希前缀时，拒绝空值、路径分隔符与 `..` 段。
- **不触碰用户手动放置的文件**：去重、清理与 **Sidecar** 配对只能针对标准命名且扩展名在白名单内的文件；手动放置或无法识别的文件保持原样。
- **魔数与文件扩展名匹配**：验证检测到的容器格式（`ImageFormat`）与文件的白名单扩展名一致；拒绝伪造或不匹配的扩展名。

### 事务性磁盘变更与 Local Cache

- **先写新再删旧**：在移除被取代的重复文件或旧 **Sidecar** 文件之前，必须先完成新 **History Clip** 的原子写入与写后校验。
- **清理部分失败产物**：若新创建路径的写后哈希校验或 **Sidecar** 持久化失败，须在返回错误前删除该新文件。
- **覆盖时遵循已禁用的选项**：在 **Sidecar** 已禁用（或来源元数据为空/仅含空白字符）的情况下写入或覆盖 **Clip** 时，移除与该目标路径配对的任何陈旧 `.meta.toml`。
- **清理与回滚时保护分区根目录**：删除或移动失败后的递归父目录清理必须在移除 `history/`、`pinned/` 或 `snippets/` 根目录之前停止。
- **仅记录已索引条目**：只有成功建立索引的文件才能记录到 `tracked_files`（或等价的 **Local Cache** 状态）；绝不可将失败或损坏的文件标记为最新。
- **先提交缓存再登记防回环**：必须在磁盘变更与 **Local Cache** SQLite 事务提交成功后，再向 `SelfWriteGuard` 登记写入或删除路径，避免中途失败时在 TTL 内错误抑制 watcher 事件。

### 领域一致性

- **统一语言**：在符号、错误消息与文档中使用 [`GLOSSARY.md`](GLOSSARY.md) 定义的精确术语（`Sync Folder`、`Clip`、`History Clip`、`Pinned Clip`、`Sidecar`、`Local Cache`、`Reconcile`、`Snippet`、`Snippet Group`）。即使磁盘协议文件名使用其他措辞（如 `_folder.toml`），Rust 公共类型、错误变体与错误消息仍必须使用 `SnippetGroup`，不得使用被禁止的术语 `Folder`。
- **领域逻辑仅限核心**：存储协议解析、去重与搜索逻辑必须留在 `foldclip-core` 内，原生客户端（`apps/macos/`、`apps/android/`）只负责展示。

### 模块规模与测试分层

- **按职责拆分实现文件**：当单个实现文件（不含 `#[cfg(test)]` 测试代码）聚合了多项正交职责（例如 SQLite 表结构初始化、磁盘 stat 快照、事务性对账与搜索查询）、变得难以浏览或审查，或复杂到职责已不再清晰时，应将其拆分为目录模块（`<module>/mod.rs` 加各单一职责的私有子模块文件）。没有固定的行数目标：应依据内聚性、清晰度与复杂度评判每个实现文件，而非依据目录总规模。
- **保持公共 API 与可见性边界**：拆分模块时，所有 `pub mod` 路径、`pub` 签名与 crate 根的 `pub use` 重导出保持不变。将内部子模块声明为私有 `mod`（由 `mod.rs` 重导出公共项，并通过 `pub(super)` / `pub(crate)` 共享内部辅助函数），绝不为了让测试访问而把私有项或 `pub(crate)` 项放宽为 `pub`。
- **分离单元测试与集成测试**：保持 `#[cfg(test)] mod tests` 简洁，聚焦私有或 `pub(crate)` 实现细节。端到端公共 API 测试、跨模块工作流与共享二进制夹具放到 `tests/`（仅当某项被多个集成测试二进制共用时才提供共享辅助代码，以保持 `dead_code` lint 干净）。

### macOS UI 一致性（SwiftUI / AppKit）

- **视觉 token 复用**：圆角、间距、自适应描边与键帽样式优先复用 [`FoldclipTheme`](apps/macos/Sources/FoldclipCoreBridge/FoldclipTheme.swift) 定义的 token 与修饰符（如 `Radius.inner(outer:padding:)`、`adaptiveSurfaceOutline`、`adaptiveImageOutline`、`KeycapBadge`），避免在视图中散落硬编码圆角或重复的样式定义。
- **单层系统材质与图层去重**：浮层窗口保持单层系统材质（如 `.regularMaterial` 或 `NSVisualEffectView`）；跨控制器复用的 `NSHostingView` / `CALayer` 圆角与描边配置应抽为共享辅助函数，而非多处复制。
