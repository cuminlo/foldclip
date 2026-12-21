# Android 界面规范

适用范围：`apps/android/` 下全部 Jetpack Compose 界面（三个 Tab、首次设置、对话框与分享面板）。通知栏与磁贴的系统文案不在本文范围；领域术语见 [GLOSSARY](../GLOSSARY.md)。

## 1. 文字三层规则

界面上每一段文字只能是下面三种之一，同一屏内不得出现第四种：

| 层级 | 载体 | 长度 | 用途 |
| :-- | :-- | :-- | :-- |
| 标题 | `MaterialTheme.typography` 的标题角色 | — | 屏标题、区块标题、行标题 |
| 辅助文字 | 共享组件的 `supporting` | 1 行、≤ 24 字 | 一行说清这一行是什么 |
| 说明 ⓘ | `ExplainerSheet`（ModalBottomSheet） | ≤ 120 字 | 背景知识、边界条件、平台限制 |

- 输入框的提示与错误只走 `label` / `placeholder` / `supportingText` / `isError`，不在输入框下方另放提示段落。
- 错误呈现 = 标题 + 一行原因 + 一个动作；没有动作可做的错误不打断用户。
- 设置页每个区块至多一个 ⓘ（挂在 `SectionHeader`），首次设置页至多一个 ⓘ（右上角），列表页没有 ⓘ。
- 行与行之间不堆叠要点；写不进一行辅助文字的内容要么进 ⓘ，要么拆成独立行。

## 2. 设计 token

全部定义在 `apps/android/app/src/main/java/com/foldclip/app/ui/FoldclipTheme.kt` 与 `Components.kt`：

- **颜色**：Android 12+ 使用 Material You 动态取色；更低版本回退到品牌色板（青绿 primary、赤陶 secondary、琥珀 tertiary，`surfaceContainer*` 五档齐全）。界面只读 `MaterialTheme.colorScheme.*`，不写 `Color.X` 字面量。
- **字号**：Material 3 类型比例原样使用，不覆盖任何 `TextStyle`；数字元信息（计数、大小、时间）用 `TextStyle.tabular()` 启用等宽数字，避免列表抖动。
- **间距**：`FoldclipSpacing` 四档 4 / 8 / 16 / 24 dp；Material 组件内部留白由组件自带。
- **形状**：只用 `MaterialTheme.shapes`（extraSmall 8 / small 12 / medium 16 / large 24 / extraLarge 32）。
- **尺寸**：`FoldclipSizes`（CTA 56、图标底座 40、空状态图标 96、行内进度 18）。
- **图标**：`material-icons-core` 加 `ui/icons/FoldclipIcons.kt` 中手写的 Material 24dp 矢量。不引入 `material-icons-extended`：release 未开启 minify，会把整套图标打进 APK。

## 3. 共享组件（`ui/Components.kt`）

| 组件 | 用途 |
| :-- | :-- |
| `SectionHeader(title, onInfo, trailing)` | 区块 overline 标题，可挂 ⓘ 与尾部计数 |
| `SwitchRow` | 开关行：标题 + 一行辅助 + Switch |
| `ActionRow` | 可点行：标题 + 一行辅助 + 右箭头；可带图标，可标记为破坏性 |
| `ValueRow` | 只读值行：标题 + 路径或统计（等宽、最多两行） |
| `IconRow` | 图标底座 + 文案，用于引导与要点 |
| `StatusPill` | 状态胶囊；负面状态固定使用 `errorContainer` |
| `EmptyState` / `LoadingState` | 空状态（图标 + 标题 + 一行辅助）/ 居中加载 |
| `FoldclipSearchField` | 列表页唯一的搜索框 |
| `ExplainerSheet` | ⓘ 说明 |
| `ModalProgressScrim` | 不可取消的阻塞进度（切换 Sync Folder） |

新界面先组合这些组件；确实缺组件时把它加进 `Components.kt`，不在页面内复制一份。

## 4. 页面结构

### 首次设置（`SetupScreen`）

单屏两阶段：未获权限时请求「所有文件访问权限」，已获权限后确认 Sync Folder 并打开。路径修改走共享的 `SyncFolderSheet`，设置页的「更改」复用同一张 Sheet；设置页不再回到首次设置屏。冷启动自动打开已保存的 Sync Folder 时不闪现设置屏；从设置页切换 Sync Folder 时旧会话留在屏上并盖一层阻塞进度。

### 设置（`SettingsTab`）

`TopAppBar` + 四个区块：同步 / 采集 / 存储 / 高级。每个区块 = `SectionHeader` + 裸 `ListItem` + 内缩分割线，不使用卡片。「高级」默认折叠，收纳同步策略（`config.toml`）、Shizuku 后台监听与诊断信息。

### 历史与片段

`TopAppBar` + 常驻 `FoldclipSearchField`；区块标题用 `SectionHeader`，计数以等宽数字显示。片段组是一行 `ListItem`：折叠箭头 / 组名 / 「N 个片段」/ Switch + ⋮（重命名、上移、下移、删除）；展开的组以「新建片段」行结尾；TopAppBar 的动作只有「新建分组」。历史行的长按菜单保留（置顶、转存 Snippet、预览、分享、删除），不加尾部 ⋮。

空状态统一为 `EmptyState`：无历史「还没有剪贴记录 / 复制内容或使用磁贴后，会出现在这里」，无片段「还没有片段 / 新建分组后即可添加常用文本」，搜索无结果只给标题。

### 对话框与分享

Snippet 编辑器是 `ModalBottomSheet`；删除确认、重建 Local Cache、片段组编辑、转存 Snippet 保持 `AlertDialog`。分享面板的主按钮常驻可点，校验在点击时通过 `supportingText` 反馈。

## 5. 文案与资源

- 全部用户可见文案放在 `res/values/strings.xml`（当前仅简体中文）；Kotlin 代码里不出现中文字面量。
- 只负责描述展示状态的纯数据类（`core/HistoryState.kt`、`core/SnippetsState.kt`）持有 `@StringRes Int`，由 Compose 侧 `stringResource` 解析；单元测试比较资源 ID。
- 中文标点：界面名称用「」，菜单路径用 ›，省略号用 …；术语保留英文（Sync Folder、Local Cache、Reconcile、Snippet 等）。

## 6. 预览与验证

每个界面在所在文件内提供亮 / 暗 `@Preview`（包在 `FoldclipTheme(dynamicColor = false)` 中），依赖 `debugImplementation(ui-tooling)`。本地没有 Android SDK，界面改动通过 CI 的 `assembleDebug` 产出 APK 做真机检查，不在本地运行 Gradle。
