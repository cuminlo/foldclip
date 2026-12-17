# macOS “AutoFill (Foldclip)” 后台 XPC Helper 进程调研报告

> **调研范围与一手信源说明**：本文档基于 Apple 官方文档、macOS 27.2（Darwin 27.2.0）本地系统文件与只读运行时观测、以及 Foldclip / Maccy / Clipy 真实源码编写。所有运行状态观测时间为 2026-12-17 15:41–15:47（本地时间）。
> - **Foldclip**：本地 worktree `/Users/cumin/Documents/Code/foldclip-main`（`main`，`a5edf3e`）；打包配置来自 `scripts/bundle-macos-app.sh`。
> - **Maccy**（[`p0deje/Maccy`](https://github.com/p0deje/Maccy)，`master` 分支，2026-12-17 拉取；本机已安装 2.8.0）。
> - **Clipy**（[`Clipy/Clipy`](https://github.com/Clipy/Clipy)）：本机已安装的 `1.4.2` tag，以及 `develop` 分支（未发布，2026-12-17 拉取）。
> - **系统文件**：`/System/Library/PrivateFrameworks/SafariPlatformSupport.framework/Versions/A/XPCServices/com.apple.SafariPlatformSupport.Helper.xpc`、`/System/Library/LaunchAgents/com.apple.AutoFillPanel.plist`、`/System/Library/PrivateFrameworks/AutoFillUI.framework/Contents/AutoFillPanelService.app`、`/System/Library/FeatureFlags/Domain/AutoFillUI.plist`、当前 macOS SDK。
> - **Apple 官方文档**：[`NSAutoFillRequiresTextContentTypeForOneTimeCodeOnMac`](https://developer.apple.com/documentation/bundleresources/information-property-list/nsautofillrequirestextcontenttypeforonetimecodeonmac)、[`NSTextContent.contentType`](https://developer.apple.com/documentation/appkit/nstextcontent/contenttype)、[`NSTextContentType.oneTimeCode`](https://developer.apple.com/documentation/appkit/nstextcontenttype/onetimecode)、[`View.textContentType(_:)`](https://developer.apple.com/documentation/swiftui/view/textcontenttype(_:))。
>
> 文中明确区分「已核实事实」「推断（Inference）」与「待本地实验」。

---

## 1. 结论摘要

1. **`AutoFill (Foldclip)` 的真实身份是 `com.apple.SafariPlatformSupport.Helper`**，不是 `com.apple.AutoFillPanelService`（`com.apple.rti-autofill`）。它的可执行文件位于 `/System/Library/PrivateFrameworks/SafariPlatformSupport.framework/Versions/A/XPCServices/com.apple.SafariPlatformSupport.Helper.xpc/Contents/MacOS/com.apple.SafariPlatformSupport.Helper`；本地 `Info.plist` 声明它是 `XPCService`（`JoinExistingSession = true`、`ServiceType = Application`、`NSPrincipalClass = NSViewServiceApplication`），`en.lproj/InfoPlist.strings` 将其显示名本地化为 `AutoFill`，图标配置为钥匙符号 `key.fill`。本机 `launchctl` 的管理关系将它明确归属于宿主 App 的 PID（例如 Foldclip 67274 → helper 81140）。
2. **它由 launchd 按宿主 App 按需启动，不是宿主 App 的子进程**：helper 的 `ppid = 1`；`launchctl dumpstate` 中它作为宿主 App 名下的 XPC ViewService 条目出现。触发条件是宿主 App 内出现**活跃的文本输入上下文（active text-input experience，例如可编辑文本框获得焦点）**。本机观测到 Foldclip 在启动 43 分钟后、日志出现 `TextInputUI` / `CursorUIViewService` 激活后 0.06 秒内拉起 helper；Clipy 在日志出现 `TUINSCursorUIController` / `TUIKeyboardCandidateMultiplexer` 活动后约 0.12 秒拉起 helper。
3. **Maccy 与 Foldclip 正常使用时触发，是因为它们打开剪贴板面板时自动聚焦搜索框**：二者都是 `NSPanel` 内放置 SwiftUI `TextField`，面板显示时自动 `makeKey()` 并把焦点放到搜索框（Foldclip `FloatingPanelView.swift:47,66,104,107,141-147` + `FloatingPanelController.swift:53,59,72,501,515,528-529`；Maccy `ContentView.swift:9,41-42` + `SearchFieldView.swift:23-27` + `FloatingPanel.swift:27,41,92-93`）。因此正常打开面板就构成“活跃文本输入”，系统随即拉起 helper。
4. **“Clipy 不会出现该进程”只对“仅使用菜单”成立，并非绝对事实**：已安装的 Clipy 1.4.2 主剪贴板菜单是原生 `NSMenu`（`MenuManager.swift:138-142`），没有搜索框；但它仍有 Settings 的 SwiftUI `SettingsNumberField`（`SettingsNumberField.swift:3,49`）与片段编辑器的 `NSTextField` / `NSTextView`（`CPYSnippetsEditorWindowController.swift:34,40,425-426`）。**本机实测在 Clipy 1.4.2 存活期间也观察到了活跃 helper（Clipy PID 909 → helper PID 86668，09:16:34 启动）**，且其启动紧跟在 Clipy 日志中的文本输入/候选生成活动之后；最可能是打开 Settings 或片段编辑器时触发（推断）。此外，Clipy `develop` 分支已新增 `AlternativeMenuSearchBar`（SwiftUI `TextField`，放在 `AlternativeMenuPanel` 非激活面板中），一旦发布，其正常菜单搜索行为很可能与 Maccy / Foldclip 相同（推断）。
5. **能否阻止 / 抑制**：
   - **唯一有官方文档的按 App 关闭选项**是 `Info.plist` 的布尔键 **`NSAutoFillRequiresTextContentTypeForOneTimeCodeOnMac`**（macOS 26.0+）。设为 `true` 后，系统大多数文本框不再弹出“一次性验证码（Security Code AutoFill）”AutoFill 菜单，除非该字段显式标注 `oneTimeCode`（AppKit：`NSTextField.contentType = .oneTimeCode`；SwiftUI：`.textContentType(.oneTimeCode)`）。cmux 已经用此键规避终端上的“From Messages”验证码浮层。
   - **该键只被 Apple 文档承诺用于“一次性验证码 AutoFill 菜单”，并未承诺阻止 helper 进程启动，也不涉及密码/信用卡/联系人 AutoFill**。加入该键后 helper 进程是否仍会出现，需要本地实验确认；按“文本输入上下文仍然存在”推断，**helper 进程大概率仍会启动**，只是不显示 OTC 浮层。
   - **没有公开的 AppKit / SwiftUI API、entitlement 或“系统设置 → 按 App 关闭”开关**可以完全阻止 AutoFill 或该 helper 进程。`NSTextField.contentType` / SwiftUI `.textContentType(_:)` 只是语义标注，不是关闭开关；`NSTextView` 没有 `contentType` 属性；SDK 头文件里找不到 AutoFill opt-out API。
   - **不推荐使用 `NSAutoFillHeuristicControllerEnabled = false`**：这是 Chromium / Ghostty / Electron / WezTerm 针对 macOS 26.0–26.1 文本输入延迟的未公开 workaround；Chromium 注释称该 key 在 macOS 26.2 起不再存在，kitty 维护者在 26.2 上实测设 `NO` 也无法阻止 helper 启动。本机 27.2 上 `NSAutoFillHeuristicController` 类仍存在，但该 defaults 不是受支持的 opt-out，也不应依赖。
   - **App Sandbox 不是因素**：Maccy 启用 App Sandbox 且触发，Foldclip 与 Clipy 未启用 Sandbox 也触发。
6. **对 Foldclip 的建议**：把该 helper 视为 macOS 26+ 系统管理的正常按宿主 XPC 服务，不要为它改动搜索框架构或引入未公开 defaults。若产品上希望避免验证码 AutoFill 浮层干扰剪贴板搜索/片段编辑，可在 `scripts/bundle-macos-app.sh` 生成的 `Info.plist` 中加入 `NSAutoFillRequiresTextContentTypeForOneTimeCodeOnMac = true`（仅配置改动，本次调研不修改源码），并做本地实验确认 helper 进程是否仍存留；同时可对确实需要验证码填充的字段单独 `.textContentType(.oneTimeCode)`。在保留可编辑文本框的前提下，没有受支持的方法能完全禁止该 helper。

---

## 2. 进程身份：`AutoFill (Foldclip)` 到底是谁

本机存在两套名字相近但职责不同的系统 AutoFill 组件，必须先区分：

| 维度 | `com.apple.SafariPlatformSupport.Helper`（本文目标） | `AutoFillPanelService` |
| :--- | :--- | :--- |
| 可执行文件 | `/System/Library/PrivateFrameworks/SafariPlatformSupport.framework/Versions/A/XPCServices/com.apple.SafariPlatformSupport.Helper.xpc/Contents/MacOS/com.apple.SafariPlatformSupport.Helper` | `/System/Library/PrivateFrameworks/AutoFillUI.framework/Contents/AutoFillPanelService.app/Contents/MacOS/AutoFillPanelService` |
| Bundle identifier | `com.apple.SafariPlatformSupport.Helper` | `com.apple.AutoFillPanelService` |
| 显示名 | `Resources/en.lproj/InfoPlist.strings` 中 `CFBundleDisplayName = AutoFill`；`CFBundleIcons` 使用 `key.fill` 符号 | Bundle 名 `AutoFillPanelService`；`InfoPlist.loctable` 无 `AutoFill` 显示名，资源为信用卡等图标 |
| 启动方式 | 由宿主 App 按需连接的 XPC Service / ViewService；`XPCService.JoinExistingSession = true`、`RunLoopType = _NSApplicationMain`、`ServiceType = Application`、`NSPrincipalClass = NSViewServiceApplication`；`ppid = 1` | LaunchAgent `/System/Library/LaunchAgents/com.apple.AutoFillPanel.plist`（`Label = com.apple.AutoFillPanel`、`ProcessType = Interactive`、`EnablePressuredExit = true`），提供 Mach service `com.apple.rti-autofill` |
| 角色 | 面向宿主 App 的 AutoFill / 验证码 / 密码填充 ViewService；二进制链接 `PasswordManagerUI`、`AuthenticationServices`、`SafariCore`、`SafariShared`、`ViewBridge`、`AppKit`，包含 `SPSystemAutoFillServiceViewController`、`OneTimeCodeAutoFillCellView`、`SFAppAutoFillOneTimeCodeProvider`、`SFAutoFillOneTimeCode`、`com.apple.AuthenticationServices.AutoFill` 等符号/字符串 | RTI（Remote Text Input）输入系统 AutoFill 弹层服务（密码 / 信用卡 / 联系人等） |
| 本机观测 | 活跃，按宿主 App 映射为 `AutoFill (<HostApp>)` | 基线 `launchctl` 中 `com.apple.AutoFillPanel` 处于未运行状态；未观察为 `AutoFill (Foldclip)` |

补充系统证据：

- `com.apple.SafariPlatformSupport.Helper` 的 `Info.plist` 还包含 `CFBundleVersion = 22625.2.8.11.9`、`LSMinimumSystemVersion = 27.2`、`DTSDKName = macosx27.2.internal`、`ViewService.WantsMasquerade = false`。
- `/System/Library/FeatureFlags/Domain/AutoFillUI.plist` 中 `afui_detection_macos`、`afui_panel_ui_macos`、`afui_cc_in_apps`、`afui_handles_multiple_rti_sessions` 等开关为启用状态，表明这是系统级 AutoFill UI 能力，而不是 Foldclip 的私有组件。
- “Activity Monitor 显示 `AutoFill (<宿主 App>)`”的对应关系通过以下三点印证：① 该 XPC 的本地化显示名为 `AutoFill`；② 图标为系统钥匙 `key.fill`；③ `launchctl print pid/<宿主 PID>` 与 `launchctl dumpstate` 中该 helper 作为宿主 App 名下的 `com.apple.SafariPlatformSupport.Helper` 服务存在，且 helper 进程拥有自己的 PID。高置信度结论：用户看到的 `AutoFill (Foldclip)` 就是它。

### 2.1 本机 `launchd` 映射实测（只读）

观测时间 2026-12-17 15:41–15:47。`ps` 中所有这些 helper 的 `ppid` 均为 `1`，不是宿主 App 的子进程。

| 宿主 App | 宿主 PID | Helper PID | Helper 启动时间/相对宿主启动 | 备注 |
| :--- | ---: | ---: | :--- | :--- |
| Foldclip（`/Users/cumin/Documents/Code/foldclip/apps/macos/dist/Foldclip.app`） | 67274 | 81140 | 14:32:48 宿主启动；15:15:15 启动 helper（约 43 分钟后） | 懒启动；启动前日志出现 `TextInputUI` / `CursorUIViewService` 激活 |
| Clipy（`/Applications/Clipy.app` 1.4.2） | 909 | 86668 | 12-15 16:52:29 宿主启动；12-17 09:16:34 启动 helper | 宿主一直存活；09:16:34 日志出现文本输入/候选生成活动 |
| Maccy（`/Applications/Maccy.app` 2.8.0） | 15571 | 15681 | 宿主启动约 7 秒后启动 helper | 正常使用即触发 |
| Google Chrome | 64669 | 64908 | 宿主启动约 14 秒后启动 | 非本文重点，佐证机制普遍性 |
| iTerm2 | 1388 | 1396 | 宿主启动约 2 秒后启动 | 终端实现 `NSTextInputClient`，同类现象 |
| WeChat | 3237 | 3302 | 宿主启动约 11 秒后启动 | 系统通用行为 |
| Telegram | 76285 | 76461 | 宿主启动约 5 秒后启动 | 系统通用行为 |
| Snow Shot | 80874 | 84040 | 宿主启动约 24 分钟后启动 | 懒启动 |

`launchctl print pid/67274` 的关键输出（节选）：

```text
originator = /Users/cumin/Documents/Code/foldclip/apps/macos/dist/Foldclip.app
creator = FoldclipApp[67274]
services = {
    81140 - com.apple.SafariPlatformSupport.Helper
    0 (pe) com.apple.SetStoreUpdateService
}
```

helper 自己的服务条目（`launchctl dumpstate` 中 `pid/81140` / 宿主服务表）包含 `state = running`、`type = XPCService`、`bundle id = com.apple.SafariPlatformSupport.Helper`、`spawn type = app (1)`、`spawn role = ui (2)`、`active count = 2`。其它宿主同理（例如 Clipy 909 下为 `86668 - com.apple.SafariPlatformSupport.Helper`）。

---

## 3. 触发机制：何时启动、何时出现

### 3.1 Apple 官方描述的一手行为

Apple 文档 `NSAutoFillRequiresTextContentTypeForOneTimeCodeOnMac`（macOS 26.0+）对“所有 App 的 Security Code AutoFill”说明如下（摘要，原文链接见文末）：

- macOS 26 起，**所有支持键入文本的 macOS App** 默认启用来自 Messages / Mail 的一次性验证码 Security Code AutoFill。
- 弹出条件：Messages/Mail 检测到一次性验证码；**存在活跃的文本输入体验（例如某个文本框获得焦点）**；距离检测到验证码不足三分钟。
- 此时光标旁可能出现 AutoFill 菜单；用户可接受填充，也可标记已读或按 ESC 阻止再次出现。
- 少数 App 因兼容性不执行 Security Code AutoFill。
- 将该 Info.plist 键设为 `true` 时，系统在大多数文本框不显示一次性验证码 AutoFill 菜单；App 仍可通过给特定字段标注 `oneTimeCode` 内容类型（AppKit `NSTextField.contentType = .oneTimeCode`，SwiftUI `.textContentType(.oneTimeCode)`）保留该字段的 AutoFill。若该键为 `false`，则所有文本框都接收验证码 AutoFill。

这段官方文档直接印证了“**文本输入体验活跃**”是系统 AutoFill 介入的前提，也解释了为什么没有文本输入的纯菜单流程通常不会触发，而带搜索框的面板打开即触发。

### 3.2 本机日志中的启动时序（只读 `log show` 摘录）

**Foldclip**（宿主 67274，helper 81140）：

- `15:15:15.824` FoldclipApp：`Session activated`。
- `15:15:15.900` 连接 `com.apple.TextInputUI.xpc.CursorUIViewService`。
- `15:15:15.958` `-[TUINSCursorUIController activate:]_block_invoke: Create CursorUIViewService: TUINSRemoteViewController`。
- `15:15:15.986` helper PID 81140 首条日志（AppSandbox 初始化）。
- 宿主 14:32:48 启动后的 43 分钟内没有 helper；直到文本输入/光标 UI 服务被激活才出现。

**Clipy**（宿主 909，helper 86668）：

- `09:16:31.235` FrontBoard 菜单栏状态项 `NSMenuBarNavigationSceneExtension` action（打开了菜单栏界面）。
- `09:16:31.288` AppKit 警告：`-[NSWindow makeKeyWindow] ... returned NO from -[NSWindow canBecomeKeyWindow]`。
- `09:16:34.111` `-[TUINSCursorUIController scheduleUpdateCursorLocation]`。
- `09:16:34.127` `-[TUIKeyboardCandidateMultiplexer installGeneratorForSource:installContext:]_block_invoke: Multiplexer is installing generator for source: 1`。
- `09:16:34.249` helper PID 86668 首条日志（AppSandbox 初始化）。

**解读与边界**：两段日志都显示 helper 紧跟在宿主 App 的文本输入/光标/候选生成基础设施活动之后启动；结合 Apple 文档，可高置信度推断“宿主建立活跃文本输入上下文”是触发点。Clipy 的具体触发动作没有直接日志（只看到文本输入活动），因此“打开了 Settings 或片段编辑器”属于**推断**而非已核实事实（见第 6 节待做实验）。

### 3.3 Helper 生命周期与“不是子进程”

- helper 是 `XPCService` / ViewService，由 `launchd` 托管（`ppid = 1`），因此不能用“枚举宿主 App 子进程”来发现或终止它。
- 本机观测中，helper 在宿主 App 存活期间持续存在：Clipy 的 helper 自 09:16:34 启动后，到 15:41 仍在运行；Foldclip 的 helper 自 15:15:15 启动后同样仍在运行。是否在宿主退出后立即被 launchd 回收，本次未做退出计时实验；外部案例 kitty #9299 报告 macOS 26.2 上曾出现 kitty 退出后 helper 残留，说明该进程的生命周期由系统 ViewService/launchd 管理，不应假设它一定与宿主同生共死。
- 外部佐证：GitHub issue `kovidgoyal/kitty#9299` 中，维护者指出 kitty 并不启动该进程、helper 由 launchd 启动且不是 kitty 的子进程；其截图显示 Activity Monitor 出现 `AutoFill (kitty)`、`AutoFill (Raycast)`、`AutoFill (Google Chrome)`，内存占用约 11–16 MB、3 threads，带钥匙图标。另有维护者测试在 macOS 26.2 上设置 `NSAutoFillHeuristicControllerEnabled = NO` 并不能阻止该 helper 启动，删除 `Edit` 菜单里的 AutoFill 菜单项也不能阻止。

---

## 4. Maccy / Clipy / Foldclip 源码对比

### 4.1 对比总表

| 维度 | Foldclip | Maccy | Clipy（本机已安装 1.4.2） | Clipy `develop`（未发布） |
| :--- | :--- | :--- | :--- | :--- |
| 版本/来源 | `main` `a5edf3e`；dist app 0.1.0 | 本机 2.8.0；`master` 源码 | 本机 1.4.2；tag `1.4.2` 源码 | `develop` 分支源码 |
| 主界面容器 | `FloatingPanel: NSPanel`，`.nonactivatingPanel + .fullSizeContentView`，`level = .floating`，`canBecomeKey = true`，显示时 `orderFrontRegardless()` / `makeKey()` | `FloatingPanel: NSPanel`，`.nonactivatingPanel + .resizable + .closable + .fullSizeContentView`，`level = .statusBar`，显示时 `orderFrontRegardless()` + `makeKey()` | 原生 `NSMenu`：`menu?.popUpHighlightingFirstItem(positioning: nil, at: NSEvent.mouseLocation, in: nil)` / `popUp(positioning:at:in:)` | `AlternativeMenuPanel: NSPanel`，`.borderless + .nonactivatingPanel`，`level = .popUpMenu`，`makeKeyAndOrderFront(nil)` |
| 主流程搜索框 | SwiftUI `TextField` + `.textFieldStyle(.plain)` + `.focused($searchFocused)`；视图 `onAppear` 调 `focusSearchField()` | SwiftUI `TextField` + `.disableAutocorrection(true)` + `.textFieldStyle(.plain)`；`ContentView.onAppear { searchFocused = true }` | **主菜单无搜索框** | `AlternativeMenuSearchBar` 内 SwiftUI `TextField(.search, text:)` + `.focused($isFocused)` |
| 正常打开即聚焦文本框？ | 是（自动聚焦搜索框） | 是（自动聚焦搜索框） | 否（原生菜单，无搜索输入；除非打开 Settings / 片段编辑器） | 是（菜单搜索栏，推断会随菜单打开/聚焦） |
| 其它文本输入 | 片段标题 `TextField`（`FloatingPanelView.swift:336`）、Settings/偏好设置多处 `TextField` | Settings、条目编辑器等 SwiftUI `TextField` | Settings 的 SwiftUI `SettingsNumberField`（`TextField`）；片段编辑器 `NSTextField` + `CPYPlaceHolderTextView`（`NSTextView`） | 同左，另加菜单搜索框 |
| AutoFill / textContentType 相关代码 | 未发现 | 未发现 | 未发现 | 未发现 |
| Info.plist AutoFill 键 | 无（`scripts/bundle-macos-app.sh:152-187` 未写该键） | 无 | 无 | 未核查（不改变结论） |
| App Sandbox | 未启用（ad-hoc 签名无 entitlements） | 启用（`Maccy.entitlements`：`app-sandbox = true`） | 未启用（entitlements 仅含 `application-identifier`、`disable-library-validation` 等） | — |
| 本机是否有活跃 helper | 有：81140 | 有：15681 | **有：86668**（与“Clipy 不出现”的传闻相反） | 未运行 |

### 4.2 Foldclip 源码细节

- 搜索框焦点：`apps/macos/Sources/FoldclipCoreBridge/FloatingPanelView.swift`
  - `:47` `@FocusState private var searchFocused: Bool`
  - `:66-67` `.onAppear { focusSearchField() }`
  - `:104` `private func focusSearchField()`；`:107` `controller.setSearchFocused(true)`
  - `:141` `TextField("", text: $draft.searchText, ...)`
  - `:147` `.textFieldStyle(.plain)`；随后 `.focused($searchFocused)`
  - `:336` 片段标题编辑 `TextField("片段标题", text: $draft.saveTitle)`
- 面板：`apps/macos/Sources/FoldclipCoreBridge/FloatingPanelController.swift`
  - `:53` `styleMask: [.nonactivatingPanel, .fullSizeContentView]`
  - `:59` `level = .floating`；`:72-73` `canBecomeKey = true` / `canBecomeMain = false`
  - `:501` `public func show(mode: PanelMode = .history)`；`:515` / `:528-529` 显示并 `makeKey()`
  - `:779` `func setSearchFocused(_ focused: Bool)`
- 打包 Info.plist：`scripts/bundle-macos-app.sh:152-187` 内联生成 `Info.plist`（`LSUIElement = true`、`LSMinimumSystemVersion = 14.0` 等，**没有 AutoFill 相关键**）；`:196-202` 执行代码签名（默认 ad-hoc `codesign --force --deep --sign -`，设置 `CODESIGN_IDENTITY` 时改用该证书）。

### 4.3 Maccy 源码细节

- `Maccy/Views/SearchFieldView.swift:23-27`：SwiftUI `TextField(placeholder, text: $query)`，`.disableAutocorrection(true)`、`.textFieldStyle(.plain)`、`.onSubmit`。
- `Maccy/Views/ContentView.swift:9` `@FocusState private var searchFocused: Bool`；`:41-42` `.onAppear { searchFocused = true }`。
- `Maccy/FloatingPanel.swift:6,27,41,92-93`：`NSPanel` 子类，`.nonactivatingPanel`，`level = .statusBar`，`orderFrontRegardless()` 后 `makeKey()`。
- `Maccy/Info.plist`：`LSUIElement = true`，无 AutoFill 键；`Maccy/Maccy.entitlements`：`app-sandbox = true`、`files.user-selected.read-only = true`。全仓库未发现 AutoFill / `textContentType` 相关代码。

### 4.4 Clipy 1.4.2 与 develop 细节

**已安装的 1.4.2**：

- `Clipy/Sources/Managers/MenuManager.swift:107` `func popUpMenu`；`:138` `private func popUp(_ menu: NSMenu?)`；`:140` `menu?.popUpHighlightingFirstItem(positioning: nil, at: NSEvent.mouseLocation, in: nil)`；`:142` `menu?.popUp(positioning: nil, at: NSEvent.mouseLocation, in: nil)`。**剪贴板主菜单使用原生 `NSMenu`，没有任何搜索框输入控件**。
- `Clipy/Sources/Settings/Components/SettingsNumberField.swift:3` `struct SettingsNumberField: View`；`:49` `TextField(`。Settings 窗口由 `AppDelegate.swift:75` `showSettingsWindow()` 打开，`:76` `NSApp.activate(ignoringOtherApps: true)`、`:78` `orderFrontRegardless()`。
- `Clipy/Sources/Snippets/CPYSnippetsEditorWindowController.swift:34` `folderTitleTextField: NSTextField!`；`:40` `textView: CPYPlaceHolderTextView!`；`:425-426` `NSTextViewDelegate`。片段编辑器包含 AppKit 文本输入。
- 已安装二进制中不存在 `AlternativeMenuSearchBar`（该组件仅存在于更新的 `develop` 源码树）。

**Clipy `develop`（未发布）**：

- `Clipy/Sources/Menus/Components/AlternativeMenuSearchBar.swift:10` `struct AlternativeMenuSearchBar: View`；`:39` `TextField(.search, text: $state.text, prompt: nil)`；`:41` `.autocorrectionDisabled()`；`:42` `.focused($isFocused)`；`:70` `.onChange(of: state.focusRequest, initial: true)`。
- `Clipy/Sources/Menus/AlternaiveSearchMenu.swift:16,130,144`：把 `AlternativeMenuSearchBar` 集成进新的搜索菜单。
- `Packages/AlternativeMenu/Sources/AlternativeMenu/Internal/AlternativeMenuPanel.swift:13,72,78-79,85,116`：`final class AlternativeMenuPanel: NSPanel`，`.borderless + .nonactivatingPanel`，`level = .popUpMenu`，`hidesOnDeactivate = false`，`makeKeyAndOrderFront(nil)`。
- 因此，**如果以 develop 分支的搜索菜单运行，Clipy 与 Foldclip / Maccy 的主流程差异就消失了**；按本报告机制推断，它也会在正常打开搜索菜单时拉起 `AutoFill (Clipy)` helper。该推断未在本地实测（develop 未安装）。

### 4.5 为什么“Clipy 不出现、Maccy/Foldclip 出现”的差异不是框架或权限

- **不是 SwiftUI vs AppKit**：Maccy、Foldclip 的搜索框都是 SwiftUI `TextField`（底层由 AppKit 文本系统支撑），Clipy 1.4.2 的 Settings 字段同样是 SwiftUI `TextField`，片段编辑器则是 AppKit `NSTextField/NSTextView`；本机在 Clipy 1.4.2 上也观察到了 helper。把 Foldclip 搜索框改成 AppKit `NSSearchField`/`NSTextField` 不太可能阻止 helper（推断，见待做实验）。
- **不是 App Sandbox / entitlement**：Maccy 受沙盒且触发；Foldclip 与 Clipy 未沙盒且触发。
- **不是 Info.plist AutoFill 键**：三者均未配置 AutoFill 键。
- **真正差异在日常交互是否产生活跃文本框**：Maccy / Foldclip 打开面板即自动聚焦搜索框；Clipy 1.4.2 剪贴板菜单只有原生 `NSMenu` 菜单项，不产生文本输入上下文，所以“只用剪贴板菜单”时看不到 helper；一旦使用带文本框的 Settings / 片段编辑器，helper 同样出现（本机已观测到活跃 helper，具体触发窗口为推断）。

---

## 5. 能否阻止或抑制？

| 方案 | 类型 | 对 AutoFill UI 的效果 | 对 `AutoFill (<App>)` helper 进程的效果 | 结论 |
| :--- | :--- | :--- | :--- | :--- |
| Info.plist `NSAutoFillRequiresTextContentTypeForOneTimeCodeOnMac = true` | **Apple 文档化公开键**（macOS 26.0+） | 大多数文本框中不显示一次性验证码（Messages / Mail）AutoFill 菜单；显式标注 `oneTimeCode` 的字段仍可接收 | Apple 文档未说明会阻止 helper 进程；**待实验验证**（推断：只要仍有活跃文本输入，helper 仍会启动） | 推荐作为可选的 OTC 浮层抑制配置；不能宣称消除 helper |
| `NSTextField.contentType = .oneTimeCode` / SwiftUI `.textContentType(.oneTimeCode)` | 公开 API（`NSTextContentType`，macOS 11+） | 单个字段的语义标注；在 key 为 `true` 时用于保留该字段的 OTC AutoFill | 无关闭作用 | 仅用于“精确 opt-in”，不是 opt-out |
| 不设置 `contentType` / `.textContentType`（nil） | 默认行为 | macOS 26+ 所有 App 默认启用 OTC AutoFill（Apple 文档）；**不是关闭** | 无关闭作用 | 不能替代 Info.plist 键 |
| `UserDefaults` 设置 `NSAutoFillHeuristicControllerEnabled = NO` | **未公开 workaround** | 仅针对 macOS 26.0–26.1 的 heuristic AutoFill / IME IPC 延迟；Ghostty 报告手动 Edit → AutoFill 仍可用 | kitty 维护者在 26.2 实测**不能阻止** helper；Chromium 注释称 26.2 起该 key 已不存在 | 不推荐，不稳定且不解决 helper |
| 删除/改写 `Edit` 菜单中的 AutoFill 项 | 未公开/UI 层 | 可能移除菜单入口 | kitty 维护者实测**不能阻止** helper 启动 | 无效 |
| 手动 kill helper 进程 | 系统进程 | 无 | helper 由 launchd 管理、非宿主子进程；宿主保持文本输入时可能被重新拉起（推断） | 不可持续，勿用 |
| 系统设置中的全局 / 按 App 开关 | 系统 UI | 系统级 Passwords 设置存在 `AutoFill & Passwords` 分区（`Passwords.app/Contents/Resources/Localizable.loctable`）；Apple 文档提到少数 App 因兼容性被系统排除 | 未发现按 App 关闭的公开开关；emacs-devel 邮件列表（二手）称该 key 只从 App 自身 Info.plist 读取、没有 `defaults(1)` 覆盖、没有 per-app System Settings 开关 | 无法按 Foldclip 需求配置；不依赖 |
| Entitlement（如 `com.apple.developer.authentication-services.autofill-credential-provider`） | 凭证提供方扩展能力 | 用于让 App 作为 AutoFill 凭证提供者（向外提供密码/验证码），不是接收方关闭 AutoFill | 无关闭作用 | 不能用于 opt-out |
| App Sandbox 开关 | 安全沙盒 | 无 | 无（Maccy 沙盒内也触发） | 无关 |
| 把 SwiftUI `TextField` 换成 AppKit `NSTextField` / `NSSearchField` / `NSTextView` | UI 实现调整 | 只要文本输入活跃，系统 AutoFill 仍适用；终端实现 `NSTextInputClient` 同样被投递验证码 AutoFill（cmux #7273） | 未发现 API 差异会导致 helper 不启动；本机 Clipy 的 AppKit 文本控件也伴随 helper 运行 | 高概率无效（推断，待实验） |
| 完全移除/禁用可编辑文本输入 | 产品行为 | 没有活跃文本输入，系统 AutoFill 不显示 | 可能避免 helper（这是 Clipy 纯菜单模式不触发的机制） | 对剪贴板搜索经理不可接受；若硬性要求零 helper 则只剩此路径或等待 Apple 变化 |
| 向 Apple 提交 Feedback | 系统反馈 | 可请求按 App 彻底 opt-out 或仅在敏感字段激活 | 依 Apple 决策 | 系统级唯一长期解决途径 |

### 5.1 关于 `NSAutoFillHeuristicControllerEnabled` 的语境（避免误用）

- Chromium 的 `content/app/mac_init.mm` 曾在 macOS 26.0 / 26.1 注册默认值 `NSAutoFillHeuristicControllerEnabled = NO`，注释说明这是为了规避 `NSAutoFillHeuristicController` 引发的大量同步 IME IPC / 性能问题，并注明 **macOS 26.2 起该 key 已不存在**（crbug 452372350）。
- Ghostty PR #8625 对 macOS 26 使用同一 `registerDefaults`；其说明称手动 `Edit → AutoFill` 仍可用，禁用的是 heuristic AutoFill（例如短信验证码建议）。Electron / WezTerm 也有同类 workaround。
- kitty #9299 中维护者在 26.2 上验证该 defaults **不阻止** `AutoFill (kitty)` helper 启动。
- 本机 macOS 27.2 通过 Swift `NSClassFromString("NSAutoFillHeuristicController")` 仍能查到该类，但这不代表对应的 UserDefaults key 仍受支持或能阻止 helper。
- **结论**：它不是关闭 `AutoFill (<App>)` XPC helper 的开关，也不应作为 Foldclip 的正式配置。

### 5.2 系统文件中的相关证据

- `NSTextField` / `NSTextView`：SDK `AppKit.framework/Headers/NSTextContent.h:62` 声明 `@property (nullable, copy) NSTextContentType contentType API_AVAILABLE(macos(11.0));`；`NSTextView.h` 中没有 `contentType` 或 AutoFill 相关属性；在 AppKit 头文件与 SwiftUI `.swiftinterface` 中检索 `AutoFill` 没有发现任何公开 opt-out 声明。
- SwiftUI：`SwiftUI.swiftinterface:25546-25547` 声明 `public func textContentType(_ textContentType: AppKit.NSTextContentType?) -> some SwiftUICore.View`，实现仅写入 environment（`environment(\.textContentType, textContentType?.rawValue)`）；`:25554` 有内部 `var textContentType: String?`；没有“关闭 AutoFill”修饰符。
- Apple 文档化的 Info.plist 索引中，与 AutoFill 相关的另一个键 `ProvidesTextToInsert` 是让凭证提供方 App 在系统 AutoFill 上下文菜单中提供条目，属于“提供方能力”，不是宿主 App 的关闭开关。

---

## 6. 对 Foldclip 的影响与建议

1. **这不是 Foldclip 的缺陷或后台泄漏**：只要 Foldclip 的面板搜索框（或其他可编辑文本框）获得焦点，macOS 27.2 就会为宿主进程建立 `com.apple.SafariPlatformSupport.Helper` XPC ViewService；它由 launchd 管理、非 Foldclip 子进程，未发现 Foldclip 代码主动连接或调用它。
2. **保留当前 SwiftUI 搜索框与面板设计**：改为 AppKit 文本控件缺乏任何“可阻止 helper”的公开依据，且会破坏现有搜索体验；不应仅为消除 Activity Monitor 中的系统 helper 而重构 UI。
3. **可选：仅抑制验证码 AutoFill 浮层**：若希望 Foldclip 搜索框/片段编辑器不弹出“From Messages”类一次性验证码 AutoFill 菜单，可在 `scripts/bundle-macos-app.sh:152-187` 生成的 `Info.plist` 中增加：
   ```xml
   <key>NSAutoFillRequiresTextContentTypeForOneTimeCodeOnMac</key>
   <true/>
   ```
   这属于打包配置改动；本次调研未修改任何源码或现有文档。若未来某个字段确实需要验证码自动填充，再对该字段显式设置 `.textContentType(.oneTimeCode)`（SwiftUI）或 `contentType = .oneTimeCode`（AppKit `NSTextField`）。注意：**该键不保证让 helper 进程从 Activity Monitor 消失**，预期 helper 仍会因文本输入活跃而启动。
4. **不要做的事**：不要写入 `NSAutoFillHeuristicControllerEnabled` 等未公开 defaults，不要尝试用 entitlement 或沙盒开关规避，不要 kill 系统 helper 作为产品行为。
5. **如果“绝不能出现 helper 进程”是硬性需求**：在保留文本输入的 macOS 26+ App 上目前没有受支持的实现方式；只能移除/避免活跃可编辑文本输入，或向 Apple 反馈等待系统级 opt-out 能力。

---

## 7. 置信度、局限与待做本地实验

### 7.1 已核实事实（高置信度）

- `AutoFill (Foldclip)` 对应 `com.apple.SafariPlatformSupport.Helper`：依据本地 `Info.plist`、`en.lproj/InfoPlist.strings`（`CFBundleDisplayName = AutoFill`）、`key.fill` 图标，以及 `launchctl` 中 Foldclip PID 67274 名下 helper PID 81140 的映射。
- 本机 Clipy 1.4.2 同样存在活跃 helper（PID 86668），启动时间 09:16:34，紧随 Clipy 日志中的 TextInput/候选生成活动；helper `ppid = 1`，由 launchd 托管。
- Foldclip / Maccy / Clipy 源码中的搜索框/菜单/面板实现与行号均来自实际源码；三者均未配置 AutoFill Info.plist 键、均未发现 AutoFill / textContentType 代码。
- Apple 官方文档对 `NSAutoFillRequiresTextContentTypeForOneTimeCodeOnMac` 的语义、macOS 26.0+ 可用性、`oneTimeCode` 标注方式的描述。
- SDK 中无公开 AutoFill opt-out API；`NSTextView` 无 `contentType`；SwiftUI `textContentType(_:)` 仅设置 environment。
- Chromium / Ghostty / kitty 报告中关于 `NSAutoFillHeuristicControllerEnabled` 的适用边界与失效验证（二手代码/issue 作为一手线索，但非本机实测）。

### 7.2 推断（需实验验证）

- Clipy 1.4.2 在 09:16:34 的 helper 启动最可能是打开 Settings（SwiftUI `SettingsNumberField`）或片段编辑器（`NSTextField`/`NSTextView`）导致；日志只显示文本输入服务活动，未记录具体窗口。
- 添加 `NSAutoFillRequiresTextContentTypeForOneTimeCodeOnMac = true` 后，helper 进程仍会因活跃文本输入而启动，只是 OTC 浮层不再出现。
- 将搜索框替换为 AppKit `NSTextField` / `NSSearchField` 不能阻止 helper。
- Clipy `develop` 的 `AlternativeMenuSearchBar` 在正常打开搜索菜单时会触发 helper（与 Maccy / Foldclip 相同）。
- 宿主 App 退出后 launchd 回收 helper 的准确时序；本机未做退出观测，且 kitty #9299 报告过 26.2 上残留案例。

### 7.3 待做本地实验（不扰动用户正在运行的 App，使用独立副本/最小样例）

1. **复现 Clipy 触发点**：启动已安装 Clipy 1.4.2，用 `launchctl print pid/$(pgrep -x Clipy)` 确认无 helper；只点击菜单栏图标并浏览菜单，确认是否仍无 helper；再打开 Settings 与片段编辑器，分别检查 `launchctl print pid/<Clipy PID> | grep -A2 SafariPlatformSupport` 与 `ps -axo pid,ppid,comm | grep SafariPlatformSupport`。同步用 `log stream` 观察 `TUINSCursorUIController` / `TUIKeyboardCandidateMultiplexer`。
2. **验证 Info.plist 键对 helper 进程的影响**：
   - 将 `/Users/cumin/Documents/Code/foldclip/apps/macos/dist/Foldclip.app` 复制到 `/tmp/FoldclipAutoFillTest.app`；
   - 用 `/usr/libexec/PlistBuddy -c 'Add :NSAutoFillRequiresTextContentTypeForOneTimeCodeOnMac bool true' /tmp/FoldclipAutoFillTest.app/Contents/Info.plist` 写入 key；
   - 重新 ad-hoc 签名（`codesign --force --deep --sign - /tmp/FoldclipAutoFillTest.app`）；
   - 用独立 bundle id 或临时 profile 启动该测试副本，打开面板聚焦搜索框，检查 `launchctl print pid/<test-pid>` 是否仍出现 `com.apple.SafariPlatformSupport.Helper`，并在 Activity Monitor 中观察 `AutoFill (Foldclip)` 是否仍在；此实验同时验证进程是否受 key 影响（预期仍出现，推断）。
3. **验证标记字段 opt-in**：在测试副本中对某个 TextField 加 `.textContentType(.oneTimeCode)`，配合 key = true，用真实 Messages/Mail 一次性验证码（或符合 Apple 条件的测试）确认只有该字段出现 AutoFill 菜单。
4. **对比 UI 框架**：构建两个最小 LSUIElement 测试 App，分别在打开窗口时聚焦 SwiftUI `TextField` 与 AppKit `NSTextField` / `NSSearchField` / `NSTextView`，观察 helper 是否都启动，以检验“换 AppKit 控件即可避免”的假设（预期都启动）。
5. **退出与残留观测**：分别退出宿主 App，记录 helper PID 退出时间（秒级），确认是否仍由 launchd 回收，排查 kitty #9299 所述的残留问题。
6. **验证 Clipy develop**：构建 `develop` 并打开搜索菜单，观察 helper 是否启动，验证 4.4 节的推断。

---

## 8. 一手信源与引用

### Apple 官方文档 / SDK

- Info.plist 文档：[`NSAutoFillRequiresTextContentTypeForOneTimeCodeOnMac`](https://developer.apple.com/documentation/bundleresources/information-property-list/nsautofillrequirestextcontenttypeforonetimecodeonmac)（macOS 26.0+；摘要与讨论见第 3.1 节）。
- AppKit：[`NSTextContent.contentType`](https://developer.apple.com/documentation/appkit/nstextcontent/contenttype)、[`NSTextContentType.oneTimeCode`](https://developer.apple.com/documentation/appkit/nstextcontenttype/onetimecode)。
- SwiftUI：[`View.textContentType(_:)`](https://developer.apple.com/documentation/swiftui/view/textcontenttype(_:))。
- 本地 SDK：`/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk/System/Library/Frameworks/AppKit.framework/Headers/NSTextContent.h:62`；`.../NSTextView.h`（无 `contentType` / AutoFill 声明）；`.../SwiftUI.framework/Versions/A/Modules/SwiftUI.swiftmodule/arm64e-apple-macos.swiftinterface:25546-25547,25554`。

### 本地 macOS 系统文件与运行时

- `/System/Library/PrivateFrameworks/SafariPlatformSupport.framework/Versions/A/XPCServices/com.apple.SafariPlatformSupport.Helper.xpc/Contents/Info.plist`
- 同 bundle `Contents/Resources/en.lproj/InfoPlist.strings`（`CFBundleDisplayName = AutoFill`）
- 同 bundle 可执行文件及字符串/链接库检查（`PasswordManagerUI`、`AuthenticationServices`、`SPSystemAutoFillServiceViewController`、`OneTimeCodeAutoFillCellView` 等）
- `/System/Library/LaunchAgents/com.apple.AutoFillPanel.plist`；`/System/Library/PrivateFrameworks/AutoFillUI.framework/Contents/AutoFillPanelService.app/Contents/Info.plist`
- `/System/Library/FeatureFlags/Domain/AutoFillUI.plist`
- `/System/Applications/Passwords.app/Contents/Resources/Localizable.loctable`（存在 `AutoFill & Passwords` 标签）
- 只读运行时证据（2026-12-17）：`launchctl dumpstate`、`launchctl print pid/67274`（Foldclip）、`pid/909`（Clipy）、`pid/15571`（Maccy）、`ps -axo pid,ppid,lstart,comm`、`log show --start ... --predicate 'process == "FoldclipApp" OR process == "Clipy"'`。日志摘录见第 3.2 节。

### 源码

- **Foldclip**（本地 `/Users/cumin/Documents/Code/foldclip-main`，`main` `a5edf3e`）：
  - `apps/macos/Sources/FoldclipCoreBridge/FloatingPanelView.swift:47,66-67,104,107,141,147,336`
  - `apps/macos/Sources/FoldclipCoreBridge/FloatingPanelController.swift:53,59,72-73,501,515,528-529,779`
  - `scripts/bundle-macos-app.sh:152-187,190`
- **Maccy**（[`p0deje/Maccy`](https://github.com/p0deje/Maccy)，`master`）：
  - [`Maccy/Views/SearchFieldView.swift#L23-L27`](https://github.com/p0deje/Maccy/blob/master/Maccy/Views/SearchFieldView.swift#L23-L27)
  - [`Maccy/Views/ContentView.swift#L9-L42`](https://github.com/p0deje/Maccy/blob/master/Maccy/Views/ContentView.swift#L9-L42)
  - [`Maccy/FloatingPanel.swift#L6-L93`](https://github.com/p0deje/Maccy/blob/master/Maccy/FloatingPanel.swift#L6-L93)
  - [`Maccy/Info.plist`](https://github.com/p0deje/Maccy/blob/master/Maccy/Info.plist)、[`Maccy/Maccy.entitlements`](https://github.com/p0deje/Maccy/blob/master/Maccy/Maccy.entitlements)
- **Clipy 1.4.2**（[`Clipy/Clipy`](https://github.com/Clipy/Clipy)，tag `1.4.2`）：
  - [`Clipy/Sources/Managers/MenuManager.swift#L107-L142`](https://github.com/Clipy/Clipy/blob/1.4.2/Clipy/Sources/Managers/MenuManager.swift#L107-L142)
  - [`Clipy/Sources/Settings/Components/SettingsNumberField.swift#L3-L49`](https://github.com/Clipy/Clipy/blob/1.4.2/Clipy/Sources/Settings/Components/SettingsNumberField.swift#L3-L49)
  - [`Clipy/Sources/AppDelegate.swift#L75-L78`](https://github.com/Clipy/Clipy/blob/1.4.2/Clipy/Sources/AppDelegate.swift#L75-L78)
  - [`Clipy/Sources/Snippets/CPYSnippetsEditorWindowController.swift#L34-L426`](https://github.com/Clipy/Clipy/blob/1.4.2/Clipy/Sources/Snippets/CPYSnippetsEditorWindowController.swift#L34-L426)
- **Clipy `develop`**：
  - [`Clipy/Sources/Menus/Components/AlternativeMenuSearchBar.swift#L10-L70`](https://github.com/Clipy/Clipy/blob/develop/Clipy/Sources/Menus/Components/AlternativeMenuSearchBar.swift#L10-L70)
  - [`Clipy/Sources/Menus/AlternaiveSearchMenu.swift#L16-L144`](https://github.com/Clipy/Clipy/blob/develop/Clipy/Sources/Menus/AlternaiveSearchMenu.swift#L16-L144)
  - [`Packages/AlternativeMenu/Sources/AlternativeMenu/Internal/AlternativeMenuPanel.swift#L13-L116`](https://github.com/Clipy/Clipy/blob/develop/Packages/AlternativeMenu/Sources/AlternativeMenu/Internal/AlternativeMenuPanel.swift#L13-L116)

### 外部案例与二手线索（用于佐证/历史 workaround）

- cmux Issue #7273：[macOS: 'Fill code … From Messages' AutoFill pill pops up over cmux whenever an SMS verification code arrives](https://github.com/manaflow-ai/cmux/issues/7273)；PR #10901 添加 `NSAutoFillRequiresTextContentTypeForOneTimeCodeOnMac = true`；[`cmux/Resources/Info.plist#L145-L146`](https://github.com/manaflow-ai/cmux/blob/main/Resources/Info.plist#L145-L146)。
- Chromium `content/app/mac_init.mm`（`NSAutoFillHeuristicControllerEnabled` 注释与 26.2 失效说明）：<https://chromium.googlesource.com/chromium/src/+/main/content/app/mac_init.mm>。
- Ghostty PR #8625：<https://github.com/ghostty-org/ghostty/pull/8625>；Electron PR #48394：<https://github.com/electron/electron/pull/48394>；WezTerm discussion #7245：<https://github.com/wezterm/wezterm/discussions/7245>。
- kitty issue #9299（`AutoFill (kitty)` 进程与 launchd / `NSAutoFillHeuristicControllerEnabled` 实测）：<https://github.com/kovidgoyal/kitty/issues/9299>。
- Michael Tsai 博客（引用 Ricky Mondello 关于 macOS Tahoe 全 App Security Code AutoFill 与 Info.plist opt-out，二手线索）：<https://mjtsai.com/blog/2025/08/01/nsautofillrequirestextcontenttypeforonetimecodeonmac>。
- emacs-devel 邮件列表（2026-06-10，Boris，关于该 Info.plist 键仅从 App bundle 读取、无 user-level override，二手线索）：<https://lists.gnu.org/archive/html/emacs-devel/2026-06/msg00255.html>。
