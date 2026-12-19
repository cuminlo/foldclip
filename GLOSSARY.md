# Foldclip

Foldclip 是一个把剪贴板历史、置顶内容与常用文本片段直接存放在本地文件夹中的跨平台工具。本词汇表定义产品与系统共用的核心概念边界。

## Language

### 产品概念

**Sync Folder**（同步文件夹）:
用户指定的本地根目录，是 Foldclip 唯一的持久数据源，可由任意第三方同步工具跨设备同步。
_Avoid_: `sync_dir`, 数据目录, 同步根目录

**Clip**（剪贴条目）:
用户复制并被 Foldclip 保存的单条文本、图片或本机文件引用内容，分为 **History Clip** 与 **Pinned Clip**。
_Avoid_: 历史项, 剪贴板记录, HistoryItem

**History Clip**（历史条目）:
保存在滚动历史区的 **Clip**，受保留条数与天数上限的自动清理策略管控。
_Avoid_: 普通历史, 滚动记录

**Pinned Clip**（置顶条目）:
保存在置顶区的 **Clip**，豁免自动清理并在列表顶部优先展示。
_Avoid_: 收藏项, 固定记录

**File Clip**（文件条目）:
仅保存在当前设备本地、记录一次复制操作中一个或多个本地文件引用的 **History Clip**，不进入 **Sync Folder**，也不支持置顶。
_Avoid_: 文件引用, FileReference, 本地文件记录

**Sequential Paste**（依次粘贴）:
从最新 **History Clip** 起按历史顺序逐个粘贴、到最旧条目即止且不循环的粘贴动作；只遍历历史条目，不触及 **Pinned Clip** 与 **Snippet**，也不改变条目顺序。
_Avoid_: 连续粘贴, 批量粘贴, 轮询粘贴

**Sequential Paste Session**（依次粘贴会话）:
一次 **Sequential Paste** 从首次触发起，到走完候选、出现新的剪贴板内容或因空闲超时而结束为止的遍历过程；候选顺序在会话开始时冻结。未能送入前台应用的条目（未开启 **Auto-Paste**、辅助功能未授权或没有前台应用）不推进会话，下一次触发重试同一条。
_Avoid_: 粘贴队列, 依次粘贴队列, 粘贴轮次

**Fold Group**（折叠组）:
历史列表中按固定条数分段折叠的区间（如 `11–20`），用于在未搜索时保持列表紧凑。
_Avoid_: 分段, 历史分组

**Snippet**（片段）:
用户主动维护的可复用纯静态文本模板，归属于某个 **Snippet Group**。
_Avoid_: 代码片段, 模板

**Placeholder Title**（占位标题）:
通过 App 新建 **Snippet** 时自动赋予的临时标题，表示用户尚未命名；它与其他标题一样，保存后被文件名跟随。
_Avoid_: 默认标题, untitled snippet

**Snippet Group**（片段分组）:
用于归类 **Snippet** 的一级分组，在界面中可折叠展示与启停。
_Avoid_: Folder, Snippet Folder, 片段目录

**Snippet Management**（片段管理）:
用户集中维护全部 **Snippet Group** 与 **Snippet**（含禁用态）的专用界面，覆盖新建、编辑、启用/禁用、排序与删除；与 **Panel** 中仅呈现启用态片段相分离。
_Avoid_: 片段管理窗口, 片段编辑器, 片段目录管理

**Panel**（面板）:
通过全局快捷键或菜单栏唤出的浮动选择界面，用于浏览、搜索与粘贴 **Clip**，以及仅浏览和粘贴启用态的 **Snippet Group** 与 **Snippet**；它只负责快速选取，不承担 **Snippet Management** 的全量维护职责。
_Avoid_: 弹窗, 浮窗, 历史窗口, Clipboard Window

**Auto-Paste**（自动粘贴）:
在 **Panel** 中确认 **Clip** 或 **Snippet** 后，将其送入此前使用的前台应用的行为；未开启 **Auto-Paste**、辅助功能未授权或没有前台应用时，仅将其复制到系统剪贴板。它不指 macOS 系统级的“自动填充（AutoFill）”。
_Avoid_: 自动填充, AutoFill, 自动粘贴开关

**Sync Auto-Copy**（同步自动写入剪贴板）:
其他设备经同步工具新增到 **Sync Folder** 的 **History Clip** 在运行时 **Reconcile** 中成为最新历史条目后，由本机客户端自动写入系统剪贴板的行为（仅文本与图片）。它不置顶、不发送粘贴快捷键、不触发 **Auto-Paste**；本机已有更新的非自身剪贴板变化时不覆盖。该条目仍由 **Core** 判定，平台写入留在 **Client**。
_Avoid_: 同步自动粘贴, 自动复制, Sync Auto-Paste

**Local Cache**（本机缓存）:
仅存放在当前设备本地、绝不进入 **Sync Folder** 的本地数据（搜索索引、缩略图以及本机 **File Clip**），可随时销毁并重建（重建时同步型内容从 **Sync Folder** 恢复，本机 **File Clip** 一并清空）。
_Avoid_: database, sync cache

**Sidecar**（伴生元数据）:
与 **Clip** 配对的可选辅助元数据文件，用于记录来源应用和写入设备等非正文信息，删除不影响 **Clip** 本身。
_Avoid_: metadata file, frontmatter

**Conflict Copy**（冲突副本）:
同步工具（如 Syncthing）在并发修改同一文件时生成的、文件名含 `.sync-conflict-` 的副本，本身不是 **Clip** 或 **Snippet**。`snippets/` 中的 **Conflict Copy** 保留供用户比对合并并触发冲突提醒；`history/` 中的 **Conflict Copy** 不出现在列表中，由自动清理与 **Clear History** 删除。
_Avoid_: 冲突文件, 同步冲突, conflict file

**Clear History**（清空历史）:
删除全部 **History Clip**（含 **File Clip**）及其 **Sidecar** 的操作，保留 **Pinned Clip** 与 **Snippet**。
_Avoid_: 清空历史记录, 清空文件夹, 清空全部

**Reconcile**（对账）:
扫描 **Sync Folder** 并将磁盘实际状态增量同步到 **Local Cache** 的过程。
_Avoid_: sync, refresh, reindex

**External Import**（外部导入）:
从第三方剪贴板工具（如 Maccy、Clipy）只读提取数据并转换为 **Clip**、**Snippet Group** 与 **Snippet** 写入 **Sync Folder** 的单向操作，不回写源数据库。
_Avoid_: 同步, sync, 双向同步

### 架构分层

**Core**（共享核心）:
承载 Foldclip 全部业务逻辑（文件命名、去重、搜索排序、**Reconcile** 与自动清理）的唯一层；**Client** 只能经由 **FFI Boundary** 使用它，绝不自行扫描或解析 **Sync Folder**。
_Avoid_: 底层, 引擎, engine, 后端, backend

**FFI Boundary**（FFI 边界）:
把 **Core** 的能力以各平台原生绑定暴露给 **Client** 的薄层，只负责数据搬运与错误转换；它不是独立的缓存层或排队层，也不包含任何业务逻辑。
_Avoid_: 中间层, bridge, 绑定层, wrapper

**Client**（原生客户端）:
运行在某一平台上、直接与用户交互的原生应用（如 macOS 客户端、Android 客户端）；它自身不持有业务逻辑，所有读写都经 **FFI Boundary** 交给 **Core**。
_Avoid_: 应用层, 前端, frontend, UI
