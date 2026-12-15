# Foldclip 产品与双端交互规范 (Product & Platform Spec v1.0)

> 本文档定义 Foldclip 的统一产品交互逻辑，以及 **macOS（Swift）** 与 **Android（Kotlin）** 各自针对操作系统特性的工程实现规范、权限模型与视觉方向。术语定义见根目录 [`GLOSSARY.md`](../GLOSSARY.md)。

---

## 1. 核心交互模型（搜索与折叠融合）

### 1.1 统一悬浮面板与双模式切换

Foldclip 在桌面端使用一套轻量级自定义悬浮面板，提供「历史」与「片段」两个核心视图模式：

```text
┌──────────────────────────────────────────────────────────┐
│ 🔍 搜索历史记录...                      [历史] [片段] Tab │  ← 打开即自动聚焦输入框
├──────────────────────────────────────────────────────────┤
│ 📌 置顶 (Pinned)                                         │
│   [P1] ssh root@10.0.1.24 -p 2222                        │
├──────────────────────────────────────────────────────────┤
│ 最近记录 (1–10)                                          │
│ ▸ [1]  https://github.com/cuminlo/foldclip       VS Code │  ← 默认直接展开前 10 条
│   [2]  [🖼 1920×1080 PNG] 缩略图预览                截图   │
│   [3]  git rebase -i HEAD~3                        iTerm │
│   ...                                                    │
│   [0]  产品会议纪要 2026-12-15...                  Notes │
├──────────────────────────────────────────────────────────┤
│ ▸ 11 – 20  (10 条)                                    ›  │  ← Fold Group 分段折叠
│ ▸ 21 – 30  (10 条)                                    ›  │    悬停 / → 键 / 点击展开
│ ▸ 31 – 40  (10 条)                                    ›  │
├──────────────────────────────────────────────────────────┤
│ ↵ 粘贴   ⌥↵ 纯文本   ⌘P 置顶   ⌘S 存为片段   ⌫ 删除      │  ← 底部微提示栏（可隐藏）
└──────────────────────────────────────────────────────────┘
```

#### 模式 A：历史模式（默认快捷键 `Ctrl + Shift + V`）

- **未输入搜索词时**：
  1. 若存在 **Pinned Clip**，在顶部展示置顶区；
  2. 紧接直接展开最近 `N` 条 **History Clip**（默认 `10` 条，读取自 `config.toml`），左侧显示快捷键角标 `1–9, 0`；
  3. 第 `N+1` 条及更早的 **History Clip** 按 `fold_group_size`（默认每组 `10` 条）折叠为 **Fold Group**（`11–20`、`21–30`、`31–40`...）；
  4. **Fold Group 展开交互**：键盘高亮折叠行按 `→` 或 `Enter`，或鼠标悬停 `180 ms` / 点击，侧边滑出子浮层（或原地平滑展开）显示该组条目，组内同样支持数字键盲选；按 `←` 或 `Esc` 收起。
- **输入任意搜索词时**：
  1. **自动解除所有 Fold Group 折叠**，在全量 **Clip** 中执行中英文模糊搜索（支持在设置开启“历史搜索时顺带显示匹配 **Snippet**”）；
  2. 按匹配相关度扁平列出结果并高亮命中区间；
  3. 清空搜索词瞬间恢复折叠视图。

#### 模式 B：片段模式（默认快捷键 `Ctrl + Shift + B`）

- **未输入搜索词时**：
  1. 列出所有已启用的 **Snippet Group**（按排序规则排列）；
  2. 每个 **Snippet Group** 默认以折叠项呈现（显示名称与内含 **Snippet** 数量），悬停 / 按 `→` / 点击展开组内条目（支持设置“记住上次展开分组”或“单分组默认展开”）。
- **输入任意搜索词时**：
  1. **自动解除分组折叠**，同时匹配 **Snippet** 标题与正文（标题命中权重更高），扁平呈现结果并在右侧灰字标注所属 **Snippet Group**。
- **双模式互切**：在面板内按 `Tab`（或点击顶部模式切换胶囊），在「历史」与「片段」间切换并保留当前搜索词。

