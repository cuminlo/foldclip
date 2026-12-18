# foldclip-core 架构导航

> 本文件只提供模块职责与调用链入口；磁盘布局与同步规则见 [`storage-protocol.md`](storage-protocol.md)，领域术语见 [`GLOSSARY.md`](../GLOSSARY.md)，审查标准见 [`CODING_STANDARDS.md`](../CODING_STANDARDS.md)。

## Crate 边界

- `core/foldclip-core`：全部业务逻辑（文件命名、去重、解析、搜索、文件监听、Reconcile 与事件分发）。
- `core/foldclip-ffi`：Mozilla UniFFI 桥接层，不包含业务逻辑；以 `CoreEngine` 对象 + `CoreEventListener` 外部 trait 向 macOS 客户端（以及规划中的 Android 客户端）导出能力。
- `core/foldclip-cli`：本地端到端验证 CLI，仅组合调用 `foldclip-core` 的公共 API。

## `foldclip-core` 模块职责

以下路径均位于 `core/foldclip-core/src/`：

| 模块 | 职责 | 主要入口 |
| --- | --- | --- |
| `sync_folder.rs` | Sync Folder 初始化与路径解析、原子写入、忽略规则、Syncthing 冲突识别 | `SyncFolder`, `atomic_write`, `should_ignore_path` |
| `config.rs` | `config.toml` schema、默认值、容错加载与配置警告 | `SyncConfig::load_from_folder`, `ConfigWarning` |
| `clip/` | History/Pinned Clip 命名与路径解析、文本/图片写入去重、置顶移动、显式删除、按需载荷读取 | `history_relative_path`, `write_text_history_clip`, `pin_clip`, `delete_clip`, `load_clip_text`, `load_clip_image` |
| `clip_scan.rs` | 扫描并解析 Clip 文件、时间戳兜底与扫描警告 | `scan_clips`, `inspect_clip_file` |
| `snippet/` | Snippet / Snippet Group 路径、frontmatter 白名单、目录扫描与 CRUD | `scan_snippets`, `create_snippet`, `update_snippet` |
| `sidecar.rs` | 可选 `.meta.toml` Sidecar 路径解析与读写 | `is_sidecar_path`, `read_sidecar`, `write_sidecar` |
| `image_meta.rs` / `model.rs` | 图片格式魔数与尺寸校验、领域数据模型 | `inspect_image`, `ClipSummary`, `Snippet` |
| `local_cache/` | 本机 SQLite 缓存：schema、磁盘 stat 快照、增量与分阶段 Reconcile、FTS5 查询与分页搜索 | `LocalCache::open`, `LocalCache::reconcile`, `LocalCache::search` |
| `local_cache/reconcile.rs` | 同步 Reconcile 入口与公共分类/片段规划逻辑 | `LocalCache::reconcile`, `ReconcileReport` |
| `local_cache/split_reconcile.rs` | 后台分阶段 Reconcile：锁外磁盘扫描与解析、分批事务提交与 `mutation_generation` 并发写保护 | `reconcile_split`, `RECONCILE_BATCH_SIZE` |
| `local_cache/gc.rs` | 索引选人 + 锁外磁盘清理 + 短锁更新 `Local Cache`（严格限定在 `history/`，含孤立 Sidecar、冲突副本、空日期目录与孤立缩略图清扫） | `LocalCache::run_gc`, `LocalCache::run_gc_at`, `GcReport` |
| `local_cache/thumbnails.rs` | 后台线程生成有界 WebP 缩略图（`Local Cache/thumbnails/<hash>.webp`）、缩略图清理与内存回收 | `LocalCache::enqueue_thumbnail`, `LocalCache::generate_thumbnail`, `LocalCache::trim_memory` |
| `external_import/` | 第三方剪贴板工具（Maccy、Clipy 及 Clipy `snippets.xml`）的只读 **External Import**：载荷校验、Clip 去重、Snippet Group 合并与 Snippet 重名后缀、原子批写入与会话生命周期 | `import_external_batch`, `ExternalImportSession`, `parse_clipy_snippets_xml`, `ExternalImportRequest` |
| `engine.rs` | 高层状态协调引擎：统一封装 Clip / File Clip / Snippet 路由、写入后自写防回环登记、GC 计数与非阻塞外部导入会话生命周期 | `FoldclipEngine`, `ManagedExternalImportSession` |
| `watcher.rs` | `notify` 文件监听、300 ms 防抖、单飞后台 Reconcile 调度、5 分钟空闲兜底、错误自愈调度、事件分发与分锁 GC 调度 | `FileWatcher::start`, `FileWatcher::request_reconcile`, `FileWatcher::run_gc`, `record_self_write` |
| `self_write_guard.rs` | 引擎自写路径的 BLAKE3 哈希 + TTL 抑制缓存 | `SelfWriteGuard`, `SELF_WRITE_TTL` |
| `event.rs` / `error.rs` | 状态变更事件与监听器接口、统一错误枚举 | `CoreEvent`, `CoreEventListener`, `FoldclipError` |

