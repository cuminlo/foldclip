# Foldclip 存储协议规范 (Storage Protocol v1.0)

> 本规范定义 Foldclip **Sync Folder** 的全部磁盘布局、文件命名、元数据格式、手工文件兼容规则、防回环写入与多端同步一致性策略。术语定义见根目录 [`GLOSSARY.md`](../GLOSSARY.md)。

> **平台状态**：macOS 与 Android 客户端均已实现并遵守本协议；文中两端路径与缓存约定均为现行实现规范。

---

## 1. 顶层目录树规范

Foldclip 开箱即用并提供各平台默认 **Sync Folder** 路径，同时支持用户在各端设置中自由指定任意本地文件夹作为 **Sync Folder**：

- **macOS 默认路径**：`~/.config/foldclip`
- **Android 默认路径**：`Documents/foldclip`（通过系统公共文档目录 `Environment.DIRECTORY_DOCUMENTS/foldclip` 解析）

> 切换自定义 **Sync Folder** 路径时，核心引擎仅切换指向到新目录（初始化并切换/重建 **Local Cache** 后触发 **Reconcile**），保留原目录文件原封不动。

```text
<Sync Folder>/
├── config.toml                                 # 跨端共享策略配置（保留上限、图片限制、默认折叠条数等）
├── .gitignore                                  # 初始化时自动生成（如不存在），方便直接 git init
├── .stignore                                   # 可选模板提示（不强行覆盖用户已有 .stignore）
├── history/                                    # History Clip 滚动历史区（受自动清理管控）
│   ├── 2026-12-14/                             # 按 UTC 日期分层，避免单目录万级小文件
│   │   ├── 231509120_7a3f9c12.txt              # 纯文本原始文件（逐字节等于剪贴板原文）
│   │   ├── 231509120_7a3f9c12.meta.toml        # 可选 Sidecar 元数据（仅记录来源 App/设备时存在）
│   │   └── 232044501_e4b108da.png              # 原始图片文件
│   └── 2026-12-15/
│       └── 015301842_a1b2c3d4.txt
├── pinned/                                     # Pinned Clip 置顶区（豁免清理，用户拖入文件即置顶）
│   ├── 20261215T015301842Z_a1b2c3d4.txt
│   └── 20261215T015301842Z_a1b2c3d4.meta.toml
└── snippets/                                   # Snippet 区（一级子目录 = Snippet Group，单 .md = 单条 Snippet）
    ├── 01_工作常用/
    │   ├── _folder.toml                        # 可选分组元数据（显示名、排序、启用状态）
    │   ├── 01_个人邮箱.md
    │   └── 02_会议纪要模板.md
    └── 02_开发命令/
        ├── 01_Git清理分支.md
        └── 02_Docker查看日志.md
```

### 1.1 严禁进入 **Sync Folder** 的本机私有数据

以下数据必须存放在各操作系统的本机应用目录，严禁写入 **Sync Folder**：

- **Local Cache**（`index.db`、`index.db-wal`、`index.db-shm`、`thumbnails/<hash>.webp`；缩略图按最长边 ≤ 512 px 降采样为 WebP，由后台队列生成，也可通过 `generate_thumbnail` 同步生成；`index.db` 同时承载仅存本机的 **File Clip** 滚动历史，绝不写入 **Sync Folder**，在主动重建本机缓存或切换 **Sync Folder** 时一并清空）：
  - macOS：`~/Library/Caches/com.foldclip.app/`
  - Android：`context.cacheDir/foldclip/`
- **本机偏好设置**（同步文件夹路径、本机全局快捷键、自动粘贴开关、弹窗位置、本机应用黑名单、Shizuku 开关）：
  - macOS：`UserDefaults`（`~/Library/Preferences/com.foldclip.app.plist`）
  - Android：`DataStore` / `context.filesDir/local.toml`

---

## 2. 历史记录区规范 (`history/`)

### 2.1 目录与标准文件名格式

- **日期子目录**：`history/YYYY-MM-DD/`（严格使用 **UTC 日期**，防止跨时区设备产生时序倒挂）。
- **标准文件名**：`<HHMMSSmmm>_<hash8>.<ext>`
  - `HHMMSSmmm`：9 位 UTC 时分秒毫秒（如 `015301842` 表示 `01:53:01.842 UTC`）。
  - `hash8`：文件内容 **BLAKE3 哈希的前 8 位小写十六进制字符**。
  - `ext`：
    - 文本固定写成 `.txt`（UTF-8 编码，无 BOM，完整保留原始换行符与空格，不含任何包裹语法）。
    - 图片按源格式或无损 PNG 写成 `.png` / `.jpg` / `.jpeg` / `.webp`（默认截屏落盘为 `.png`）。

### 2.2 可选 **Sidecar** 元数据 (`*.meta.toml`)