### 1.2 面板内全键盘操作规范

| 按键 | 行为 |
| :--- | :--- |
| `↑` / `↓` 或 `Ctrl+P` / `Ctrl+N` | 上下移动选中项 |
| `→` / `←` | 展开 / 收起 **Fold Group** 或 **Snippet Group** |
| `Enter` | 粘贴选中条目（macOS 默认自动粘贴；未授权时回填系统剪贴板） |
| `Option + Enter` | 粘贴为纯文本（或强制仅回填剪贴板不自动粘贴，可按习惯映射） |
| `Cmd + 1..9, 0` | 快速选中当前展开组对应编号条目并粘贴（另提供“搜索框为空时纯数字触发”可选开关） |
| `Cmd + P` | 将当前 **History Clip** 设为 **Pinned Clip**，或取消置顶 |
| `Cmd + S` | 将当前文本 **Clip** 一键转存为 **Snippet**（弹出轻量选择分组与标题框） |
| `Option + Delete` / `Cmd + Delete` | 删除当前选中条目（避免误触普通 `Delete` 删搜索词） |
| `Space`（无搜索聚焦或长按 `Option` / 悬停） | 侧边浮出完整文本 / 高清图片预览 Popover |
| `Tab` | 在「历史模式」与「片段模式」之间切换 |
| `Esc` | 有搜索词先清空搜索词；已展开子组先收起；否则关闭面板 |

---

## 2. 全局快捷键、设置与片段管理

### 2.1 全局基础快捷键（极简范围）

不做单分组或单条 **Snippet** 独立热键，全局快捷键严格聚焦以下 4 项（均可自由录制与清除）：

| 动作 | 默认快捷键（macOS） | 说明 |
| :--- | :--- | :--- |
| **打开剪贴板历史** | `Ctrl + Shift + V` (`⌃⇧V`) | 避开系统 `⌘⇧V`，保持跨平台肌肉记忆一致 |
| **打开片段列表** | `Ctrl + Shift + B` (`⌃⇧B`) | 直达片段模式 |
| **暂停 / 恢复录制** | 无默认（可自定义） | 临时静默不采集剪贴板，状态栏图标灰显提示 |
| **清空历史记录** | 无默认（可自定义） | 二次确认（可配跳过），默认保留所有 **Pinned Clip** |

### 2.2 macOS 设置窗口结构（Preferences）

1. **通用（General）**：开机自启、**Sync Folder** 路径选择（默认 `~/.config/foldclip`，带“在 Finder 中打开”与立即 **Reconcile** 按钮；更改路径时仅切换指向到新目录，初始化并切换 **Local Cache** 后触发 **Reconcile**，保留旧目录原封不动并提示用户如需合并可手动复制）、面板默认位置（跟随光标/鼠标附近、屏幕居中、菜单栏下方）、自动粘贴开关与辅助功能权限状态检查、粘贴后是否将旧条目顶置。
2. **外观与历史（History & Display）**：默认直出条数（10）、**Fold Group** 每组条数（10）、历史保留上限（条数/天数，读写 `config.toml`）、单张图片体积上限、主题（跟随系统 / 浅色 / 深色）。
3. **快捷键（Shortcuts）**：简洁单列键值表单 + 录制控件 + 一键恢复默认。
4. **隐私与排除（Privacy）**：自动遵循系统敏感标记开关（默认开启）、应用黑名单（内置 1Password、Bitwarden、KeePassXC、钥匙串访问等，支持 `+` 选用本机 `.app`）、是否记录来源应用与设备名。
5. **同步与诊断（Sync & Storage）**：实时显示当前 **Sync Folder** 路径、**History Clip** / **Pinned Clip** / **Snippet** 数量、磁盘占用、**Local Cache** 大小、“重建本机缓存”按钮，以及一键复制推荐 `.gitignore` / `.stignore`。

### 2.3 内置片段管理窗口（双栏布局）