## `foldclip-ffi` 模块职责

除另注明的 `uniffi-bindgen.rs`（位于 crate 根目录 `core/foldclip-ffi/uniffi-bindgen.rs`）外，以下路径均位于 `core/foldclip-ffi/src/`。`foldclip-core` 不依赖 `uniffi`；跨边界的每个类型都在此镜像（字段同名），并在需要的方向上提供 `From` 或缓存感知的 `from_core` 转换。

| 模块 | 职责 | 主要入口 |
| --- | --- | --- |
| `engine.rs` | `CoreEngine`：对 `foldclip_core::FoldclipEngine` 的纯 UniFFI 边界包装，仅做参数、缩略图绝对路径与错误映射 | `CoreEngine::open`, `write_text_clip`, `load_clip_image`, `delete_clip`, `history_overview`, `search`, `config`, `update_config`, `close`, `reconcile`, `request_reconcile` |
| `listener.rs` | `CoreEventListener`（`#[uniffi::export(foreign)]`）与把外部实现适配为 core 监听器的 `ListenerBridge` | `CoreEventListener::on_event` |
| `types.rs` | 领域类型的 UniFFI Record / Enum 镜像（`ClipSummary`、`CoreEvent`、`SyncConfig`、`ConfigSnapshot`、请求对象等）与 `usize` ↔ `u32` 收窄 | `ClipSummary`, `Snippet`, `WriteClipOptions`, `SyncConfig` |
| `error.rs` | `CoreError`（`#[derive(uniffi::Error)]`，带字段的扁平错误）与 `From<FoldclipError>` 的映射（覆盖全部变体，4 个序列化变体合并为 `Serialization`） | `CoreError` |
| `external_import_session.rs` | External Import 批会话的 UniFFI 包装：逐块导入、完成汇总与中止清理 | `ExternalImportSession::{import_chunk, finish, abort}` |
| `uniffi-bindgen.rs`（crate 根目录） | 工作区内置的 `uniffi-bindgen` 二进制（需 `cli` feature），保证生成的绑定与 `Cargo.lock` 中的 `uniffi` 版本一致 | `cargo run -p foldclip-ffi --features cli --bin uniffi-bindgen` |
| 顶层函数 | 无状态导出：core 版本、支持的 `config.toml` schema 版本、Sync Folder 路径解析 | `core_version`, `core_config_schema`, `resolve_sync_folder_path`, `default_sync_folder_path` |

约束：

