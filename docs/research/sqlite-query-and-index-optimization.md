# SQLite 查询与索引优化：Local Cache 一手调研

> 调研日期：2026-12-17。范围：SQLite 3.46 官方文档（FTS5、查询优化器、PRAGMA、WAL、CREATE INDEX）、rusqlite 0.32.1 文档，以及在 `/tmp` 中按 `schema.rs` 原样复刻的合成库（1k / 10k / 100k `History Clip`）上的实测。所有外链均于当日抓取核对；未验证项与局限见第 7 节。
>
> 本地背景：`core/foldclip-core/src/local_cache/` 维护 SQLite Local Cache（`index.db`），为 macOS 客户端提供历史总览、fold-group 分页、混合搜索、reconcile / GC / 缩略图回填。默认保留策略为 `history.max_items = 1000`、`history.max_age_days = 90`（`core/foldclip-core/src/config.rs:55-58`），即**默认规模只有 1,000 条 History Clip + 90 个日期目录**；目标规模（10,000 条、~4 KiB 文本、1,000 条 Snippet、90 个日期目录）是默认值的 10 倍。本笔记只回答“在目标规模下哪些改动有可测收益、哪些没有”，不改任何源码。

## 结论摘要

1. **默认保留规模（1,000 条）下没有任何需要优化的查询**：实测所有语句 ≤ 1.5 ms，库仅 21 MiB。目标规模（10,000 条、~158 MiB）下，最慢的语句是：FTS5 高频词搜索 20.4 ms、1–2 字符 `LIKE` 回退 19 ms、GC 的 `is_local_only` 选择 13.9 ms、清空历史的选择 16 ms、缩略图加载 9 ms、tracked_files 全量读取 8.5 ms（10k 库，热缓存取 5 次最小值）。
2. **分区/分页类查询（总览、fold-group、pinned、统计 dedupe）已经由 `idx_clips_zone_created` 覆盖，无需新索引**：`LIMIT 10` 早停 0.04 ms；`OFFSET 9960` 只要 0.36 ms（10k）/ 5.2 ms（100k），`OFFSET` 不是瓶颈，**不建议**改 keyset 分页。
3. **收益最大的单一改动是 `PRAGMA cache_size = -65536`（打开连接时一行）**：默认缓存 2 MiB 只占 10k 库 40,464 页的约 1.2%；调到 64 MiB 后，全扫描型语句普遍快 2–3 倍（`LIKE` 21→7 ms、`local_only` 17→4 ms、hash 存在性 8.8→1.2 ms、缩略图 11→3 ms）。100k 库（1.5 GiB）超出缓存，收益消失。
4. **结构性收益来自三个小索引**：(a) `clips(zone, relative_path, created_at_ms) WHERE is_local_only = 1` 与 `clips(hash, relative_path) WHERE kind = 'image'` 两个**部分覆盖索引**，把 GC 选择 13.9→0.09 ms、hash 检查 7.8→0.01 ms、缩略图回填 9.0→0.96 ms（100k：335→0.73、135→0.01、162→9.6 ms）；(b) 一个**表达式索引** `clips((zone = 'pinned') DESC, created_at_ms DESC, relative_path ASC)` 配合 `search_clips` 的 `LIKE` 分支改写 `ORDER BY`，把 1–2 字符搜索从 19 ms 降到 0.16 ms；代价是无命中时 41→54 ms。
5. **FTS5 的瓶颈是匹配数 × 每匹配一次回表 + bm25 全量排序，不是缺索引**：`SCAN clips_fts VIRTUAL TABLE INDEX 0:M3` → 每个匹配 `SEARCH c USING INTEGER PRIMARY KEY` → `USE TEMP B-TREE FOR ORDER BY`。两阶段改写（先只查 FTS 取 `rowid, bm25` 排好 `LIMIT 50`，再回表取 50 行）可把高频词 20.4→8.9 ms（10k）、263→134 ms（100k），常见词 2.9→1.9 ms / 45→21 ms；有短词（`LIKE`）混入时无法早停，收益消失。
6. **FTS5 选项没有可用的调优空间**：trigram 对 <3 字符的 MATCH 按设计不返回任何行（官方原文：“Substrings consisting of fewer than 3 unicode characters do not match any rows when used with a full-text query”），`prefix='2'` 无效果（实测仍 0 行）；`detail=none/column` 会使带引号的短语查询直接报错 `fts5: phrase queries are not supported (detail!=full)`。`optimize` / `automerge` 实测无收益（每行 autocommit 建的 4,000 篇索引查询 0.95 ms，`optimize` 0.56 s 后 0.93 ms）。
7. **不建议改的**（第 6 节）：WAL + `synchronous=NORMAL`（已是该场景推荐值）、`page_size`（实测 16 KiB 让 FTS 和随机回表变慢 1.3–3 倍）、`mmap_size`（单独无收益）、`OFFSET→keyset`（当前 < 6 ms）、`prefix` / `detail` / `columnsize` / `optimize`、动态搜索 SQL 的通用缓存（`prepare_cached` 只适合固定形状语句，见 4.4）。

## 1. 调研方法与版本

| 项 | 值 |
|---|---|
| 计时工具 | macOS 自带 `sqlite3` CLI **3.54.0**（2026-04-09）；`.eqp on` + `.scanstats on` 取计划和估计行数 |
| 应用内引擎 | rusqlite **0.32.1** + libsqlite3-sys **0.30.1**（`core/Cargo.toml:18`、`core/Cargo.lock:647-648,876-877`），bundled SQLite **3.46.0**（v0.32.1 tag 的 `libsqlite3-sys/sqlite3/sqlite3.h`：`#define SQLITE_VERSION "3.46.0"`）——与 CLI 有 3.46→3.54 的版本差，结论按 3.46 的能力（FTS5 trigram、表达式索引、部分索引均早已支持）判断 |
| 数据生成 | Python 3 sqlite3（3.50.4），仅用于造数，不参与计时 |
| 合成数据 | 10k = 7,500 条 text（`indexed_text` 约 4,013 字符；Zipf 拉丁词 + 2–4 字 CJK 片段 + 代码 token + 约 10% 近似重复）+ 2,500 条 image（`kind='image'`，`indexed_text=''`），30 pinned、200 local-only、90 个日期目录、1,000 条 Snippet（25 组，900 enabled）；100k 按 100 倍同分布生成（99,970 history） |
| 计时方法 | 每条语句预热后重复 5 次（100k 为 3 次）取 **最小值**；同机同进程串行；跑间波动约 10–25% |
| 复刻方式 | 逐字拷贝 `schema.rs:139-222` 的 DDL 与 `schema.rs:68-73` 的 PRAGMA 到 `/tmp/fcsql/schema.sql`，`gen.py` 灌数据；所有变体在 `/tmp` 的副本库上跑，已清理 |

| 规模 | 文件大小 | 页数（4 KiB） | 主要占用（`dbstat`） | 默认 2 MiB 缓存占比 |
|---|---|---|---|---|
| 1k（默认保留上限） | 21 MiB | 5,451 | — | 9% |
| 10k（目标） | ~158 MiB | 40,464 | `clips_fts_data` 88.6 MiB、`clips` 58.7 MiB、`snippets_fts_data` 4.0、`snippets` 1.3、`tracked_files` 1.1、`idx_clips_zone_created` 0.7 | **1.2%** |
| 100k | 1.57 GiB | — | `clips_fts_data` 863 MiB、`clips` 587 MiB、`tracked_files`+索引 20.6、`idx_clips_zone_created` 6.8 | 0.12% |

> FTS5 外部内容表只存索引不存正文，`clips_fts_data` ≈ 1.5× `clips` 表大小，是库中最大对象（10k 占 57%）。