- **左栏（分组与片段树）**：展示 `snippets/` 下的 **Snippet Group** 与 **Snippet** 树；支持新建分组/片段、右键重命名/删除、拖拽调整排序、启用勾选框；底部提供 **“在 Finder / 外部编辑器打开”** 按钮。
- **右栏（编辑区）**：**Snippet** 标题输入、所属 **Snippet Group** 显示、纯文本多行编辑区（可选等宽字体与行号，失焦或 `Cmd+S` 原子落盘为 `.md`）；右上角标明相对路径。

---

## 3. macOS 原生客户端规范 (`apps/macos/`)

1. **默认存储与开箱即用**：默认 **Sync Folder** 路径为 `~/.config/foldclip`（默认路径解析复用 `foldclip-core`）。首次启动直接自动初始化该目录并投入使用，不弹出阻塞式引导向导；随时可在设置中更改路径。**Local Cache** 与本机偏好设置仍保留在系统应用私有目录。
2. **菜单栏常驻与无 Dock 图标**：配置 `LSUIElement = YES`，仅驻留顶部 `NSStatusItem`；图标区分正常态、暂停录制态（半透明+斜杠）、存在同步冲突态（微小角标）。
3. **非抢焦点悬浮面板**：使用自定义 `NSPanel` 子类，设置 `.nonactivatingPanel` 与 `collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient]`，确保在全屏 App 上方也能瞬间弹出且不切出桌面 Space；弹出前记录前台应用，关闭时精准归还焦点。
4. **弹窗定位算法**：默认模式先尝试通过 `AXUIElement` 读取聚焦输入框的光标屏幕坐标（`kAXSelectedTextRangeAttribute` → `kAXBoundsForRangeParameterizedAttribute`），不支持时回退 `NSEvent.mouseLocation`，并做多显示器可见区域钳制。
5. **剪贴板监听与敏感过滤**：以 `250ms` ~ `300ms` 间隔轮询 `NSPasteboard.general.changeCount`，变更后按顺序前置拦截（绝不传入 Rust 核心）：
   1. 检查录制是否处于暂停状态；
   2. 检查自身内部回写标记 `org.foldclip.internal` 或已登记的 `changeCount`；
   3. 检查敏感剪贴板标记（`org.nspasteboard.ConcealedType`、`org.nspasteboard.TransientType`、`org.nspasteboard.AutoGeneratedType`、`com.agilebits.onepassword`、`de.petermaurer.TransientPasteboardType`）；
   4. 检查前台应用 `bundleIdentifier` 是否命中本机黑名单；
   5. 提取优先级：存在图片（`public.png` / `public.tiff`）且无独立纯文本或纯截图时转 PNG 入库；否则提取 `public.utf8-plain-text`（富文本降级纯文本；纯 `public.file-url` 本地文件引用直接跳过）。
6. **自动粘贴与优雅降级**：已获辅助功能权限（`AXIsProcessTrusted()`）时，写回剪贴板 → 归还前台焦点 → 延迟 `30~50ms` 通过 `CGEvent` 发送 `Cmd + V`；未授权时仅回填剪贴板并弹出轻提示 Toast，不打断用户。

---

## 4. Android 原生客户端规范 (`apps/android/`)

### 4.1 权限、目标版本与文件访问

- **目标版本与架构**：Android 端约定 `minSdk = 30`（Android 11+），`compileSdk = targetSdk = 36`（Android 16）。日常开发与调试优先构建 `arm64-v8a` 并在真机验证，正式发版再按需扩展多 ABI。
- **默认路径与开箱预填**：Android 默认 **Sync Folder** 为 `Documents/foldclip`（由 Kotlin 通过 `Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOCUMENTS)/foldclip` 解析绝对路径后传给 `foldclip-ffi`）。
- **权限申请与自定义**：首次启动引导申请 `MANAGE_EXTERNAL_STORAGE`（Android 11+ `ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION`），引导页预填上述默认路径，允许用户直接确认开用，或当场/后续在设置中自由更改为本地任意目录（如第三方同步文件夹），直接交由 Rust 核心进行原生读写与 `inotify` 监听。
- **切换目录策略**：在设置中更改 **Sync Folder** 路径时，仅切换指向并初始化新目录（切换/重建 **Local Cache** 后触发 **Reconcile**），保留旧目录原封不动并提示用户如需合并可手动复制。