与 **Clip** 主文件同目录、同主文件名加 `.meta.toml` 后缀（例如 `015301842_a1b2c3d4.meta.toml`）：

```toml
schema = 1
created_at_ms = 1797299581842
source_app = "com.microsoft.VSCode"    # 可选：来源应用 Bundle ID 或包名
source_app_name = "Visual Studio Code" # 可选：可读应用名
device = "MacBook-Pro"                 # 可选：写入设备名
```

- **可选性**：删除 `.meta.toml` 不影响主内容文件的识别与展示；主内容文件被删除时，孤立的 **Sidecar** 会被核心引擎自动清理。
- **隐私简洁**：当用户关闭“记录来源应用与设备名”选项时，完全不生成 **Sidecar**，目录里只保留纯粹的内容文件。

### 2.3 外部手工拖入文件的兼容规则

当用户在文件管理器中直接把 `.md`、`.txt` 或图片拖入 `history/` 或任意日期子目录时：

1. **识别白名单扩展名**：
   - 文本：`.txt`、`.md`、`.json`、`.yaml`、`.yml`、`.toml`、`.csv`、`.log`（需为合法 UTF-8，且文件大小 ≤ 文本软上限 10 MB）。
   - 图片：`.png`、`.jpg`、`.jpeg`、`.webp`、`.gif`（需通过魔数头校验，且 ≤ `config.toml` 配置的 `max_image_size_mb`）。
2. **时间戳兜底策略**：
   - 优先解析路径标准格式 `YYYY-MM-DD/HHMMSSmmm`；
   - 其次读取同名 **Sidecar** 的 `created_at_ms`；
   - 均无时，回退使用文件系统 `mtime`（若无则用首次发现时间戳）。
3. **绝不篡改用户文件**：核心引擎禁止私自重命名或移动用户手工放入的文件（除非用户主动在 App 内执行置顶或删除）。

---

## 3. 置顶区规范 (`pinned/`)

- **物理隔离与直觉操作**：**Pinned Clip** 独立存放于 `pinned/`，自动清理器只扫描 `history/`，物理上消除误删风险；用户把任意合规文件直接拖入 `pinned/` 即视为置顶，移出即取消置顶。
- **标准文件名**：`<YYYYMMDDTHHMMSSmmmZ>_<hash8>.<ext>`（扁平存放），同样支持可选同名 **Sidecar** 与用户手工拖入的普通文本/图片文件。
- **置顶 / 取消置顶操作**：
  - **置顶（Pin）**：将 `history/YYYY-MM-DD/<time>_<hash>.<ext>`（及 **Sidecar**）原子移动并重命名到 `pinned/<YYYYMMDDTHHMMSSmmmZ>_<hash>.<ext>`。
  - **取消置顶（Unpin）**：从 `pinned/` 原子移回对应 UTC 日期的 `history/YYYY-MM-DD/` 目录。

---

## 4. 片段区规范 (`snippets/`)

### 4.1 目录与文件映射规则

- **一级子目录 = Snippet Group**：
  - v1 规范锁定为单层分组（对齐“**Snippet Group** → **Snippet**”两级结构）。若用户手动创建了深层子目录，展示时将路径展平（如 `开发/Docker`），不报错、不丢失。
  - 若用户在 `snippets/` 根目录直接放置 `.md` 或 `.txt` 文件，自动归入内置虚拟分组 `"未分组 (Uncategorized)"` 展示。
- **单个 `.md`（或 `.txt`）文件 = 单条 Snippet**：
  - 默认标题为去掉扩展名与可选数字排序前缀后的文件名（如 `01_个人邮箱.md` → 展示标题 `个人邮箱`，默认排序权重 `1`）。
  - **Snippet** 正文纯静态原样粘贴，不解析任何动态变量。
  - **文件名跟随标题**：App 内保存 **Snippet** 时，只要请求携带的标题与文件名所表达的标题不同，核心就把文件重命名为 `[NN_]<标题>.<原扩展名>`（显式排序随行为前缀，同名冲突由文件名分配器追加 `-2`、`-3` 并保留 `title:` 别名），随后删除旧文件。Frontmatter `title:` 别名不算文件名：早期构建留下的「原名 + 别名」文件在下一次携带标题的保存时同样改名跟随。App 内「新建片段」创建的文件以核心导出的占位标题「未命名片段」命名（重名时追加 `-2`、`-3`），首次保存真实标题时按同一规则改名；`未命名片段-2.md`、`snippet.md` 等只是该规则的首个实例。目标名与当前文件名仅字母大小写不同（任何文字）时不改名，改写 `title:` 别名。标题与文件名已一致的保存不改名，不带标题的保存从不改名；仅清除排序时仍去掉 `NN_` 前缀。**Reconcile / 文件监听器从不改名**。详见 `docs/adr/0007-placeholder-snippet-filename-yields-to-title.md`。