## 2. SQL 语句清单

### 2.1 打开、维护与 DDL（`schema.rs`）

| 位置 | 语句 | 频率 |
|---|---|---|
| `local_cache/schema.rs:68-73` | `PRAGMA journal_mode = WAL; synchronous = NORMAL; foreign_keys = ON; temp_store = MEMORY; busy_timeout = 5000;` | 每次打开连接（`LocalCache::open`）一次 |
| `local_cache/schema.rs:122` | `PRAGMA user_version` | 每次打开一次 |
| `local_cache/schema.rs:130-222` | `DROP TABLE …; CREATE TABLE tracked_files / clips / clip_file_paths / snippet_groups / snippets; CREATE INDEX idx_clips_zone_created ON clips(zone, created_at_ms DESC, relative_path ASC); CREATE INDEX idx_snippets_enabled_order ON snippets(enabled, sort_order ASC, relative_path ASC); CREATE VIRTUAL TABLE clips_fts USING fts5(indexed_text, source_app_name, device, content='clips', content_rowid='rowid', tokenize='trigram'); CREATE VIRTUAL TABLE snippets_fts USING fts5(title, indexed_body, group_name, content='snippets', content_rowid='rowid', tokenize='trigram')` | 仅 `user_version != CURRENT_CACHE_SCHEMA` 时一次（重建整库） |
| `local_cache/schema.rs:113` | `PRAGMA shrink_memory;` + `flush_prepared_statement_cache()`（后者当前是空操作，见 4.4） | `trim_memory()`：客户端空闲 >15 s 或 `onTrimMemory` 时（`schema.rs:107-112` 注释） |
| `local_cache/schema.rs:235` | `SELECT relative_path, entry_kind, byte_size, mtime_sec, mtime_nanos FROM tracked_files` | 每个 reconcile 一次（`reconcile.rs:271`）；GC 一次（`gc.rs:106`）；**全表扫描** |
| `local_cache/clear.rs:147` | `DELETE FROM tracked_files WHERE substr(relative_path, 1, 8) = 'history/'` | 每次“清空历史”一次；**全索引扫描**（见 4.6） |

### 2.2 读查询

| 位置 | 语句形态（`?` 为绑定参数） | 频率 |
|---|---|---|
| `local_cache/query.rs:55` → `227` | `SELECT 15 列 FROM clips WHERE zone = 'pinned' ORDER BY created_at_ms DESC, relative_path ASC LIMIT -1 OFFSET 0` | 每次打开面板 / 刷新总览（`query_history_overview`，`query.rs:45`） |
| `local_cache/query.rs:60` | `SELECT COUNT(*) FROM clips WHERE zone = 'history'` | 每次总览；`stats()`（`query.rs:172`） |
| `local_cache/query.rs:71` → `227` | `SELECT … FROM clips WHERE zone = 'history' ORDER BY created_at_ms DESC, relative_path ASC LIMIT 10 OFFSET 0`（`default_visible_history = 10`，`config.rs:76`） | 每次总览 |
| `local_cache/query.rs:127` → `227` | `SELECT … WHERE zone = 'history' ORDER BY created_at_ms DESC, relative_path ASC LIMIT 10 OFFSET ?`（`fold_group_size = 10`，`config.rs:77`；offset = visible + group×10） | 每次展开一个 fold group |
| `local_cache/query.rs:172-196` | `COUNT(*) WHERE zone='history'`；`COUNT(*) WHERE zone='pinned'`；`COUNT(*) FROM snippet_groups`；`COUNT(*) FROM snippets`；`SELECT COALESCE(SUM(byte_size), 0) FROM tracked_files` | `stats()`：每次 store 刷新（`FoldclipStore.swift:564`） |
| `local_cache/query.rs:258-295` + `299` | `search_clips` 动态 SQL：FTS 分支 `SELECT c.* FROM clips c JOIN clips_fts ON clips_fts.rowid = c.rowid WHERE clips_fts MATCH ? AND (c.indexed_text LIKE ? ESCAPE '\' OR COALESCE(c.source_app_name,'') LIKE ? … OR COALESCE(c.device,'') LIKE ?) ORDER BY bm25(clips_fts) ASC, c.created_at_ms DESC, c.relative_path ASC LIMIT 50`；无长词分支 `SELECT … FROM clips c WHERE 1 = 1 AND (3 列 LIKE) ORDER BY CASE WHEN c.zone = 'pinned' THEN 0 ELSE 1 END ASC, c.created_at_ms DESC, c.relative_path ASC LIMIT 50` | **每次按键**：`setSearchText` 无防抖直接调用 `runSearch()`（`apps/macos/Sources/FoldclipCoreBridge/PanelNavigationState.swift:395-416`），limit 默认 50（`FoldclipStore.swift:357`） |
| `local_cache/query.rs:319-356` + `362` | `search_snippets` 动态 SQL：FTS 分支 `… JOIN snippets_fts ON snippets_fts.rowid = s.rowid WHERE snippets_fts MATCH ? AND s.enabled = 1 [AND (s.title LIKE ? OR s.indexed_body LIKE ? OR s.group_name LIKE ?)] ORDER BY bm25(snippets_fts, 10.0, 1.0, 2.0) ASC, s.sort_order ASC, s.relative_path ASC LIMIT 50`；纯短词分支 `… WHERE s.enabled = 1 AND (3 列 LIKE) ORDER BY CASE WHEN (s.title LIKE ? …) THEN 0 ELSE 1 END ASC, s.sort_order ASC, s.relative_path ASC LIMIT 50` | 每次按键（`includeSnippetsInHistorySearch` 或 Snippet 模式） |
| `local_cache/query.rs:410-428` | `append_like_any_column_filter`：每个短词追加 `AND (col1 LIKE ? ESCAPE '\' OR col2 LIKE ? ESCAPE '\' OR col3 LIKE ? ESCAPE '\')` | 嵌入上述两条动态 SQL |
| `local_cache/query.rs:375-392` | `build_fts_match_query`：每个长词变成带引号的短语 `"term"`，空格连接（隐式 AND） | 同上 |
| `local_cache/gc.rs:139` | `SELECT relative_path, created_at_ms FROM clips WHERE zone = 'history' AND is_local_only = 1` | 每次 GC 一次（`run_gc` / 定时） |
| `local_cache/thumbnails.rs:275` | `SELECT relative_path, hash FROM clips WHERE kind = 'image'` | 缩略图回填一次（`thumbnails_backfilled == false` 时） |
| `local_cache/thumbnails.rs:313` | `SELECT EXISTS(SELECT 1 FROM clips WHERE kind = 'image' AND hash = ?1)` | 每个缩略图任务一次 |
| `local_cache/reconcile.rs:445` | `SELECT id FROM snippet_groups` | 每次 reconcile 一次 |
| `local_cache/clear.rs:121` | `SELECT relative_path, is_local_only FROM clips WHERE zone = 'history'` | 每次“清空历史”一次 |
| `local_cache/file_clip.rs:161` | `SELECT file_path FROM clip_file_paths WHERE clip_id = ?1 ORDER BY position ASC` | 查看/展开 file clip 时 |
| `local_cache/file_clip.rs:220` | `SELECT hash, created_at_ms FROM clips WHERE relative_path = ?1 AND is_local_only = 1 AND kind = 'file'` | 每次 file clip 捕获 / 提升前 |
| `local_cache/store.rs:34` | `SELECT rowid, indexed_text, kind, hash, source_app_name, device FROM clips WHERE relative_path = ?1` | reconcile 中每条被删除/更新的 clip 一次 |
| `local_cache/store.rs:223` | `SELECT rowid, title, indexed_body, group_name FROM snippets WHERE relative_path = ?1` | 每条变更的 snippet 一次 |