### 4.2 混合采集架构（5 条通道）

由于 Android 10+ 限制普通后台进程静默读取剪贴板，客户端提供基础开箱通道与进阶可选通道：

> **M3 MVP 分期说明**：M3 MVP 先交付基础通道 **1 + 2 + 3**（App 前台自动捕获、下拉快捷磁贴、系统分享菜单）以及完整的历史/片段/设置页面和切回前台自动 **Reconcile**；通道 **4**（悬浮球/悬浮面板）与通道 **5**（Shizuku 后台监听）归入 M3 之后的增强迭代（代码层预留扩展接口，不阻塞 MVP 交付）。

| 通道 | 面向用户 | 触发机制与实现要点 |
| :--- | :--- | :--- |
| **1. App 前台自动捕获** | 所有用户 | 切回前台（`onWindowFocusChanged(true)`）读取 `ClipboardManager`；未带敏感标记的新内容自动存入 `history/` 并弹出轻量可撤回提示 |
| **2. 下拉快捷磁贴（Tile）** | 所有用户 | 点击 `TileService` 拉起透明无动画的 1px Trampoline Activity 获取短暂前台焦点 → 读剪贴板入库 → 150ms 内自动 `finish()` 并弹 Toast |
| **3. 系统分享菜单（Share Intent）** | 所有用户 | 注册 `ACTION_SEND`（`text/plain`、`image/*`），在任意 App 分享至 Foldclip 一键存入历史或存为 **Snippet** |
| **4. 可选悬浮球 / 悬浮面板** | 高频采集用户 | 可选开启 `SYSTEM_ALERT_WINDOW`：点击悬浮按钮一键抓取当前剪贴板或呼出迷你悬浮搜索窗 |
| **5. 进阶 Shizuku 后台监听** | 极客用户 | 独立可选模块（默认关闭）：通过 Shizuku 代理监听系统剪贴板事件实现后台无感捕获；Shizuku 未运行时无感回落普通模式 |

### 4.3 敏感过滤、页面结构与前台对账

- **敏感过滤**：Android 13 (API 33)+ 严格检查 `ClipDescription.EXTRA_IS_SENSITIVE`，为 `true` 时直接丢弃；支持本机配置密码管理器排除与一键暂停捕获。
- **页面结构（Jetpack Compose + Material 3）**：
  1. **历史 Tab**：顶部搜索栏 + 置顶横条 + 最近 10 条直出 + **Fold Group** 折叠分段（`11–20`、`21–30`）+ 点击复制 + 长按菜单（置顶、转存 **Snippet**、预览详情、分享、删除）。
  2. **片段 Tab**：按 **Snippet Group** 折叠列表 + 全局搜标题与正文 + 新建分组/片段与简洁 `.md` 编辑页。
  3. **设置页**：**Sync Folder** 选择、手动 **Reconcile**、同步策略配置（读写 `config.toml`）、磁贴/悬浮窗引导、Shizuku 开关与诊断信息。
- **切回前台自动 Reconcile**：鉴于系统省电策略可能在后台挂起进程，每次 `ON_RESUME` 自动触发一次快速 **Reconcile**（`< 50 ms`），保证界面始终与最新同步文件一致。

---

## 5. 视觉与图标方向

- **品牌图形意象**：**“折叠折角的文件夹 / 纸页（Fold）” + “回形针 / 夹子（Clip）”** 的极简几何融合。
  - macOS 菜单栏使用 16×16pt / 18×18pt 纯单色线条模板图标（适配亮/暗模式）；主图标符合 macOS 圆角矩形光学规范。
  - Android 提供标准 Adaptive Icon 并支持 Material You Monochrome 主题图标。
- **界面视觉基调**：高信息密度而不拥挤，桌面端结合现代毛玻璃材质与明确层级；代码类条目使用等宽字体；弹窗淡入与轻位移严格控制在 `≤ 120 ms`，保持轻快克制。