### 4.2 可选分组元数据 (`_folder.toml`)

放在 **Snippet Group** 目录内部（例如 `snippets/01_工作常用/_folder.toml`），完全可选：

```toml
schema = 1
name = "工作常用"      # 显式覆盖目录名（例如目录名不便包含特殊符号时）
order = 10            # 分组显示顺序（升序，缺省按目录名前缀数字或字典序）
enabled = true        # false 时在弹窗中隐藏该分组
```

### 4.3 **Snippet** 可选 YAML Frontmatter 白名单解析规则

```markdown
---
title: Git 强制同步远程分支
order: 20
enabled: true
---
git fetch --all && git reset --hard origin/main
```

**解析铁律（防止误伤本身以 `---` 开头的 Markdown/YAML 模板）**：
1. 仅当文件第 1 行精确为 `---`（允许 `\r\n`）、之后存在单独成行的闭合 `---`；
2. 且中间块能被严格解析为合法 YAML Mapping，**并且所有顶层键均为 Foldclip 白名单键的子集**（白名单：`title`、`order`、`enabled`、`foldclip`）；
3. 满足以上全部条件时，才剥离 Frontmatter 并以余下内容（去掉闭合 `---` 后的首个换行符）作为粘贴正文；
4. **若不满足**（例如文章模板自带 `author`、`tags`、`date` 等字段，或仅仅是 Markdown 分隔线），则**将整篇文件 100% 原封不动视为粘贴正文**；
5. **写入克制原则**：通过 App 内置编辑器保存 **Snippet** 时，如果 `enabled == true` 且标题与文件名一致、排序已由文件名前缀表达，默认不写入 Frontmatter。
6. **文件名跟随标题**：本次保存携带的标题与文件名派生的标题不同时（Frontmatter `title:` 别名不算文件名），先按 §4.1 重命名再应用第 5 条，重命名后的文件通常无需 `title:`；因同名冲突得到 `-N` 后缀、或目标名与当前文件名仅字母大小写不同时，仍写入 `title:` 别名。

---

## 5. 跨端共享配置 (`config.toml`)

存放于 `<Sync Folder>/config.toml`，保证 macOS 与 Android 遵守一致的保留与展示策略：

```toml
schema = 1

[history]
max_items = 10000           # history/ 最大保留条数（0 表示不限）
max_age_days = 365          # history/ 最大保留天数（0 表示不限）
max_image_size_mb = 10      # 单张图片最大允许落盘体积（MB）
max_text_size_mb = 10       # 单条文本最大允许落盘体积（MB）
move_to_top_on_paste = true # 粘贴旧 History Clip 时是否刷新时间戳顶到最新

[display]
default_visible_history = 10 # 未搜索时直接展开的最近 History Clip 条数
fold_group_size = 10         # 更早历史按 Fold Group 分段的每组条数
```

- `config.toml` 不存在时以内置默认值运行，首次在界面修改配置时再原子创建。
- 某字段缺失或格式错误时，单项回退默认值并发出警告通知，绝不导致启动崩溃。

---

## 6. 同步安全、防回环与一致性机制

### 6.1 原子写入与忽略规则

所有平台写入 **Sync Folder** 时必须遵循 **Write-Temp-Sync-Rename**：
1. 在目标文件同级目录创建临时文件 `.foldclip-tmp-<uuid>`；
2. 写入完整字节并执行 `sync_all()`；
3. 原子 `rename` 到最终目标文件名。

文件监听与扫描器强制忽略以下路径（注意：**以下忽略规则仅针对相对于 Sync Folder 根目录的相对路径生效**，绝不得将包含 `.config` 等隐藏祖先目录的绝对路径直接传入过滤）：
- 所有以 `.` 开头的文件与目录（如 `.git/`、`.stfolder/`、`.foldclip-tmp-*`、`.DS_Store`、`.syncthing.*.tmp`）；
- `Thumbs.db`、`desktop.ini`；
- 匹配 `*.sync-conflict-*` 的 Syncthing 冲突文件：对于 `snippets/` 中出现的冲突文件，索引器保留读取并触发冲突提醒事件，提示用户在界面中比对合并；`history/` 中出现的冲突副本不索引、不展示，由 **GC** 与 **Clear History** 顺带删除。

### 6.2 双向防回环状态机