### 2.3 写语句（全部在事务内；每个捕获/每次 reconcile 一个事务）

| 位置 | 语句 | 频率 |
|---|---|---|
| `local_cache/file_clip.rs:79` / `112` / `121` | `INSERT INTO clips (…) VALUES (…)`；`INSERT INTO clips_fts (rowid, indexed_text, source_app_name, device) VALUES (?)`；`INSERT INTO clip_file_paths (clip_id, position, file_path) VALUES (?)` | 每次 file clip 捕获（`file_clip.rs:70` 开事务） |
| `local_cache/file_clip.rs:242` | `UPDATE clips SET created_at_ms = ?1 WHERE relative_path = ?2 AND is_local_only = 1` | 每次提升（promote）file clip |
| `local_cache/store.rs:55` / `66` | `INSERT INTO clips_fts(clips_fts, rowid, indexed_text, source_app_name, device) VALUES ('delete', ?1, ?2, ?3, ?4)`；`DELETE FROM clips WHERE rowid = ?1` | 每条删除/变更的 clip（外部内容 FTS 表须显式 `'delete'`，见 `fts5.html#the_delete_command`） |
| `local_cache/store.rs:91` / `121` | `INSERT INTO clips (…) VALUES (…)`；`INSERT INTO clips_fts (rowid, …) VALUES (…)` | reconcile 中每条新增/变更 clip |
| `local_cache/store.rs:139` / `143` / `168` / `171` / `199` | `DELETE FROM snippet_groups`；逐行 `INSERT INTO snippet_groups`；`DELETE FROM snippets`；逐行 `INSERT INTO snippets`；`INSERT INTO snippets_fts(snippets_fts) VALUES('rebuild')` | Snippet 全量重建时（`replace_all_snippets`） |
| `local_cache/store.rs:232` / `237` / `249` / `271` | snippets_fts `'delete'`；`DELETE FROM snippets WHERE rowid = ?1`；`INSERT INTO snippets`；`INSERT INTO snippets_fts (rowid, …) VALUES (…)` | 增量 Snippet 变更（`apply_snippet_changes` / `apply_snippet_group_changes`） |
| `local_cache/store.rs:305` / `315` | `DELETE FROM tracked_files WHERE relative_path = ?1`；`INSERT INTO tracked_files (…) VALUES (…) ON CONFLICT(relative_path) DO UPDATE SET …` | reconcile / GC 结束时按差异逐行写（`sync_tracked_files`、`apply_tracked_file_delta`） |

## 3. EXPLAIN QUERY PLAN 与基准耗时

数据来自 10k 基线库（默认 PRAGMA），耗时单位 ms（热缓存最小值）；`plan` 列为 `EXPLAIN QUERY PLAN` 首行，`est` 为 `.scanstats` 估计行数。

| 语句（简写） | 10k 计划 | est 行数 | 1k | 10k | 100k |
|---|---|---|---:|---:|---:|
| `pinned` 全量（`query.rs:55`） | `SEARCH clips USING INDEX idx_clips_zone_created (zone=?)` | 30 | — | 0.07 | 0.10 |
| 总览 `COUNT(*) history`（`query.rs:60`） | `SEARCH clips USING COVERING INDEX idx_clips_zone_created (zone=?)` | 9,970 | 0.03 | 0.25 | 3.63 |
| 总览前 10 条（`query.rs:71`） | `SEARCH … idx_clips_zone_created (zone=?)` | 10 | — | 0.04 | 0.08 |
| fold 第 1 组 `OFFSET 10` | 同上 | 20 | — | 0.04 | 0.05 |
| fold 第 101 组 `OFFSET 1010` | 同上 | 1,020 | — | 0.07 | 0.10 |
| fold 最后一组 `OFFSET 9960 / 99960` | 同上 | 9,970 / 99.9K | — | 0.36 | 5.19 |
| keyset 对照（`zone=? AND (created_at_ms, relative_path) < (?,?)`） | `SEARCH … (zone=? AND created_at_ms<?)` | 100 | — | 0.04 | 0.05 |
| FTS 稀有词（0 命中） | `SCAN clips_fts VIRTUAL TABLE INDEX 0:M3` | 0 | — | 0.03 | 0.04 |
| FTS 中等词（73 / 744 命中） | `SCAN clips_fts …` + `SEARCH c USING INTEGER PRIMARY KEY (rowid=?)`×N + `USE TEMP B-TREE FOR ORDER BY` | 73 / 744 | — | 0.92 | 4.74 |
| FTS 常见词（844 / 8,796） | 同上 | 844 / 8,796 | 0.57 | 2.88 | 45.16 |
| FTS 高频词（6,636 / 66,966） | 同上 | 6,636 / 66,966 | 1.41 | 20.40 | 262.93 |
| FTS 4 字 CJK 词（75 / 754） | 同上 | 75 / 754 | — | 2.29 | 2.84 |
| 纯短词 `LIKE` 1 字符（7,500 / 75,000 命中） | `SCAN c` + `USE TEMP B-TREE FOR ORDER BY` | 10.0K / 100K | 1.11 | 19.08 | 335.98 |
| 纯短词 `LIKE` 2 字 CJK | 同上 | 10.0K / 100K | 1.13 | 19.70 | 224.86 |
| 长词 + 2 字 CJK（中等词） | FTS + 逐行 LIKE 过滤 | 73 / 744 | — | 0.98 | 5.58 |
| 长词 + 2 字 CJK（高频词） | FTS + 逐行 LIKE 过滤（LIKE 7,500 命中） | 6,636 / 66,966 | — | 27.55 | 424.25 |
| Snippet `bm25`（"sqlite3"，351 / 355 命中） | `SCAN snippets_fts …` + rowid 回表 + `TEMP B-TREE FOR ORDER BY` | 351 / 355 | — | 0.77 | 2.23 |
| Snippet 纯短词 `LIKE`（CJK2 / 1char） | `SEARCH s USING INDEX idx_snippets_enabled_order (enabled=?)` + `TEMP B-TREE FOR ORDER BY` | 900 | — | 0.63 / 0.54 | 1.58 / 0.82 |
| `stats()`：`SUM(byte_size) tracked_files` | `SCAN tracked_files` | 18.5K / 176K | 0.08 | 0.54 | 14.29 |
| GC `local_only = 1`（`gc.rs:139`） | `SEARCH clips USING INDEX idx_clips_zone_created (zone=?)`（按 zone 扫 9,970 / 99.9K 行再过滤） | 200 / 2,000（扫描 9,970 / 99.9K） | 0.31 | 13.85 | 334.76 |
| `load_tracked_entries`（`schema.rs:235`） | `SCAN tracked_files` | 18.5K / 176K | 1.26 | 8.46 | 178.91 |
| 缩略图 hash 存在性——命中（`thumbnails.rs:313`） | `SCAN CONSTANT ROW` / `SCALAR SUBQUERY`（一命中即止） | — | — | 0.01 | 0.02 |
| 缩略图 hash 存在性——**未命中**（同一条 SQL） | `SCAN CONSTANT ROW` / `SCALAR SUBQUERY`（**全表扫 clips**） | 10.0K / 100K | 0.11 | 7.80 | 135.44 |
| 缩略图回填 `kind='image'`（`thumbnails.rs:275`） | `SCAN clips` | 10.0K / 100K | 0.20 | 9.03 | 162.24 |
| 清空历史·选择（`clear.rs:121`） | `SEARCH clips USING INDEX idx_clips_zone_created (zone=?)` | 9,970 / 99.9K | 0.53 | 16.01 | 303.02 |
| 清空历史·删 tracked `substr(…,1,8)='history/'`（`clear.rs:147`） | `SCAN tracked_files USING COVERING INDEX sqlite_autoindex_tracked_files_1` | 18.5K / 176K | — | 1.19 | 20.33 |
| 清空历史·等价范围写法（对照） | `SEARCH tracked_files (relative_path>? AND relative_path<?)` | 18.5K / 176K | — | 0.50 | 8.25 |
| `delete_clip_row` 查相对路径（`store.rs:34`） | `SEARCH clips USING INDEX sqlite_autoindex_clips_2 (relative_path=?)` | 1 | — | 0.13 | 0.21 |
| snippet 按路径 / 组 ID / clip_file_paths / 提升查找 | 唯一索引或主键点查 | 1 | — | 0.01–0.02 | 0.02–0.04 |

