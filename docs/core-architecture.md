# foldclip-core 架构导航

> 本文件只提供模块职责与调用链入口；磁盘布局与同步规则见 [`storage-protocol.md`](storage-protocol.md)，领域术语见 [`GLOSSARY.md`](../GLOSSARY.md)，审查标准见 [`CODING_STANDARDS.md`](../CODING_STANDARDS.md)。

## Crate 边界

- `core/foldclip-core`：全部业务逻辑（文件命名、去重、解析、搜索、文件监听、Reconcile 与事件分发）。
- `core/foldclip-ffi`：Mozilla UniFFI 桥接层，不包含业务逻辑；供 macOS / Android 客户端调用。
- `core/foldclip-cli`：本地端到端验证 CLI，仅组合调用 `foldclip-core` 的公共 API。

## `foldclip-core` 模块职责

以下路径均位于 `core/foldclip-core/src/`：

| 模块 | 职责 | 主要入口 |
| --- | --- | --- |
| `sync_folder.rs` | Sync Folder 初始化与路径解析、原子写入、忽略规则、Syncthing 冲突识别 | `SyncFolder`, `atomic_write`, `should_ignore_path` |
| `config.rs` | `config.toml` schema、默认值、容错加载与配置警告 | `SyncConfig::load_from_folder`, `ConfigWarning` |
| `clip/` | History/Pinned Clip 命名与路径解析、文本/图片写入去重、置顶移动 | `history_relative_path`, `write_text_history_clip`, `pin_clip` |
| `clip_scan.rs` | 扫描并解析 Clip 文件、时间戳兜底与扫描警告 | `scan_clips`, `inspect_clip_file` |
| `snippet/` | Snippet / Snippet Group 路径、frontmatter 白名单、目录扫描与 CRUD | `scan_snippets`, `create_snippet`, `update_snippet` |
| `sidecar.rs` | 可选 `.meta.toml` Sidecar 路径解析与读写 | `is_sidecar_path`, `read_sidecar`, `write_sidecar` |
| `image_meta.rs` / `model.rs` | 图片格式魔数与尺寸校验、领域数据模型 | `inspect_image`, `ClipSummary`, `Snippet` |
| `local_cache/` | 本机 SQLite 缓存：schema、磁盘 stat 快照、增量 Reconcile、FTS5 查询 | `LocalCache::open`, `LocalCache::reconcile` |
| `local_cache/reconcile.rs` | 将磁盘快照与 `tracked_files` 对比，在单个事务内增量更新缓存并产出报告 | `LocalCache::reconcile`, `ReconcileReport` |
| `local_cache/gc.rs` | 清理严格限定在 `history/` 内的历史 Clip、孤立 Sidecar 与空日期目录（含本地缓存行与缩略图） | `LocalCache::run_gc`, `LocalCache::run_gc_at`, `GcReport` |
| `local_cache/thumbnails.rs` | 后台线程生成有界 WebP 缩略图（`Local Cache/thumbnails/<hash>.webp`）、缩略图清理与内存回收 | `LocalCache::enqueue_thumbnail`, `LocalCache::generate_thumbnail`, `LocalCache::trim_memory` |
| `watcher.rs` | `notify` 文件监听、300 ms 防抖、批处理 Reconcile、事件分发与 GC 调度 | `FileWatcher::start`, `FileWatcher::run_gc`, `record_self_write` |
| `self_write_guard.rs` | 引擎自写路径的 BLAKE3 哈希 + TTL 抑制缓存 | `SelfWriteGuard`, `SELF_WRITE_TTL` |
| `event.rs` / `error.rs` | 状态变更事件与监听器接口、统一错误枚举 | `CoreEvent`, `CoreEventListener`, `FoldclipError` |

## 主要链路

1. **主动写入**：调用 `clip` / `snippet` / `config` 的写入 API → `atomic_write` 落盘 → 更新 `LocalCache` → 通过 `FileWatcher::record_self_write` 登记自写，避免监听回环。
2. **外部变更**：`FileWatcher` 捕获文件系统事件 → 300 ms 滑动窗口合并 → 单次 `LocalCache::reconcile` → 通过 `CoreEventListener` 发出 `CoreEvent`。
3. **自动清理**：首次 Reconcile 完成后延迟 15 秒、累计新增 20 条 History Clip 时或手动调用 `FileWatcher::run_gc` / CLI `gc` 触发 `LocalCache::run_gc`，只清理 `history/`。
4. **读取与搜索**：列表查询只读 `LocalCache` 的轻量摘要（图片条目附带 `thumbnail_path`）；缩略图由后台队列异步生成到 `Local Cache`，完整文本、图片与 Snippet 正文按需惰性加载。
5. **内存回收**：客户端非活跃超过 15 秒或收到 `onTrimMemory` 时调用 `LocalCache::trim_memory` 执行 `PRAGMA shrink_memory` 并释放预编译语句缓存。
6. **客户端边界**：原生 UI 只通过 FFI/Core API 与事件流交互，不直接扫描或解析 Sync Folder。

## 改代码前先确认

- 磁盘布局、文件命名、去重、冲突文件与原子写入规则以 `docs/storage-protocol.md` 为唯一依据。
- 所有 Sync Folder 相对路径必须持久化为 POSIX `/`；传给 `should_ignore_path` 的路径必须相对于 Sync Folder 根目录。
- Local Cache（`index.db` 等）与设备偏好绝不能写入 Sync Folder。
- 大载荷与批量 Reconcile 必须流式处理；实现约束见 `CODING_STANDARDS.md` 与 `AGENTS.md` 的内存预算。