1. **写入 → File Watcher 防回环**：核心引擎维护近期自写路径缓存 `SelfWriteGuard`（相对路径 → BLAKE3 哈希 + 时间戳，TTL 3 秒）。完成原子写入并更新 **Local Cache** 后登记该记录；Watcher 收到 `FSEvents` / `inotify` 事件时，若路径与当前文件内容哈希命中缓存，直接跳过。
2. **主动粘贴 → 系统剪贴板监听器防回环**：
   - **macOS**：写回系统剪贴板时附加自定义类型标记 `org.foldclip.internal` 并记录最新的 `NSPasteboard.changeCount`，轮询器命中该标记或 `changeCount` 时直接忽略。
   - **Android**：记录内部写回的内容/图片指纹（SHA-256 内容哈希，带 `text:` / `image:` / `uri:` 类型前缀）+ 3 秒抑制窗口（`SelfWriteFingerprintWindow.DEFAULT_TTL_MS = 3000`），遇到同指纹回声直接跳过。

### 6.3 去重与自动清理（GC）

- **去重规则**：
  - 每次写入新内容前先计算全内容 BLAKE3 哈希 `H`。
  - **若 `pinned/` 中已存在哈希为 `H` 的 Pinned Clip**：**直接跳过写入 `history/`，且不修改 `pinned/` 原文件**（置顶条目已固定位于列表顶部，零冗余副本、零无谓跨端同步）。
  - **若 `history/` 中已存在哈希为 `H` 的 History Clip（且为标准命名文件）**：先原子写入新时间戳文件并校验成功，再删除旧文件及旧 **Sidecar**，最后更新 **Local Cache**（永远先写新后删旧）。
  - **File Clip** 按规范化后的有序路径列表计算 BLAKE3 哈希，在 **Local Cache** 内完成去重并刷新时间戳顶置，不产生重复条目。
- **自动清理**：
  - 启动完成首次 **Reconcile** 延迟 15 秒后，以及每累计新增 20 条 **History Clip** 时节流触发。
  - 范围严格限定在 `history/` 内（同步型 **History Clip**）及 **Local Cache** 内的本机 **File Clip**；两者共用同一份 `max_items` 额度和同一条按创建时间排序的时间线，`max_age_days` 按创建时间而非最后访问时间计算。只有**标准命名**文件参与计数、过期与去重；手动放入 `history/` 的非标准命名文件会被索引展示，但不受保留策略影响。执行 **Clear History** 时一并清除。
  - 同步型条目被清理时**永久删除**对应原始文件（不进废纸篓）及其 **Sidecar**、索引行与缓存缩略图，删除经同步传播到所有设备；需要长期保留的条目必须置顶为 **Pinned Clip**。本机 **File Clip** 只删 **Local Cache** 行，源文件不动。每次清理后回收变空的 `YYYY-MM-DD/` 目录，并顺带删除孤立 **Sidecar** 与 `*.sync-conflict-*` 冲突副本（二者都不进索引，应用内无法找回）。
  - 默认值 `max_items = 10000`、`max_age_days = 365`（一年）的依据：10,000 条时列表、搜索与预览查询最慢约 20 ms，`index.db` 约 158 MiB；条数上限只限制条目数量，单条体积由 `max_image_size_mb` / `max_text_size_mb` 单独限制。`config.toml` 中的值不做上限校验，`0` 表示不限；偏好设置表单的 `100,000` 条 / `36,500` 天上限只是客户端防手滑。

### 6.4 **Reconcile**（全量对账）

在 App 冷启动（同步首轮对账）、文件监听防抖、系统休眠唤醒（macOS `NSWorkspace.didWakeNotification`）、Android 切回前台、5 分钟空闲兜底或用户低频排障触发时执行：
1. **锁外快照与增量比对**：先短暂加锁读取 **Local Cache** 的 `tracked_files` 快照与当前内存态 `mutation_generation` 后立即释放锁；在锁外遍历 **Sync Folder**（仅 `stat` 路径、大小与 `mtime`）并与之比对；增量比对与删旧清理仅针对来自 **Sync Folder** 的追踪文件，保留 **Local Cache** 中标记为本机专属的 **File Clip** 不被误删；
2. **分批事务提交与并发写保护**：新增或变更文件在锁外流式读取并计算 BLAKE3、解析元数据与正文（`> 2 MiB` 文本仅截取前 `64 KiB` 索引），再按批次（默认每批最多 `100` 条且受字节上限约束）短暂加锁提交 SQLite 事务、更新索引与缩略图队列并在批次间释放锁；每次提交前校验 `mutation_generation`，若扫描期间发生过本地写入或删除则放弃过期批次并由单飞队列补跑一次；已删文件移除索引与缩略图缓存；
3. **单飞合并与性能目标**：同一时间最多运行一个后台 **Reconcile** 任务，并发触发与空闲周期检查合并为至多一次后续补跑（过去 5 分钟内已完成过任意一次对账则跳过周期兜底）；10,000 个文件的无变更快速 **Reconcile** 预算为 15 µs/条（10,000 条约 150 ms；CI 实测中位数 ≈ 104 ms，约 10.4 µs/条）。