- `CoreEngine::open` 要求客户端显式传入位于 **Sync Folder** 之外的 `cache_dir`（`LocalCache::open` 会拒绝内部路径），并将传入的 `sync_folder` 与 `cache_dir` 转为绝对路径；`FileWatcher::start` 的首轮 Reconcile 与 `config.toml` 警告在返回前同步送达监听器（即调用 `open` 的线程）。
- `CoreEventListener::on_event` 也在调用 `open`、`reconcile`、写方法或 `config` 写入的线程上同步调用（事件先于对应调用返回），其余来自文件监听线程；`on_event` 返回 `Err` 或用 `uniffi::` 异常时只记录日志，不中断事件流。客户端**必须**快速异步派发 UI 更新，**严禁**在回调内同步阻塞在可能调用 `CoreEngine::close()` / `FileWatcher::stop()` 的线程（如 macOS 主线程或 Android Main Looper），避免关停等待监听线程退出时发生死锁。
- 查询类方法按调用短持缓存锁；后台 `FileWatcher` 对账采用三阶段分批策略（① 短暂持锁读取 `tracked_files` 与 `mutation_generation`；② 锁外完成磁盘 `stat` 与变更文件读取解析；③ 每批最多 `RECONCILE_BATCH_SIZE`（100）条且有界字节上限内加锁校验 `mutation_generation` 后提交事务，批次间释放缓存锁，若期间发生本地写/删则放弃过期批次并由单飞队列补跑一次）。Clip / Snippet 写操作先登记 `record_self_write`（Clip 含 Sidecar；Snippet 仅限已写入且存在的文件，删除与分组目录重命名交给监听器防抖 Reconcile），再在锁内同步 Reconcile 并推进 `mutation_generation`、锁外派发事件，监听器里回调引擎方法不会死锁。`delete_clip` 删除主文件与 Sidecar 后立即同步 Reconcile，由核心清理缓存行、缩略图与空的 `history/` 日期子目录并发出移除事件。`update_config` 故意**不**登记自写，让监听器像处理外部修改一样重新加载有效配置；`reconcile` / `request_reconcile` 只发出 `config.toml` 警告与 zone 事件，`ConflictDetected` 仅由监听器防抖批处理发出，避免重复调用反复上报旧冲突。
- `ClipSummary.thumbnail_path` 在 core 中相对 `Local Cache`（`thumbnails/<hash>.webp`）；FFI 对图片条目输出基于绝对 `cache_dir` 的目标绝对路径，不等待缩略图异步生成完成。完整文本与原始图片分别通过 `load_clip_text` / `load_clip_image` 从 `Sync Folder` 按需读取（不持有缓存锁），后者校验图片魔数、扩展名与 `history.max_image_size_mb`。
- `config()` 返回 `ConfigSnapshot`（有效配置、`existed`、逐字段回退警告）；`update_config` 校验并写回整个 `config.toml` 后返回重新加载的快照；`close()` 幂等地停止并 join 监听线程（引擎仍可用于查询与写入）；`Drop` 也会停止监听线程。
- 绑定生成：`scripts/gen-bindings.sh <swift|kotlin> [out-dir]`（CI 的 `ffi-bindings` job 会生成并上传两种绑定）。
- 性能基准：`core/foldclip-core/tests/benchmarks.rs` 用单个顺序测试记录无变更 Reconcile 耗时与查询 RSS 护栏（避免并行测试污染时间与 RSS 读数），并在 CI 中打印实测数据。

## 主要链路

1. **主动写入**：调用 `clip` / `snippet` / `config` 的写入 API → `atomic_write` 落盘 → 更新 `LocalCache` → 通过 `FileWatcher::record_self_write` 登记自写，避免监听回环。
2. **外部变更与后台对账**：`FileWatcher` 捕获文件系统事件（300 ms 滑动窗口防抖）、外部调用 `CoreEngine::request_reconcile()`（单飞合并重复触发）或 5 分钟空闲兜底计时器（过去 5 分钟内已完成过任意对账则跳过） → 锁外 `stat` 与解析 + 分批提交（带 `mutation_generation` 并发写保护） → 通过 `CoreEventListener` 发出 `CoreEvent`。
3. **自动清理**：首次 Reconcile 完成后延迟 15 秒、累计新增 20 条 History Clip 时或手动调用 `FileWatcher::run_gc` / CLI `gc` 触发 `LocalCache::run_gc`，只清理 `history/`。
4. **读取与搜索**：列表查询只读 `LocalCache` 的轻量摘要（图片条目附带 `thumbnail_path`）；缩略图由后台队列异步生成到 `Local Cache`，完整文本与图片从 `Sync Folder` 按需惰性加载；Snippet 列表在扫描 `snippets/` 时逐文件急切读取正文并随条目返回（`list_snippets`；单条可用 `read_snippet` 读取）。
5. **内存回收**：客户端非活跃超过 15 秒或收到 `onTrimMemory` 时调用 `LocalCache::trim_memory` 执行 `PRAGMA shrink_memory` 并释放预编译语句缓存。
6. **客户端边界**：原生 UI 只通过 `foldclip-ffi` 的 `CoreEngine` / `CoreEventListener` 与事件流交互，不直接扫描或解析 Sync Folder；`CoreError::InvalidUtf8.path` 与 `WriteVerificationFailed.path` 均为相对 Sync Folder 的 POSIX 路径。

## 改代码前先确认

- 磁盘布局、文件命名、去重、冲突文件与原子写入规则以 `docs/storage-protocol.md` 为唯一依据。
- 所有 Sync Folder 相对路径必须持久化为 POSIX `/`；传给 `should_ignore_path` 的路径必须相对于 Sync Folder 根目录。
- Local Cache（`index.db` 等）与设备偏好绝不能写入 Sync Folder。
- 大载荷与批量 Reconcile 必须流式处理；实现约束见 `CODING_STANDARDS.md` 与 `AGENTS.md` 的内存与流式 I/O 约定。
