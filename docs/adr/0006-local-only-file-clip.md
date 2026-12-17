# 仅存本机的文件引用条目（Local-Only File Clip）

Status: Accepted

macOS 端支持捕获剪贴板中的本地文件复制（`public.file-url`，含单选、多选与图片文件），以**文件引用模型**记为 **File Clip**（仅保存有序本地路径列表，不拷贝文件字节），并由 `foldclip-core` 直接存储在当前设备的 **Local Cache**（`index.db`）中，绝不写入 **Sync Folder**，也不支持置顶或转存为 **Snippet**。

## Considered Options

- **继续跳过所有文件引用（v1.0 原方案）**：虽保持数据模型最简，但与 macOS 用户在 Maccy / Clipy 中的高频使用习惯（在 Finder 复制文件后从历史找回粘贴）存在明显体验缺口。
- **将文件字节拷贝进 Sync Folder**：跨设备可直接拿到文件本体，但复制大文件或文件夹会迅速撑爆 Git / Syncthing 同步目录并击穿轻量内存与磁盘预算。
- **将文件引用写入 Sync Folder**：可保持 **Sync Folder** 为唯一持久数据源，但本机绝对路径在 Android 或另一台设备上几乎必然失效，反而产生跨端噪点与本机目录结构暴露。
- **在 Application Support 另建独立本机持久化库**：重建缓存时可保留文件引用，但 **File Clip** 仅为短期滚动历史且不支持置顶，为此维护第二套持久化与合并查询逻辑得不偿失。

## Consequences

- **Sync Folder** 保持 100% 跨平台纯净，规划中的 Android 端不受 macOS 路径污染；**File Clip** 仍由 `foldclip-core` 统一管理搜索（文件名 + 路径）、排序、去重、**Fold Group** 与 GC。
- **Reconcile** 扫描 **Sync Folder** 时保留 **Local Cache** 中的本机 **File Clip** 不误删；用户主动执行「重建本机缓存」或切换 **Sync Folder** 时，**File Clip** 随缓存一并清空。
- 粘贴时校验原文件是否存在，多选文件任一缺失即阻断默认粘贴并提示，防止静默漏发；`Option + Enter` 始终可复制路径纯文本。