观察：

- **zone / fold 分页已经是最优形态**：`idx_clips_zone_created` 同时满足 `WHERE zone=?`、`ORDER BY created_at_ms DESC, relative_path ASC`，`LIMIT` 早停；`OFFSET` 的成本只是跳过索引项（10k 最后 10 条 0.36 ms；100k 5.2 ms），远低于一帧 16.7 ms。`COUNT(*) history` 走 covering index（不回表），但仍是 O(N)：10k 0.25 ms，100k 3.6–4.5 ms，每次总览 + `stats()` 各调一次。
- **FTS 成本 ∝ 命中数**：0 命中 0.03 ms，73 命中 0.92 ms，6,636 命中 20.4 ms——每命中一次 rowid 回表 + bm25 对所有命中打分 + 临时 B 树排序。这就是 `SCAN clips_fts … VIRTUAL TABLE INDEX 0:M3` 下的 `TEMP B-TREE FOR ORDER BY`，不是缺索引。
- **1–2 字符短词走 `LIKE` 回退，计划是 `SCAN c` + 全排序**：`ORDER BY CASE WHEN c.zone = 'pinned' …` 是表达式，优化器无法用 `idx_clips_zone_created` 提供顺序，只能把全部命中（7,500 条）放进临时 B 树再取 50 条。即使命中 7,500 条，成本也几乎全在排序与回表，而不在 `LIKE` 匹配本身（见 4.1 对照）。
- **三条服务性查询完全没有可用索引**：`gc.rs:139`（`is_local_only` 无索引，按 zone 扫 9,970 行）、`thumbnails.rs:275/313`（`kind`、`hash` 无索引；`EXISTS` 未命中时每次全表扫 10k 行）、`schema.rs:235`（tracked_files 全表读入内存做集合 diff，8.5 ms @10k、179 ms @100k）。`clear.rs:147` 的 `substr(...)` 让 `relative_path` 主键索引只能做全覆盖扫描。
- **所有点查（relative_path、clip_id、snippet_groups）都走主键/唯一索引，0.01–0.13 ms**；`snippets` 表只有 1,000 行，任何 Snippet 查询都 ≤ 2.2 ms（100k 时 10,000 条也 ≤ 3.8 ms）。
- **1k 默认保留规模下全部语句 ≤ 1.5 ms**，无任何优化必要。

## 4. 候选改动评估（/tmp 实测）

### 4.1 索引：表达式索引、部分索引、covering

在 `/tmp` 的库副本上建索引后重跑同一批 SQL（10k 为 5 次最小值，100k 为 3 次）：

| 改动（DDL） | 查询 | 改前 10k | 改后 10k | 改前 100k | 改后 100k | 改后计划 |
|---|---|---:|---:|---:|---:|---|
| `CREATE INDEX idx_clips_search_rank ON clips((zone = 'pinned') DESC, created_at_ms DESC, relative_path ASC)` + 改写 `ORDER BY (c.zone = 'pinned') DESC, c.created_at_ms DESC, c.relative_path ASC` | 纯短词 `LIKE`，有命中（1 字符 / 2 字 CJK） | 19.1 / 19.7 | **0.16 / 0.16** | 336 / 225 | **0.18 / 0.26** | `SCAN c USING INDEX idx_clips_search_rank`（扫 64 行即停） |
| 同上 | 纯短词 `LIKE`，**无命中**（全扫） | 41.3 | 54.3 | 420 | 540.7 | 全索引扫描 10.0K / 100K 行 |
| 同上 + 把 LIKE 列从 `indexed_text` 换成 `preview_text`（**语义改变，仅作对照**） | 纯短词 `LIKE`，无命中 | 41.3 | 18.4 | 420 | 216.0 | 全索引扫描 + 读更短文本 |
| `CREATE INDEX idx_clips_local_only ON clips(zone, relative_path, created_at_ms) WHERE is_local_only = 1` | GC `local_only = 1`（`gc.rs:139`） | 13.85 | **0.09** | 334.8 | **0.73** | `SEARCH clips USING COVERING INDEX idx_clips_local_only (zone=?)`，200 / 2,000 行 |
| `CREATE INDEX idx_clips_image_hash ON clips(hash, relative_path) WHERE kind = 'image'` | 缩略图 hash 未命中（`thumbnails.rs:313`） | 7.80 | **0.01** | 135.4 | **0.01** | `SCAN CONSTANT ROW / SCALAR SUBQUERY`，`SEARCH clips USING COVERING INDEX idx_clips_image_hash (hash=?)` |
| 同上 | 缩略图回填（`thumbnails.rs:275`） | 9.03 | **0.96** | 162.2 | **9.6** | `SCAN clips USING COVERING INDEX idx_clips_image_hash`，2,500 / 25K 行 |
| `CREATE INDEX idx_clips_zone_desc_created ON clips(zone DESC, created_at_ms DESC, relative_path ASC)`（对照：依赖 `'pinned' > 'history'` 的字典序） | 纯短词 `LIKE` 有命中 | 19.1 | 0.15 | 336 | 0.18 | `SCAN c USING INDEX idx_clips_zone_desc_created` |

说明：

- 表达式索引能精确匹配 `CASE WHEN zone='pinned' THEN 0 ELSE 1 END` 的语义，而 `ORDER BY CASE…` 本身不能被索引排序（SQLite 只为索引定义里的同一表达式提供顺序）。`(zone = 'pinned')` 返回 0/1，DESC 即 pinned 在前，与现有 CASE 完全等价且不依赖 zone 字符串的字典序。
- 该索引只服务“无长词”的 `search_clips` 分支；带长词的 FTS 分支以 `bm25` 为主排序键，用不上它。有命中时 19→0.16 ms 的原因：`LIMIT 50` 在索引序上只需回表 64 行；无序时要把全部 7,500 条命中排序并回表。
- 无命中时略慢（41→54 ms）：索引扫描 + 对每行回表读 `indexed_text` 比纯表扫描顺序读多一次随机访问；只有 10k 规模下“每次按键无命中”是最坏路径（约 54 ms/键），100k 时 540 ms。
- 两个部分索引的 WHERE 子句（`is_local_only = 1`、`kind = 'image'`）与查询谓词逐字一致；建索引耗时（10k/100k）：`idx_clips_search_rank` 0.21 s / 1.4 s（单次 DDL 成本，随 schema 版本升级执行），两个部分索引 0.3 s + 0.1 s @100k，索引本身很小（200 行 / 2,500 行量级）[INFERENCE：写入路径上的维护开销可忽略，因为只覆盖少数行]。

### 4.2 PRAGMA cache_size / mmap_size / page_size

在 10k 库（`scan` 模式，无索引改动，5 次最小值，ms）：

