# 依次粘贴的会话状态留在客户端

Status: Accepted

**Sequential Paste** 需要 `foldclip-core` 新增一次按历史顺序返回全部 **History Clip**（含 **File Clip**，不含 **Pinned Clip** 与 **Snippet**）的轻量候选查询；而一次 **Sequential Paste Session** 的冻结候选、当前位置、上次粘贴时间与剪贴板变更计数等状态机，以及 ⌘V 派发，留在 macOS 客户端。会话状态依赖 `NSPasteboard` 变更计数、全局快捷键与 CGEvent 派发等平台机制，核心对此一无所知；把会话状态机放进核心会把平台剪贴板与事件时序拖入共享层，而它既不落盘、规则也少。

## Considered Options

- **会话状态机下沉核心，经 FFI 暴露 begin/next/向客户端提供平台输入**：Android 可直接复用同一遍历语义；但核心必须接受 changeCount、节流与派发结果等平台信息，属于为推测性跨端复用而破坏分层。
- **会话状态机与候选顺序都留在客户端**：改动最快；但客户端将自行筛选与排序历史，直接违反业务逻辑只在核心、客户端不得自行排序的不变量。

## Consequences

- 核心必须提供只读的完整历史候选查询，顺序与历史列表一致；macOS 客户端只消费该顺序，绝不自行排序或拼装历史。
- 依次粘贴从不触发 `promoteOnPaste`，不改变历史顺序；会话状态仅存在于内存，不写入 **Sync Folder** 或 **Local Cache**。
- 若未来 Android 需要完全一致的会话语义，再将纯状态机下沉核心，并以新 ADR 取代本决定。
