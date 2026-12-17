# Foldclip

Foldclip 是一个把剪贴板历史、置顶内容与常用文本片段直接存放在本地文件夹中的跨平台工具。本词汇表定义产品与系统共用的核心概念边界。

## Language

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

**Fold Group**（折叠组）:
历史列表中按固定条数分段折叠的区间（如 `11–20`），用于在未搜索时保持列表紧凑。
_Avoid_: 分段, 历史分组

**Snippet**（片段）:
用户主动维护的可复用纯静态文本模板，归属于某个 **Snippet Group**。
_Avoid_: 代码片段, 模板

**Placeholder Title**（占位标题）:
通过 App 新建 **Snippet** 时自动赋予的临时标题，表示用户尚未命名；一旦被真实标题取代，由它派生的文件名随之让位。
_Avoid_: 默认标题, untitled snippet

**Snippet Group**（片段分组）:
用于归类 **Snippet** 的一级分组，在界面中可折叠展示与启停。
_Avoid_: Folder, Snippet Folder, 片段目录

**Local Cache**（本机缓存）:
仅存放在当前设备本地、绝不进入 **Sync Folder** 的本地数据（搜索索引、缩略图以及本机 **File Clip**），可随时销毁并重建（重建时同步型内容从 **Sync Folder** 恢复，本机 **File Clip** 一并清空）。
_Avoid_: database, sync cache

**Sidecar**（伴生元数据）:
与 **Clip** 配对的可选辅助元数据文件，用于记录来源应用和写入设备等非正文信息，删除不影响 **Clip** 本身。
_Avoid_: metadata file, frontmatter

**Clear History**（清空历史）:
删除全部 **History Clip**（含 **File Clip**）及其 **Sidecar** 的操作，保留 **Pinned Clip** 与 **Snippet**。
_Avoid_: 清空历史记录, 清空文件夹, 清空全部

**Reconcile**（对账）:
扫描 **Sync Folder** 并将磁盘实际状态增量同步到 **Local Cache** 的过程。
_Avoid_: sync, refresh, reindex

**External Import**（外部导入）:
从第三方剪贴板工具（如 Maccy、Clipy）只读提取数据并转换为 **Clip**、**Snippet Group** 与 **Snippet** 写入 **Sync Folder** 的单向操作，不回写源数据库。
_Avoid_: 同步, sync, 双向同步