| 语句 | 默认（`cache_size = -2000`，2 MiB） | `cache_size = -65536`（64 MiB） | `-262144`（256 MiB） | `mmap_size = 1 GiB` | 64 MiB + mmap |
|---|---:|---:|---:|---:|---:|
| 纯短词 LIKE 1 字符 | 21.2 | 7.1 | 6.3 | 19.5 | 6.0 |
| 纯短词 LIKE 2 字 CJK | 23.2 | 8.6 | 8.2 | 19.2 | 7.1 |
| FTS 高频词 | 25.5 | 19.0 | 14.9 | 19.9 | 14.3 |
| FTS 常见词 | 3.3 | 3.1 | 2.9 | 3.1 | 2.8 |
| `local_only = 1` | 17.4 | 6.4 | 3.8 | 20.0 | 4.8 |
| hash 存在性未命中 | 8.8 | 2.4 | 1.2 | 8.7 | 1.4 |
| 缩略图回填 | 11.1 | 3.0 | 3.1 | 10.1 | 3.1 |
| 清空历史·选择 | 24.7 | 8.8 | 7.1 | 19.8 | 7.4 |
| `load_tracked_entries` | 10.9 | 8.9 | 8.5 | 8.9 | 9.1 |

- **64 MiB 缓存是 10k 规模最划算的一行改动**：64 MiB 能装下 10k 库工作集的大部分（~158 MiB 中 FTS 外的 clips 表 59 MiB + 索引 1.8 MiB），全扫描型语句 2–3× 提升；256 MiB 只再多 ~1 ms。`PRAGMA cache_size` 文档：“Query or change the suggested maximum number of database disk pages that SQLite will hold in memory at once per open database file”（[pragma.html#pragma_cache_size](https://sqlite.org/pragma.html#pragma_cache_size)）。
- **`mmap_size` 单独没有收益**（19.5 ms vs 21.2 ms），因为瓶颈是页解码与回表，不是 `pread` 系统调用；文档同时提示 mmap 有 I/O 错误变 `SIGBUS` 的风险（[mmap.html](https://sqlite.org/mmap.html)）。不建议。
- **100k 库（1.57 GiB）超出缓存**：64 MiB / 256 MiB 缓存下各语句与默认值差距在 ±20% 内（如 `local_only` 199→190/139 ms、LIKE 206→225/199 ms，噪声级别）；mmap 1 GiB 有 ~10% 的系统性小幅改善（LIKE 205→187、FTS 常见词 39→35）。100k 仍受 I/O 与逐行回表主导，只有索引能救。
- **`page_size = 16384` 实测更差**：文件大小不变（165.6 vs 165.7 MB），FTS 高频 20.4→34.7 ms、常见 2.9→7.6 ms、hash 未命中 7.8→24.6 ms、GC 13.9→21.5 ms、缩略图 9.0→11.7 ms；只有纯表扫描的 LIKE 变快（19.1→13.2 ms）。FTS 和随机回表都是小页访问，大页放大每次读的字节数。且 `PRAGMA page_size` 文档说明改页大小后必须 `VACUUM`（[pragma.html#pragma_page_size](https://sqlite.org/pragma.html#pragma_page_size)）。**不改**（默认 4,096 是 3.12.0 起的推荐值）。
- `trim_memory()` 的 `PRAGMA shrink_memory` 文档：“free up as much memory as it can, by calling sqlite3_db_release_memory()”（[pragma.html#pragma_shrink_memory](https://sqlite.org/pragma.html#pragma_shrink_memory)）；它释放缓存页但**不改变 `cache_size` 上限**，与 64 MiB 缓存设置兼容。

### 4.3 FTS5：两阶段查询、bm25/rank、tokenizer 选项、optimize

**两阶段查询（只改 SQL，不改索引）**。当前 SQL 在一次查询里对每个命中行回表取 15 列并计算 `bm25`，再排序取 50。改写为先在 FTS 表内排序取前 50 个 rowid，再回表：

```sql
SELECT c.id, …, c.first_file_path
FROM (SELECT rowid, bm25(clips_fts) AS r FROM clips_fts
      WHERE clips_fts MATCH ? ORDER BY r LIMIT ?) m
JOIN clips c ON c.rowid = m.rowid
ORDER BY m.r ASC, c.created_at_ms DESC, c.relative_path ASC
```

| 场景（仅长词、无短词） | 当前（单查询）10k | 两阶段 10k | 当前 100k | 两阶段 100k |
|---|---:|---:|---:|---:|
| 高频词（6,636 / 66,966 命中） | 20.4 | **8.9** | 263 | **134** |
| 常见词（844 / 8,796 命中） | 2.9 | **1.9** | 45 | **21** |
| 中等词（73 / 744 命中） | 0.9 | **0.7** | 4.7 | **3.2** |
| 仅 FTS 无排序（对照：`LIMIT 50` 无 `ORDER BY`） | — | 0.19 | — | 0.32 |

- 收益来源：回表从“全部命中”降为 50 次，bm25 与 `TEMP B-TREE` 从“带 15 列宽行”变为只带 `(rowid, r)`。（`bm25()` 必须对所有命中求值才能排序；`rank` 列也是默认 bm25 的别名，文档说用 `rank` 比直接调 `bm25()` 快，但我们的 clips 查询用的是无权重 `bm25(clips_fts)`，实测改写为 `ORDER BY rank` 无明显收益：21–23 vs 20.3 ms，100k 甚至更差。snippets 用了权重 `bm25(snippets_fts, 10.0, 1.0, 2.0)`，不能用 `rank`。）
- **限制**：当查询同时含短词（1–2 字符，走 `LIKE` 过滤）时，过滤必须在 `LIMIT` 之前完成，两阶段拿到的 50 个 rowid 可能全部被 `LIKE` 过滤掉，语义不等价——所以只有 `short_terms.is_empty()` 时可以走两阶段；混合查询（实测 27.6 ms @10k、424 ms @100k，高频长词 + CJK2）仍是全量过滤，需要另一条路（见 5 节 R3/R4 组合）。
- **trigram 与 <3 字符**：官方原文 —— “Substrings consisting of fewer than 3 unicode characters do not match any rows when used with a full-text query. If a LIKE or GLOB pattern does not contain at least one sequence of non-wildcard unicode characters, FTS5 falls back to a linear scan of the entire table.”（[fts5.html#the_trigram_tokenizer](https://sqlite.org/fts5.html#the_trigram_tokenizer)）。实测：对 trigram 表 `MATCH '"he"'` 与 `MATCH '"he"*'` 均返回 0 行；给 trigram 表加 `prefix='2'` 后同样 0 行（prefix 索引对 trigram tokenizer 无意义，trigram 只产出 3 字符 token）。
- **`detail=none` / `detail=column`**：我们的 MATCH 查询给每个词加了引号（`build_fts_match_query`，`query.rs:375-392`），即短语查询；实测两种设置下均报 `fts5: phrase queries are not supported (detail!=full)`；文档也写明“If the FTS5 table is created with the detail=none or detail=column option specified, full-text queries may not contain any tokens longer than 3 unicode characters”，而我们的词都 ≥ 3 字符（[fts5.html#the_detail_option](https://sqlite.org/fts5.html#the_detail_option)）。**不可用**。
- **`columnsize=0`**：文档说明该选项省掉 `xColumnSize` 备份表，而它“is in turn used by the built-in bm25 ranking function”（[fts5.html#the_columnsize_option](https://sqlite.org/fts5.html#the_columnsize_option)）。小样实测 bm25 在 `columnsize=0` 下仍可运行且数值相同，但 clips 的 docsize 表占比很小；为了 bm25 排序质量保留默认更稳。**不改**。
- **`optimize` / `automerge`**：文档称 “The 'optimize' command merges all individual b-trees … fastest form to query”，而 `automerge` 默认在每次 INSERT/UPDATE/DELETE 内自动合并（[fts5.html#the_optimize_command](https://sqlite.org/fts5.html#the_optimize_command)、[fts5.html#the_automerge_configuration_option](https://sqlite.org/fts5.html#the_automerge_configuration_option)）。实测模拟“每次捕获一个事务”逐行 autocommit 灌 4,000 篇 4 KiB 文本：高频词查询 0.95 ms，执行 `INSERT INTO f(f) VALUES('optimize')`（0.56 s）后 0.93 ms，无变化。**不需要定期 optimize**。
- **`snippets_fts`**：1,000 条 Snippet 的 bm25 查询 0.77 ms（10k）/ 2.23 ms（100k），纯短词分支 0.5–1.6 ms；即使 10 倍 Snippet 也不是问题，不单独优化。
- **外部内容表的手动维护是正确的**：`clips`/`snippets` 无触发器，写入用 `INSERT INTO clips_fts(clips_fts, rowid, …) VALUES ('delete', …)` + 新行插入（`store.rs:55`、`store.rs:121`），snippet 全量重建用 `'rebuild'`（`store.rs:199`），符合 [fts5.html#external_content_tables](https://sqlite.org/fts5.html#external_content_tables) 与 [fts5.html#the_delete_command](https://sqlite.org/fts5.html#the_delete_command) 的模式；不需要加触发器（加了反而每次写多两条 SQL）。

### 4.4 prepare_cached、动态 SQL 与 `SQLITE_STMTSTATUS_*`

- 整个 crate **没有任何 `prepare_cached`**（`grep prepare_cached` 0 命中）；所有语句每次调用都 `conn.prepare(...)` 重新编译；`trim_memory` 里的 `flush_prepared_statement_cache()`（`schema.rs:115`）因此是空操作。rusqlite 文档：`prepare_cached` “Prepare a SQL statement for execution, returning a previously prepared (but not currently in-use) statement if one is available. The returned statement will be cached for reuse by future calls to prepare_cached once it is dropped.”；缓存默认容量小（“a connection will hold a relatively small number of cached statements”，可用 `set_prepared_statement_cache_capacity` 调整）（[docs.rs/rusqlite/0.32.1 Connection](https://docs.rs/rusqlite/0.32.1/rusqlite/struct.Connection.html)）。
- 实测每条语句的编译成本（SQLite 3.54，`EXPLAIN` 准备 + 取首行，500 次平均）：zone 分页 17 µs、FTS 搜索 11 µs、纯短词 LIKE 搜索 **127 µs**（3 个 LIKE 的复杂排序）、GC `local_only` 4 µs。与查询耗时相比：zone 分页 0.04 ms 里编译占 30%；每次按键的 LIKE 分支编译占 0.13 ms（小，但白花）；reconcile 每条 clip 3–5 条固定语句 × 10k 条 ≈ 0.15–0.25 s/全量（估算 [INFERENCE]：按每语句 10 µs × 4 语句 × 10k）。
- 适合缓存的：固定 SQL 文本的语句（`query.rs:226` zone 分页、`query.rs:319/362` 中短词个数固定的形状、`gc.rs:139`、`thumbnails.rs:275/313`、`clear.rs:121/147`、`store.rs` 全部、`schema.rs:235`、`file_clip.rs` 全部）。动态拼接的 `search_clips`/`search_snippets` 文本随短词个数变化，命中率低，且编译成本仅 0.01–0.13 ms，缓存价值小（可保留 `prepare`）。
- `SQLITE_STMTSTATUS_*`：rusqlite 的 `Statement::get_status(StatementStatus)` 可取 `FullscanStep、Sort、AutoIndex、VmStep、RePrepare、Run、FilterMiss、FilterHit、MemUsed` 计数器（[docs.rs/rusqlite/0.32.1 enum StatementStatus](https://docs.rs/rusqlite/0.32.1/rusqlite/enum.StatementStatus.html)、[c3ref/c_stmtstatus_counter.html](https://sqlite.org/c3ref/c_stmtstatus_counter.html)）。用途是**回归验证**（例如断言总览查询 `FullscanStep == 0`、搜索有索引时 `Sort == 0`），不是提速手段；本笔记的优化都用 `EXPLAIN QUERY PLAN` 验证。

### 4.5 OFFSET vs keyset（fold-group 分页）

| 位置 | OFFSET 查询 | keyset 等价 |
|---|---:|---:|
| 第 1 组（OFFSET 10） | 0.04 ms | 0.04 ms |
| 第 101 组（OFFSET 1010） | 0.07 ms | 0.04 ms |
| 最后一组（10k：OFFSET 9960；100k：OFFSET 99960） | 0.36 ms / 5.19 ms | 0.04 / 0.05 ms |

- `idx_clips_zone_created` 已经让 OFFSET 只需沿索引跳过行、不回表，成本为 O(offset) 的索引项计数。默认 `fold_group_size = 10`（`config.rs:77`），10k 规模下最坏一次展开最后 fold group 是 0.36 ms，离 16.7 ms 帧预算很远；100k 时 5.2 ms 仍可接受，但要等 10 倍以后才需要。
- keyset 需要 UI 状态携带上一页的 `(created_at_ms, relative_path)` 游标，并处理同毫秒并列、删除/新捕获导致的漂移，还要改 `query_fold_group_clips(display, group_index)` 的 FFI 签名（`query.rs:107`）。**收益 0.3 ms，成本高，不做**；在笔记里留一条触发条件：若单次 OFFSET > 20 ms（约 400k 条 history）再改。

### 4.6 其他证据支持的小改动

| 改动 | 位置 | 改前 → 改后（10k / 100k） | 说明 |
|---|---|---|---|
| 清空历史删除 tracked_files 用范围谓词：`WHERE relative_path >= 'history/' AND relative_path < 'history0'`（`'/'` 后一字节是 `'0'`）替代 `substr(relative_path, 1, 8) = 'history/'` | `clear.rs:147` | 1.19→0.50 ms / 20.33→8.25 ms | 计划从全索引 SCAN 变为 `SEARCH tracked_files (relative_path>? AND relative_path<?)`；语义等价（`'history/'` 前缀范围），只在清空历史时跑一次，优先级低 |
| `stats()` 的 `COUNT(*) history` 与总览的 `COUNT(*) history`（每次刷新两次） | `query.rs:60, 172` | 0.25 / 3.6–4.5 ms | 可用 `MAX(rowid)`？不行（删除后空洞）；保持现状，或合并到一次调用由客户端缓存。收益 ≤ 3.6 ms @100k，不做 |
| `load_tracked_entries` 全表读入 HashMap | `schema.rs:235`、`reconcile.rs:271` | 8.5 / 179 ms | 设计用途是与目录扫描做集合 diff，必须全量；100k 时 179 ms 每次 reconcile 可接受；不做 |
| 清空历史 `SELECT relative_path, is_local_only FROM clips WHERE zone='history'` 后逐条 `delete_clip_row`（每条 4 条 SQL） | `clear.rs:121, 138` → `store.rs:34, 55, 66` | 16.0 / 303 ms + N× 点查 | 未来可改为 `DELETE FROM clips WHERE zone='history' AND is_local_only=0` + FTS `'delete-all'`+`rebuild`，但涉及文件系统删除顺序与崩溃一致性，不在本次范围 [INFERENCE] |

## 5. 建议（按 收益 ÷ 风险 排序）

| 优先级 | 改动 | 代码/DDL 位置 | 实测收益 | 风险 |
|---|---|---|---|---|
| **R1** | 打开连接时 `PRAGMA cache_size = -65536;`（64 MiB） | `local_cache/schema.rs:68-73` 的 `execute_batch` 追加一行 | 10k：LIKE 21→7 ms、`local_only` 17→4 ms、hash 未命中 8.8→1.2 ms、缩略图 11→3 ms、清空选择 25→9 ms；1 行可回退 | 低：常驻 64 MiB（`trim_memory` 已存在）；100k 无收益；不改语义 |
| **R2** | 两个部分覆盖索引（GC + 缩略图） + 提升 `CURRENT_CACHE_SCHEMA`（重建 schema） | `local_cache/schema.rs:176-177` 之后追加：`CREATE INDEX idx_clips_local_only ON clips(zone, relative_path, created_at_ms) WHERE is_local_only = 1;` `CREATE INDEX idx_clips_image_hash ON clips(hash, relative_path) WHERE kind = 'image';` | 10k：GC 选择 13.9→0.09 ms、hash 未命中 7.8→0.01 ms、缩略图回填 9.0→0.96 ms；100k：335→0.73、135→0.01、162→9.6 ms | 低：部分索引仅覆盖 2%/25% 行；需确认查询谓词与 WHERE 子句一致（`gc.rs:139` 的 `zone = 'history' AND is_local_only = 1`；`thumbnails.rs:275/313` 的 `kind = 'image'`） |
| **R3** | 表达式索引 + `search_clips` 纯短词分支改 `ORDER BY (c.zone = 'pinned') DESC, c.created_at_ms DESC, c.relative_path ASC` | `schema.rs:176-177` 后追加：`CREATE INDEX idx_clips_search_rank ON clips((zone = 'pinned') DESC, created_at_ms DESC, relative_path ASC);`；`local_cache/query.rs:292-295` 改写 ORDER BY | 10k：1–2 字符有命中搜索 19.1→0.16 ms；100k：336→0.18 ms；无命中：41→54 ms（10k）/ 420→540 ms（100k） | 中：排序语义必须与 CASE 逐字等价（已验证）；额外索引写入维护约 +0.7 MB@10k [INFERENCE]；无命中路径略慢，整体每次按键 P95 由 41 ms 降到 54 ms 的最坏值需自行权衡（若在意无命中，保留原 ORDER 或在短词为空时另走 FTS 两阶段） |
| **R4** | `search_clips` 的 FTS 分支在 `short_terms.is_empty()` 时改为两阶段查询（FTS 子查询 `rowid, bm25 AS r … ORDER BY r LIMIT ?` 再 JOIN `clips`） | `local_cache/query.rs:258-299`（`search_clips`）；短词非空时保持现 SQL | 10k：高频词 20.4→8.9 ms、常见词 2.9→1.9 ms、中等词 0.9→0.7 ms；100k：263→134、45→21、4.7→3.2 ms | 中：需保持 `LIMIT` 绑定与排序 tie-break（`r ASC, created_at_ms DESC, relative_path ASC`），并只对无短词分支生效；需新增 `c.rowid` 列或子查询返回 rowid |
| **R5** | 清空历史 use range 谓词 | `local_cache/clear.rs:147` 把 `WHERE substr(relative_path, 1, 8) = 'history/'` 改为 `WHERE relative_path >= 'history/' AND relative_path < 'history0'` | 1.19→0.50 ms @10k；20.33→8.25 ms @100k | 低：仅清空历史时运行，收益毫秒级 |
| **R6** | 固定形状语句改用 `conn.prepare_cached(...)`；并让 `trim_memory` 的 `flush_prepared_statement_cache` 真正有内容可刷新 | `query.rs:226`（zone 分页）、`gc.rs:139`、`thumbnails.rs:275/313`、`clear.rs:121/147`、`schema.rs:235`、`store.rs` 各 `tx.prepare`（`store.rs:142/170/305/314`）、`file_clip.rs:120/160` | 每次调用省 4–17 µs 编译（zone 分页 0.04 ms 的约 30%）；reconcile 全量省 ~0.15–0.25 s/10k [INFERENCE] | 低：`prepare_cached` 返回 `CachedStatement`，在事务内 drop 后归还缓存；注意动态字符串 SQL（`search_clips`/`search_snippets`）不要用（低命中率）；rusqlite 缓存容量默认很小，必要时 `set_prepared_statement_cache_capacity(64)` |
| **R7** | 打开时 `PRAGMA optimize=0x10002;`，`trim_memory`/关闭前 `PRAGMA optimize;` | `local_cache/schema.rs:68-73` 之后一次；`trim_memory`（`schema.rs:112-116`） | 首次 3.8 ms（带 `analysis_limit` 采样），之后 0.0 ms；本库计划无变化（plan 不变）；按官方建议为长连接 + 每日/每小时一次的维护，**不指望它提速当前形状** | 低：官方明确推荐长连接在打开时跑 `0x10002`、周期跑 `optimize`（[pragma.html#pragma_optimize](https://sqlite.org/pragma.html#pragma_optimize)）；会产生 `sqlite_stat1` |
| **R8** | Snippet 纯短词分支去掉 `CASE WHEN (s.title LIKE ?)` 的排序（或两段 UNION 保留 title 优先） | `local_cache/query.rs:350-358` | 若接受“不再 title 优先”：0.80→0.12 ms @10k（有命中，早停 50 行）；严格保留语义需两段 UNION，收益约 2× [INFERENCE] | **中**：CASE 并非常量——`WHERE` 允许仅命中或 body/group 的行，CASE 给 title 命中 0、其余 1，改掉会改变排序；Snippet 仅 1k 行且 ≤ 1.6 ms，**暂不做** |

## 6. 不建议改动（do NOT change）

| 项 | 为什么不做 |
|---|---|
| WAL + `synchronous = NORMAL` | 已是该工作负载（单写者、可丢最近一次提交的缓存索引）的推荐组合；`journal_mode` 是持久设置，`synchronous` 是连接设置（[wal.html](https://sqlite.org/wal.html)、[pragma.html#pragma_synchronous](https://sqlite.org/pragma.html#pragma_synchronous)）。无证据表明它拖慢查询；改 `synchronous=FULL`/`DELETE` 只会增加写延迟 |
| `page_size` 改为 16 KiB/32 KiB | 实测 16 KiB 让 FTS 高频 20.4→34.7 ms、常见词 2.9→7.6 ms、hash 回表 7.8→24.6 ms、GC 13.9→21.5 ms，仅纯表扫描的 LIKE 变快；文件大小不变；改页大小须 `VACUUM` 且只对新建库有效（[pragma.html#pragma_page_size](https://sqlite.org/pragma.html#pragma_page_size)） |
| `mmap_size` | 单独无收益（19.5 vs 21.2 ms @10k）；100k 也就 ~10%；有 `SIGBUS` 风险（[mmap.html](https://sqlite.org/mmap.html)） |
| FTS5 `prefix=` on trigram | 实测 `prefix='2'` 后 `MATCH '"he"'` / `'"he"*'` 仍 0 行；trigram tokenizer 只产出 3 字符 token，官方未定义 prefix 对 trigram 的加速（[fts5.html#the_trigram_tokenizer](https://sqlite.org/fts5.html#the_trigram_tokenizer)） |
| FTS5 `detail=none` / `detail=column` | 带引号短语查询直接报 `fts5: phrase queries are not supported (detail!=full)`；文档还限制 token ≤ 3 字符（[fts5.html#the_detail_option](https://sqlite.org/fts5.html#the_detail_option)） |
| FTS5 `columnsize=0` | 文档明确 `xColumnSize` 被 `bm25` 使用（[fts5.html#the_columnsize_option](https://sqlite.org/fts5.html#the_columnsize_option)）；`docsize` 表占比小；省空间收益 [INFERENCE] < 2%，不值得冒排名质量风险 |
| 定期 `INSERT INTO clips_fts(clips_fts) VALUES('optimize')` | 实测无收益（0.95→0.93 ms），`optimize` 一次要 0.56 s（4k 文档）；默认 automerge 已在 DML 内自动合并（[fts5.html#the_automerge_configuration_option](https://sqlite.org/fts5.html#the_automerge_configuration_option)） |
| 给 `clips_fts` 加同步触发器 | 现有手动 `'delete'` + insert 模式正确（外部内容表规范）；触发器会让每次写多两条 SQL 且无法省掉现有代码，纯增负担 |
| `OFFSET` → keyset 分页 | 10k 最坏 0.36 ms、100k 5.2 ms；改 FFI 签名与 UI 状态不值 |
| `prepare_cached` 用于动态拼接的 `search_clips`/`search_snippets` | SQL 文本随短词个数变化，缓存命中率低，编译成本仅 0.01–0.13 ms |
| `bm25(clips_fts)` 改为 `ORDER BY rank` | 理论更快（[fts5.html#sorting_by_auxiliary_function_results](https://sqlite.org/fts5.html#sorting_by_auxiliary_function_results)），实测无差异（21–23 vs 20.3 ms） |
| 去掉 `stats()` 的 `COUNT(*)` | O(N) 但 covering index 只读索引：0.25 ms @10k、3.6–4.5 ms @100k；每次刷新一次，无必要 |
| 给 `tracked_files` 加其他索引 | 点查已走主键唯一索引；全表读取是设计使然（集合 diff）；`substr` 删除改为范围谓词（R5）已足够 |
| 给 `snippets` 加新索引 | 1,000 条 Snippet 所有查询 ≤ 2.2 ms（100k 时 10k 条 ≤ 3.8 ms）；`idx_snippets_enabled_order` 已覆盖 enabled/order |
| `clips` 上给 `indexed_text`/`preview_text` 建覆盖索引 | 每行 ~4 KiB 文本，覆盖索引等于复制整张表（+59 MiB@10k、+587 MiB@100k），写入与体积代价远超收益；全扫描型 LIKE 的正解是 R1 缓存 + R3 早停 |

## 7. 局限与未验证项

- 所有耗时来自 `/tmp` 合成数据（Zipf 拉丁词 + CJK + 代码 token + 10% 近似重复），不是用户真实库；真实文本的重复度、长度分布（`max_text_size_mb = 10`，`config.rs:47, 58` 允许 10 MB 文本，但捕获路径通常远小于此）可能让 FTS 命中数分布不同。10k 的“高频词 6,636/7,500 文本行命中”已接近最坏情况。
- 测的是 warm cache 最小值；冷启动首次查询需从磁盘读页，CLI 与 App 的先后顺序、APFS 缓存状态都未模拟。
- CLI SQLite 3.54.0 与 App 的 bundled 3.46.0 存在版本差；FTS5 trigram、表达式/部分索引均为 3.46 已支持特性，但个别查询计划细节可能有差异 [INFERENCE]。
- 写入路径开销（新索引对每次捕获 INSERT / reconcile 的影响）未实测，仅给出 DDL 构建耗时与行数估计 [INFERENCE]；`prepare_cached` 的真实收益按编译耗时估算 [INFERENCE]。
- 未对 `synchronous` / WAL / 并发（多个连接）做压测；当前 Local Cache 设计为单连接（`LocalCache` 持有 `Connection`）。
- 未评估 `SQLITE_STMTSTATUS_*` 的接入成本；仅建议作为回归验证手段。

## 8. 来源

**SQLite 官方**
- FTS5 总览、trigram tokenizer、<3 字符与 LIKE/GLOB 回退：<https://sqlite.org/fts5.html#the_trigram_tokenizer>
- FTS5 `columnsize` 选项：<https://sqlite.org/fts5.html#the_columnsize_option>
- FTS5 `detail` 选项：<https://sqlite.org/fts5.html#the_detail_option>
- FTS5 `bm25()` 与按辅助函数结果排序（`rank`）：<https://sqlite.org/fts5.html#the_bm25_function>、<https://sqlite.org/fts5.html#sorting_by_auxiliary_function_results>
- FTS5 `automerge` 与 `optimize` 命令：<https://sqlite.org/fts5.html#the_automerge_configuration_option>、<https://sqlite.org/fts5.html#the_optimize_command>
- FTS5 外部内容表与 `'delete'` 命令：<https://sqlite.org/fts5.html#external_content_tables>、<https://sqlite.org/fts5.html#the_delete_command>
- PRAGMA `cache_size` / `mmap_size` / `page_size` / `shrink_memory` / `optimize` / `analysis_limit`：<https://sqlite.org/pragma.html#pragma_cache_size>、<https://sqlite.org/pragma.html#pragma_mmap_size>、<https://sqlite.org/pragma.html#pragma_page_size>、<https://sqlite.org/pragma.html#pragma_shrink_memory>、<https://sqlite.org/pragma.html#pragma_optimize>、<https://sqlite.org/pragma.html#pragma_analysis_limit>
- PRAGMA `journal_mode` / `synchronous` / `temp_store`：<https://sqlite.org/pragma.html#pragma_journal_mode>、<https://sqlite.org/pragma.html#pragma_synchronous>、<https://sqlite.org/pragma.html#pragma_temp_store>
- WAL 模式：<https://sqlite.org/wal.html>；mmap：<https://sqlite.org/mmap.html>
- CREATE INDEX（部分索引、表达式索引、DESC）：<https://sqlite.org/lang_createindex.html>
- 查询优化器概览（covering index、ORDER BY 优化、查询计划器）：<https://sqlite.org/optoverview.html>、<https://sqlite.org/queryplanner.html>
- 语句状态计数器：<https://sqlite.org/c3ref/c_stmtstatus_counter.html>

**rusqlite 0.32.1 文档**
- `Connection::prepare_cached` / `set_prepared_statement_cache_capacity` / `flush_prepared_statement_cache`：<https://docs.rs/rusqlite/0.32.1/rusqlite/struct.Connection.html>
- `StatementStatus` 枚举：<https://docs.rs/rusqlite/0.32.1/rusqlite/enum.StatementStatus.html>
- `Statement::get_status`：<https://docs.rs/rusqlite/0.32.1/rusqlite/struct.Statement.html>

**仓库内文件**
- Schema、PRAGMA、索引与 FTS5 定义：`core/foldclip-core/src/local_cache/schema.rs:68-73`、`122`、`130-222`、`235`
- 查询与动态 SQL：`core/foldclip-core/src/local_cache/query.rs:45-130`、`168-196`、`211-298`、`311-428`
- GC、清空、缩略图、reconcile/写入：`gc.rs:106-139`、`clear.rs:117-147`、`thumbnails.rs:275-313`、`store.rs:34-318`、`file_clip.rs:79-242`、`reconcile.rs:271`、`reconcile.rs:445`
- 默认配置与规模：`core/foldclip-core/src/config.rs:55-58`（`max_items=1000`、`max_age_days=90`、`max_image_size_mb=10`、`max_text_size_mb=10`）、`config.rs:76-77`（`default_visible_history=10`、`fold_group_size=10`）
- 调用频率：`apps/macos/Sources/FoldclipCoreBridge/PanelNavigationState.swift:395-416`（按键即搜）、`FoldclipStore.swift:357-364`（limit=50）、`FoldclipStore.swift:564`（`stats()`）
- 依赖版本：`core/Cargo.toml:18`、`core/Cargo.lock:647-648,876-877`；libsqlite3-sys 0.30.1 捆绑 SQLite 3.46.0（<https://docs.rs/crate/libsqlite3-sys/0.30.1>，以及 v0.32.1 tag 的 `libsqlite3-sys/sqlite3/sqlite3.h`）
