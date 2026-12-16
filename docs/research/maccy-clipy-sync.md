# Maccy 与 Clipy 数据同步及导入 Foldclip 技术调研报告

> **调研范围与一手信源说明**：本文档基于以下官方源码仓库与本地规范文档的一手查证编写，所有符号名、文件路径与 Schema 均来自对应仓库的真实源码：
> - **Foldclip**（本地仓库）：`GLOSSARY.md`、`AGENTS.md`、`docs/storage-protocol.md`、`docs/core-architecture.md`、`core/foldclip-core/src/`、`core/foldclip-ffi/src/engine.rs`
> - **Maccy**（[`p0deje/Maccy`](https://github.com/p0deje/Maccy)，`master` 分支）：`Maccy/Storage.swift`、`Maccy/Models/HistoryItem.swift`、`Maccy/Models/HistoryItemContent.swift`、`Maccy/Observables/History.swift`、`Maccy/Clipboard.swift`、`Maccy/Extensions/Defaults.Keys+Names.swift`、`Maccy/Extensions/NSPasteboard.PasteboardType+Types.swift`、`Maccy/Maccy.entitlements`、`Maccy/Info.plist`、`Maccy.xcodeproj/project.pbxproj`
> - **Clipy**（[`Clipy/Clipy`](https://github.com/Clipy/Clipy)，`1.2.1` tag 与 `develop` 分支）：`1.2.1` 经典版（`CPYUtilities.swift`、`ClipService.swift`、`NSCoding+Archive.swift`、`CPYClip.swift`、`CPYClipData.swift`、`CPYFolder.swift`、`CPYSnippet.swift`）及 `develop` 新版 SQLiteData 架构（`SQLiteDataDatabase.swift`、`SQLiteDataSchema.swift`、`DatabaseMigration.swift`、`SQLiteDataMigrator+V1..V6.swift`、`SnippetsXMLFile.swift`、`PasteboardAvailableType.swift`、`SnippetRepository.swift`）

---

## 1. 结论摘要

1. **导入优先、谨慎对待持续双向同步**：Maccy（App Sandbox 内的 SwiftData SQLite）与 Clipy（1.2.x 为 Realm + `NSKeyedArchiver` 归档文件；1.4.x+/develop 为 `SQLiteData` SQLite）均是**单机私有数据库模型**，且缺乏对外部写入的防回环机制。若对正在运行的第三方数据库做双向写回，极易触发锁冲突、数据损坏或死循环。**推荐产品路径**：
   - **P0（首期必做）**：一次性/手动触发的**只读导入（One-time Import）**，外加 Clipy `snippets.xml` 文件导入。
   - **P1（可选增强）**：基于单向只读增量拉取（One-way Incremental Pull）的“伴随导入/迁移模式”，以源库时间戳或主键游标作为增量水位线，只向 Foldclip 单向写入，不回写源库。
2. **Maccy 核心特征**：使用 SwiftData（底层 SQLite + WAL），因启用了 App Sandbox（`org.p0deje.Maccy`），默认数据库位于 `~/Library/Containers/org.p0deje.Maccy/Data/Library/Application Support/Maccy/Storage.sqlite`。Maccy **没有**独立的 `Snippet` 实体，而是通过 `HistoryItem.pin: String?`（单字符快捷键）标记置顶条目，可直接映射为 Foldclip 的 `Pinned Clip`。
3. **Clipy 存在两代完全不同的存储架构**：
   - **经典 1.2.x（存量用户主流）**：`~/Library/Application Support/Clipy/default.realm`（Realm 数据库）+ 同目录下 `<UUID>.data`（`NSKeyedArchiver` 序列化的 `CPYClipData` 对象）。**Rust 无法直接原生解析 `NSKeyedArchiver` 的 Swift 类归档**，必须由 macOS Swift 层（或独立 Helper）调用 `NSKeyedUnarchiver` 解码或转换。
   - **新版 1.4.x+ / `develop`**：已从 Realm 迁移至 `SQLiteData`（`~/Library/Application Support/com.clipy-app.Clipy/sqlite.db`），全量文本、BLOB 资产与片段均存在标准 SQLite 表中，Rust 可直接只读访问。
   - **Clipy XML 片段格式**：结构极简（`<folders>/<folder>/<title> + <snippets>/<snippet>/<title> + <content>`），UTF-8 编码且保留首尾空白，是导入 Clipy Snippets 最稳定、无版本/沙盒权限障碍的通用入口。
4. **架构边界落地**：严格遵守 `AGENTS.md` 架构不变量——**源数据读取适配器（Reader/Extractor）**按技术必要性放在 `apps/macos`（特别是需要 `NSKeyedUnarchiver`、`NSAttributedString` RTF/HTML 转纯文本、`NSImage`/ImageIO 转码 TIFF/HEIC→PNG 以及 macOS `NSOpenPanel` 沙盒授权的场景），提取为统一中间 DTO 后，**全部落盘、命名、BLAKE3 去重、Sidecar 与 Frontmatter 写入均经由 `foldclip-ffi`（`CoreEngine`）或 `foldclip-core` 统一执行**。

---

## 2. Foldclip 目标模型与架构约束

根据 `GLOSSARY.md`、`docs/storage-protocol.md` 与 `docs/core-architecture.md`，第三方数据进入 Foldclip 时必须对齐以下核心概念与硬性约束：

### 2.1 目标数据模型

| Foldclip 概念 | 磁盘位置与命名规则 | 核心数据结构 (`core/foldclip-core/src/model.rs`) | 关键约束与说明 |
| :--- | :--- | :--- | :--- |
| **History Clip** | `history/YYYY-MM-DD/<HHMMSSmmm>_<hash8>.<ext>`（严格 UTC 时间） | `ClipZone::History`, `ClipKind::{Text, Image}`, `ClipSummary` | 受 `config.toml` 中 `max_items`（默认 1000）与 `max_age_days`（默认 90）自动 GC 清理。 |
| **Pinned Clip** | `pinned/<YYYYMMDDTHHMMSSmmmZ>_<hash8>.<ext>`（扁平目录） | `ClipZone::Pinned`, `ClipSummary` | 豁免 GC 清理；去重时若 `pinned/` 已存在同 BLAKE3 哈希条目，**跳过写入 `history/`**（`ClipWriteOutcome::SkippedPinned`）。 |
| **Sidecar** | 与 Clip 同名 + `.meta.toml` | `SidecarMetadata { schema: 1, created_at_ms, source_app, source_app_name, device }` | 可选元数据；删除不影响主文件。记录来源 App Bundle ID / 名称与设备名。 |
| **Snippet Group** | `snippets/<GroupDir>/`（一级子目录）+ 可选 `_folder.toml` | `SnippetGroup`, `SnippetGroupMetadata { schema: 1, name, order, enabled }` | v1 锁定为单层分组；支持目录名前缀排序（如 `01_工作常用`）；根目录散落文件归入虚拟组 `__uncategorized__`。 |
| **Snippet** | `snippets/<GroupDir>/<file>.md`（或 `.txt`） | `SnippetSummary`, `SnippetFrontmatter { title, order, enabled, foldclip_yaml }` | **纯静态文本模板**（不解析动态变量）；严格 YAML Frontmatter 白名单（仅允许 `title`、`order`、`enabled`、`foldclip`）。写入克制原则：若 `enabled == true` 且文件名已表达 `title`/`order`，默认不写 Frontmatter。 |

### 2.2 内容格式与限制（`docs/storage-protocol.md`、`image_meta.rs`、`clip/mod.rs`）

1. **文本 Clip**：仅支持合法 **UTF-8 纯文本**（`.txt` 落盘，无 BOM，逐字节保留原始换行与空格）；单条软上限 `config.history.max_text_size_mb`（默认 10 MB）；超过 2 MB 时完整保存文件但 FTS5 仅索引前 64 KB。**Foldclip 不存储 RTF / RTFD / HTML 富文本或二进制文件书签（fileURLs）**，导入时需降级提取纯文本或过滤。
2. **图片 Clip**：`ImageFormat`（`core/foldclip-core/src/image_meta.rs`）仅支持魔数头校验通过的 4 种格式：**PNG**（`.png`）、**JPEG**（`.jpg`）、**WebP**（`.webp`）、**GIF**（`.gif`），且大小 ≤ `config.history.max_image_size_mb`（默认 10 MB）。**注意：macOS 剪贴板常见的 `TIFF`、`HEIC` 与 `PDF` 图像不在支持列表中**，导入前必须转码为 PNG（或 JPEG）。
3. **去重基准**：全内容 64 位小写十六进制 **BLAKE3 哈希**（`blake3_hex`）。写历史区前若 `history/` 已存在同哈希标准命名文件，执行“先写新、校验、再删旧及旧 Sidecar”（`clip/write.rs`）；若 `pinned/` 已存在同哈希，直接跳过。

### 2.3 架构不变量与 FFI 边界（`AGENTS.md`、`docs/core-architecture.md`、`core/foldclip-ffi/src/engine.rs`）

- **业务逻辑仅存在于核心**：文件命名、BLAKE3 去重、Frontmatter 解析/渲染、原子写入（Write-Temp-Sync-Rename）与 `LocalCache` Reconcile 必须 100% 由 `foldclip-core` 执行，原生 Swift UI 绝不直接向 Sync Folder 写入文件。
- **Sync Folder 纯净性**：任何导入状态游标（如“已导入的 Maccy/Clipy 历史水位线”、导入记录映射表）属于设备本地状态，**绝不能写入 Sync Folder**，只能存入 macOS 本机目录（`UserDefaults` 或 `~/Library/Application Support/com.foldclip.app/`）。
- **现有 `CoreEngine` API 缺口观察**（`core/foldclip-ffi/src/engine.rs`）：
  - `write_text_clip` / `write_image_clip` 支持传入 `WriteClipOptions`（含历史原始 `created_at_ms` 与 `SidecarOption`），可直接保留第三方历史条目的原始时间戳与 `source_app`。
  - **注意**：`CoreEngine` 当前仅暴露 `write_text_clip` → 写入 `history/` 后再调用 `pin_clip` 移入 `pinned/`；若导入大量 Pinned 条目或需要跳过“写入 history 若已存在则替换”的副作用，可考虑在 `foldclip-core` / `CoreEngine` 增加直写 `pinned/` 的内部/导入方法，或先 `write_*_clip` 再 `pin_clip`。

---

## 3. Maccy (`p0deje/Maccy`) 数据存储与结构

### 3.1 存储技术与 macOS 路径

- **存储引擎**：Maccy 2.x（`master` 分支）已从早期 Core Data 迁移至 **SwiftData**（底层仍为 SQLite 3，默认启用 WAL 模式），模型容器初始化位于 `Maccy/Storage.swift`（L19-L35）：
  ```swift
  private let url = URL.applicationSupportDirectory.appending(path: "Maccy/Storage.sqlite")
  container = try ModelContainer(for: HistoryItem.self, configurations: config)
  ```
- **App Sandbox 与实际磁盘路径**：
  - `Maccy/Maccy.entitlements` 启用了 `com.apple.security.app-sandbox = true`。
  - `Maccy.xcodeproj/project.pbxproj` 中 `PRODUCT_BUNDLE_IDENTIFIER = org.p0deje.Maccy`。
  - 因此在标准发布版（Sandboxed）Maccy 中，`URL.applicationSupportDirectory` 解析为：
    - **主路径（Sandboxed）**：`~/Library/Containers/org.p0deje.Maccy/Data/Library/Application Support/Maccy/Storage.sqlite`（伴随 `Storage.sqlite-wal`、`Storage.sqlite-shm`）。
  - 若用户自行编译了非沙盒版本，路径回退为：
    - **备选路径（Non-sandboxed）**：`~/Library/Application Support/Maccy/Storage.sqlite`。

### 3.2 核心数据模型与 SQLite 表结构

Maccy 仅有两个 SwiftData `@Model` 实体（`Maccy/Models/HistoryItem.swift` 与 `Maccy/Models/HistoryItemContent.swift`）：

1. **`HistoryItem`**（SwiftData/CoreData 映射为 SQLite 表 `ZHISTORYITEM`）：
   - `application: String?`（`ZAPPLICATION`）：来源应用的 Bundle Identifier（在 `Clipboard.swift` L113 中通过 `NSWorkspace` 记录）。
   - `firstCopiedAt: Date`（`ZFIRSTCOPIEDAT`）：首次复制时间（**Core Data / Apple Reference Date 时间戳**：自 `2001-01-01 00:00:00 UTC` 起的秒数 `CFAbsoluteTime`，换算 Unix 毫秒需 `+ 978_307_200.0` 后 `* 1000`）。
   - `lastCopiedAt: Date`（`ZLASTCOPIEDAT`）：最近一次复制时间（重复复制同一内容时更新）。
   - `numberOfCopies: Int`（`ZNUMBEROFCOPIES`）：复制次数统计。
   - `pin: String?`（`ZPIN`）：置顶绑定的单字符快捷键（如 `"b"`、`"c"` 等，来自 `HistoryItem.supportedPins`）；为 `nil`/`NULL` 表示普通历史条目。
   - `title: String`（`ZTITLE`）：列表展示标题（文本截取前 1000 字符；图片条目在异步 Vision OCR 完成后写入识别文本）。
   - `contents: [HistoryItemContent]`：一对多级联关系（`@Relationship(deleteRule: .cascade, inverse: \HistoryItemContent.item)`）。

2. **`HistoryItemContent`**（映射为 SQLite 表 `ZHISTORYITEMCONTENT`）：
   - `type: String`（`ZTYPE`）：`NSPasteboard.PasteboardType.rawValue`（UTI / Pasteboard 类型字符串）。
   - `value: Data?`（`ZVALUE`）：原始二进制载荷（BLOB）。
   - `item: HistoryItem?`（`ZITEM`）：外键指向 `ZHISTORYITEM.Z_PK`。

### 3.3 支持的 Pasteboard 类型与“片段”机制

- **Pasteboard 类型**（`Maccy/Extensions/Defaults.Keys+Names.swift` L4-L8、`HistoryItem.swift` L143-L236）：
  - **文本类（`StorageType.text`）**：`public.utf8-plain-text`（`.string`）、`public.rtf`（`.rtf`）、`public.html`（`.html`）。文本读取优先 `public.utf8-plain-text`（UTF-8 解码），缺失时依次回退到 `rtf` / `html` 经 `NSAttributedString` 提取纯文本 `string`。
  - **图片类（`StorageType.images`）**：`public.png`（`.png`）、`public.tiff`（`.tiff`）、`public.jpeg`（`.jpeg`）、`public.heic`（`.heic`）。另外若为通用剪贴板图片（`com.apple.is-remote-clipboard` + `.jpeg` 文件 URL），`imageData` 会尝试从 `fileURLs.first` 读取。
  - **文件类（`StorageType.files`）**：`public.file-url`（`.fileURL`），存储本地文件 URL 的 `Data` 表示。
  - **瞬态/标记类型**（`HistoryItem.transientTypes`、`NSPasteboard.PasteboardType+Types.swift`）：`org.p0deje.Maccy`、`x.nspasteboard.ModifiedType`、`com.apple.linkpresentation.metadata`、`org.chromium.source-url` 等，导入时应忽略。
- **是否有独立 Snippets 概念？**
  - **没有**。查证 `Maccy/Observables/History.swift` 可知，Maccy 将所有永久保留内容统一表示为 `HistoryItem.pin != nil` 的置顶条目（由 `PinManager` 管理），置顶条目豁免 `limitHistorySize` 与普通 `clear()` 清理。

### 3.4 并发读取、锁机制与已知存储特性

1. **WAL 模式与只读并发**：SwiftData 默认以 SQLite WAL 模式运行。外部进程若以 `SQLITE_OPEN_READONLY`（或带 `immutable=1` 的文件快照复制）读取 `Storage.sqlite`，需注意：
   - 直接在原目录以只读模式打开 WAL 数据库时，SQLite 仍可能需要读取/创建 `-shm` 索引或访问同目录权限；**最安全的做法是将 `Storage.sqlite`、`Storage.sqlite-wal`、`Storage.sqlite-shm` 三个文件一并快照复制到临时目录（或使用 SQLite Online Backup API）后再只读查询**，可完全避免与运行中的 Maccy 产生任何锁竞争。
2. **macOS TCC / 沙盒权限**：
   - 由于 Maccy 数据位于 `~/Library/Containers/org.p0deje.Maccy/...`，在较新 macOS 上，若 Foldclip 自身未来开启 App Sandbox，将无法直接静默读取另一个 App Container 目录，必须通过 `NSOpenPanel` 让用户显式授权目录（Security-Scoped Bookmark）。若 Foldclip 保持非沙盒分发，仍可能受限于 macOS 容器访问提示或需用户授权。
3. **SwiftData 孤儿数据与历史追踪表**（`Maccy/Storage.swift` L37-L54 及 Maccy GitHub Issues #1496, #1533）：
   - Maccy 曾存在 `HistoryItemContent` 级联删除遗留孤儿行（`ZITEM IS NULL`）的情况，查询 `ZHISTORYITEMCONTENT` 时必须 `INNER JOIN ZHISTORYITEM ON ZHISTORYITEMCONTENT.ZITEM = ZHISTORYITEM.Z_PK` 过滤孤儿行。
   - 库中存在 SwiftData 自动生成的 `ATRANSACTION` / `ACHANGE` 表，导入器应忽略这些系统表。

---

## 4. Clipy (`Clipy/Clipy`) 数据存储与结构

在 `Clipy/Clipy` 官方仓库中，存在**两代差异显著的持久化实现**：存量用户广泛使用的 **1.2.x 经典架构（Realm + `NSKeyedArchiver`）**，以及 `develop` 分支（及 1.4.x+）引入的 **现代架构（`SQLiteData` SQLite）**。

### 4.1 经典 1.2.x 架构（Realm + `NSKeyedArchiver`）

- **macOS 磁盘路径**（`1.2.1` tag `Clipy/Sources/Utility/CPYUtilities.swift` L80-L84、`ClipService.swift` L133）：
  - 非沙盒应用（`1.2.1` 无 entitlements 沙盒），目录由 `NSSearchPathForDirectoriesInDomains(.applicationSupportDirectory, .userDomainMask, true)` + `"Clipy"` 拼接：
    `~/Library/Application Support/Clipy/`
  - **Realm 主库**：`~/Library/Application Support/Clipy/default.realm`（伴随 `default.realm.lock`、`default.realm.management/`）。
  - **剪贴内容归档文件**：`~/Library/Application Support/Clipy/<UUID>.data`（由 `CPYClip.dataPath` 记录绝对路径）。
  - **缩略图缓存**：存放在 `PINCache`（而非 Realm 内），key 为 `CPYClip.thumbnailPath`（即 `"\(unixTime)"`）。

- **Realm 对象 Schema**（`Clipy/Sources/Database/Realm/CPY*.swift`、`RealmConfiguration.swift` schemaVersion = 7）：
  - **`CPYClip`**（主键 `dataHash`）：
    - `dataPath: String` — `<UUID>.data` 的绝对路径
    - `title: String` — 标题摘要（截取前 10000 字符）
    - `dataHash: String` — 内容哈希字符串（若关闭“覆盖同历史”则为随机整数）
    - `primaryType: String` — 主 `NSPasteboard.PasteboardType.rawValue`
    - `updateTime: Int` — Unix 时间戳（**秒级**，`Int(Date().timeIntervalSince1970)`）
    - `thumbnailPath: String` — `PINCache` key
    - `isColorCode: Bool` — 是否为颜色代码（如 `#FFFFFF`）
  - **`CPYFolder`**（主键 `identifier: String` UUID）：
    - `index: Int` — 排序索引
    - `enable: Bool` — 启用状态
    - `title: String` — 分组名称
    - `snippets: List<CPYSnippet>` — 有序片段列表
  - **`CPYSnippet`**（主键 `identifier: String` UUID）：
    - `index: Int` — 组内排序索引
    - `enable: Bool` — 启用状态
    - `title: String` — 片段标题
    - `content: String` — 纯文本正文
    - `folders: LinkingObjects` — 反向关联 `CPYFolder`

- **`CPYClipData` 归档格式**（`Clipy/Sources/Database/Realm/CPYClipData.swift` L16-L61）：
  - 通过 `NSKeyedArchiver.archiveRootObject(data, toFile: savedPath)` 写入二进制 plist/keyed archive。
  - `NSCoding` 归档键值：
    - `types`: `[String]`（`NSPasteboard.PasteboardType.rawValue` 数组，如 `NSStringPboardType` / `public.utf8-plain-text`、`NSRTFPboardType`、`NSRTFDPboardType`、`NSPDFPboardType`、`NSFilenamesPboardType`、`NSURLPboardType`、`NSTIFFPboardType`）
    - `stringValue`: `String`
    - `RTFData`: `Data?`（同时承载 RTF 或 RTFD 数据，具体由 `types` 区分）
    - `PDF`: `Data?`
    - `filenames`: `[String]`
    - `URL`: `[String]`
    - `image`: `NSImage?`（归档的 `NSImage` 对象）

### 4.2 现代 1.4.x+ / `develop` 架构（`SQLiteData`）

- **macOS 磁盘路径**（`develop` 分支 `SQLiteDataDatabase.swift` L18-L35、`project.pbxproj` L1289）：
  - 目录：`~/Library/Application Support/com.clipy-app.Clipy/`（使用 `Bundle.main.bundleIdentifier`）
  - 数据库文件：`sqlite.db`（由 `SQLiteData` / GRDB 管理，标准 SQLite 3）。
- **核心表结构**（`SQLiteDataSchema.swift`、`SQLiteDataMigrator+V1..V6.swift`）：
  - `pasteboardHistories`：`id` (TEXT PK，内容哈希 `contentHash`), `title` (TEXT), `ocrText` (TEXT, V4 新增), `pasteboardTypes` (TEXT JSON 数组), `createdAt` (INTEGER Unix 秒, V3 新增), `updateAt` (INTEGER Unix 秒), `deviceID` (TEXT), `contentHash` (TEXT, V6 新增)。
  - `pasteboardHistoryAssets`：`id` (TEXT PK), `pasteboardHistoryID` (TEXT FK), `index` (INTEGER), `pasteboardType` (TEXT), `data` (BLOB)。
  - `pasteboardHistoryThumbnailAssets`：`pasteboardHistoryID` (TEXT PK), `kind` (`image` | `colorCode`), `data` (BLOB, TIFF 格式)。
  - `snippetFolders`：`id` (TEXT UUID PK), `title` (TEXT), `index` (INTEGER), `isEnabled` (INTEGER 0/1)。
  - `snippets`：`id` (TEXT UUID PK), `folderID` (TEXT FK), `title` (TEXT), `content` (TEXT), `index` (INTEGER), `isEnabled` (INTEGER 0/1)。
  - 注：`DatabaseMigration.swift` 在 Clipy 升级时会自动将旧 `default.realm` + `.data` 迁移进 `sqlite.db`。

### 4.3 Clipy Snippets XML 导出/导入格式

根据 `Clipy/Sources/Models/SnippetsXMLFile.swift` 与 `ClipyTests/Models/SnippetsXMLTests.swift`：
- **编码与解析原则**：UTF-8 XML，`shouldTrimWhitespace = false`（严格保留 `<content>` 中的前导/尾随空格、制表符与换行符）。
- **Schema 结构**：
  ```xml
  <folders>
    <folder>
      <title>Work &amp; Personal</title>
      <snippets>
        <snippet>
          <title>Snippet &lt;1&gt;</title>
          <content>  first &lt;tag&gt; &amp; "quote"
  	second line
    </content>
        </snippet>
      </snippets>
    </folder>
  </folders>
  ```
- **语义限制**：XML 格式**不包含** `index`（以文档出现顺序隐式表示排序）与 `enable` / `isEnabled` 状态（导入时默认全部启用）。

### 4.4 Rust vs Swift 读取 Clipy 数据的技术挑战

| 目标数据源 | Rust 直接读取可行性 | Swift (macOS) 读取可行性 | 关键技术难点说明 |
| :--- | :--- | :--- | :--- |
| **Clipy 1.2.x `default.realm`** | **极困难 / 不推荐** | **可行**（需集成 `RealmSwift` C++ 核心或调用只读迁移逻辑） | Realm `.realm` 为专有 B+ 树二进制格式，无官方纯 Rust 解析器；且运行中的 Clipy 持有 `.realm.lock`，强行移除锁文件会破坏并发安全。 |
| **Clipy 1.2.x `<UUID>.data`** | **几乎不可行** | **原生可行**（`NSKeyedUnarchiver`） | `.data` 是 `NSKeyedArchiver` 归档，内部嵌入了 Cocoa `NSImage` 对象及带模块名的类归档（如 `Clipy.CPYClipData`）。即使在 Swift 中解码，也需通过 `NSKeyedUnarchiver.setClass(LocalCPYClipData.self, forClassName: "Clipy.CPYClipData")`（及 `"CPYClipData"`）注册兼容解码类并关闭/适配 `requiresSecureCoding`。 |
| **Clipy 1.4.x+ `sqlite.db`** | **完全可行**（`rusqlite`） | **完全可行** | 标准 SQLite3，内容 BLOB 直接存储在 `pasteboardHistoryAssets.data` 中，但 `NSRTF`/`NSRTFD`/`NSHTML` 转纯文本、以及 `TIFF` 转 `PNG` 在 macOS 上仍需 AppKit / ImageIO 辅助。 |
| **Clipy `snippets.xml`** | **完全可行**（`quick-xml` 等） | **完全可行**（`XMLParser`） | 纯标准 UTF-8 XML，跨平台无依赖，最适合直接放进 `foldclip-core`。 |

---

## 5. 同步 vs 导入方案对比与映射设计

### 5.1 一次性导入 vs 持续增量同步对比

| 维度 | 方案 A：一次性导入（One-time Import） | 方案 B：单向持续增量拉取（One-way Incremental Pull） | 方案 C：双向持续同步（Bidirectional Sync） |
| :--- | :--- | :--- | :--- |
| **触发方式** | 用户在设置页点击“从 Maccy / Clipy 导入”或导入 `snippets.xml` | 后台定时轮询或 `FSEvents` 监听 `Storage.sqlite` / `sqlite.db` 变更 | 双向监听并互写数据库 |
| **并发与锁风险** | **极低**：先将源库文件快照复制到临时目录再只读读取 | **中**：频繁 `FSEvents` 触发快照复制，对大库（含图片 BLOB）I/O 开销大 | **极高（不可行）**：SwiftData/Realm 均无外部写入防回环，必导致锁死、数据损坏或无限循环 |
| **去重策略** | 依赖 Foldclip 自身的 BLAKE3 全内容去重（已存在 `pinned/` 则跳过，已存在 `history/` 则按时间戳决定） | 需在本机缓存记录 `source_cursor`（如 Maccy `Z_PK` + `ZLASTCOPIEDAT`，Clipy `updateAt`），避免重复扫描全库 | 极难对齐删除与更新语义 |
| **删除语义** | 不受源库后续删除影响；导入后 Foldclip 独立管理生命周期 | 语义歧义：用户在 Maccy 清空历史或达到条数上限被淘汰时，不应误删 Foldclip 中已同步条目 | 删除传播易造成误删 |
| **多端 Sync Folder 影响** | **可控**：单次批量写入后触发一次 `Reconcile`，无持续同步噪音 | **较高**：每次第三方复制都会引发 Foldclip 写盘并触发 Syncthing/iCloud/Git 同步 | 灾难性风暴 |
| **推荐结论** | **P0 首选主方案** | **P1 可选（仅限高级用户迁移过渡期，且仅单向只读）** | **明确否决** |

### 5.2 字段级映射设计

#### A. Maccy (`HistoryItem` + `HistoryItemContent`) → Foldclip

| Maccy 字段 / 类型 | Foldclip 目标字段 / 路径 | 转换与边界处理规则 |
| :--- | :--- | :--- |
| `HistoryItem.pin != nil` | `ClipZone::Pinned` (`pinned/`) | 凡 `pin` 非空一律归入 `pinned/`；Foldclip v1 无单字符 Pin 快捷键映射，可忽略 `pin` 字符或仅作为置顶状态。 |
| `HistoryItem.pin == nil` | `ClipZone::History` (`history/YYYY-MM-DD/`) | 受导入时/后续 GC 策略管控；建议导入前提示用户若 `history/` 条数超过 `max_items`，超出部分会被 GC 清理。 |
| `lastCopiedAt`（或 `firstCopiedAt`） | `created_at_ms`（UTC 毫秒） | `Int64((coreDataTimestamp + 978_307_200.0) * 1000.0)`；用于生成 UTC 日期目录与文件名前缀。 |
| `application` | `SidecarMetadata.source_app` | 若用户开启记录来源应用，写入 `.meta.toml`；`source_app_name` 可通过 `NSWorkspace` 反查或留空。 |
| `contents` 文本类 (`public.utf8-plain-text` > `rtf` > `html` > `file-url`) | `ClipKind::Text` (`.txt`) | 优先取 `public.utf8-plain-text`；若仅含 `rtf`/`html`，通过 `NSAttributedString` 提取纯文本；若仅含 `file-url`，按 `HistoryItem.previewableText` 用 `\n` 拼接路径；过滤全空白条目。 |
| `contents` 图片类 (`public.png` / `jpeg` / `tiff` / `heic`) | `ClipKind::Image` (`.png` / `.jpg`) | 若为 `png` / `jpeg` 且魔数合法，直接透传；若为 `tiff` / `heic`，通过 ImageIO / `NSBitmapImageRep` **转码为无损 PNG**；超过 `max_image_size_mb` 则跳过并记录警告。 |
| 多内容共存（如同条同时有 `string` + `png`） | 拆解或择优 | 若含图片且非纯富文本预览图（如浏览器复制图片常带 HTML），优先图片或按主类型择一，避免同一条目分裂出两条 Clip。 |

#### B. Clipy (`CPYClip` / `PasteboardHistory`) → Foldclip Clips

| Clipy 字段（1.2.x / `develop`） | Foldclip 目标字段 | 转换与边界处理规则 |
| :--- | :--- | :--- |
| 全部历史条目 | `ClipZone::History` | Clipy 历史区无“置顶”概念，全部写入 `history/`。 |
| `updateTime` / `createdAt`（Unix 秒） | `created_at_ms` | `Int64(updateTime) * 1000`（若同秒多条，可递增 `+1 ms` 避免毫秒文件名冲突，不过不同内容 BLAKE3 不同也不会碰撞）。 |
| `CPYClipData` (`stringValue`, `RTFData`, `filenames`, `URL`) / `PasteboardHistoryAsset` | `ClipKind::Text` (`.txt`) | 优先 `stringValue`（`.string`）；其次 `RTFData`（`.rtf`/`.rtfd` 经 `NSAttributedString` 转纯文本）；其次 `URL`/`filenames` 拼接。 |
| `CPYClipData.image` / `PDF` / `tiff` asset | `ClipKind::Image` (`.png`) | Clipy 经典版以 `NSImage`（归档）或 `public.tiff` 存储图片；导入时统一通过 `NSBitmapImageRep` / `CGImageDestination` **转码为 PNG**；`PDF` 类型若需保留可渲染首页为 PNG 或跳过。 |
| `deviceID` (`develop`) | `SidecarMetadata.device` | 可选写入 `.meta.toml`（1.2.x 无此字段则留空）。 |

#### C. Clipy Snippets (`CPYFolder`+`CPYSnippet` / `SnippetFolder`+`Snippet` / `SnippetsXMLFile`) → Foldclip Snippets

| Clipy 字段 | Foldclip 目标 (`snippets/`) | 转换与边界处理规则 |
| :--- | :--- | :--- |
| `CPYFolder.title` / `SnippetFolder.title` / `<folder><title>` | 目录名 `snippets/<NN>_<SanitizedTitle>/` + `_folder.toml` | 文件名做非法字符清洗（替换 `/`、`:`、`\0` 等）；若清洗后与原名不同，在 `_folder.toml` 写入 `name = "<原始 title>"`（参考 `docs/storage-protocol.md` 4.2）。 |
| `CPYFolder.index` / XML 顺序 | 目录前缀 `<NN>_`（如 `01_`）或 `_folder.toml` `order` | 按 1-based 顺序生成两位/三位数字前缀，确保在文件管理器中自然排序一致。 |
| `CPYFolder.enable` / `isEnabled` | `_folder.toml` `enabled = false` | 仅当 `enabled == false` 时显式写入 `_folder.toml`（遵循写入克制原则）。 |
| `CPYSnippet.title` / `Snippet.title` / `<snippet><title>` | 文件名 `<NN>_<SanitizedTitle>.md` + 可选 Frontmatter `title` | 若标题含非法文件名字符，或与清洗后文件名不一致，写入 YAML Frontmatter `title`。 |
| `CPYSnippet.content` / `Snippet.content` / `<snippet><content>` | `.md` 正文 | **原样写入 UTF-8 正文**。若正文恰好以 `---` 开头且可能触发 Frontmatter 解析，由 `foldclip-core` 的 `create_snippet` / `render_snippet_content` 按白名单规则处理。 |
| `CPYSnippet.enable` / `isEnabled` | Frontmatter `enabled: false` | 仅当 `false` 时写入 Frontmatter `enabled: false`；XML 导入缺省为 `true`。 |

### 5.3 在 Foldclip 中的架构放置建议

结合 `AGENTS.md`（“业务逻辑仅存在于核心” + “同步文件夹必须纯净”）与上述技术限制，推荐采用**“平台侧只读提取 + 核心层统一落盘”**的分层架构：

```text
+-------------------------------------------------------------------+
| apps/macos (Swift) — 平台适配与只读提取层                            |
|  - MaccyReader: 引导授权/快照复制 Storage.sqlite -> 读取 Z* 表       |
|                 NSAttributedString(RTF/HTML->Text), ImageIO->PNG  |
|  - ClipyLegacyReader: NSKeyedUnarchiver 解码 <UUID>.data (CPYClipData)|
|                       (注: Realm 读取可通过轻量 Swift Helper 或迁移导出) |
|  - 提交标准化中间 DTO (ImportedClip / ImportedSnippetGroup)         |
+---------------------------------+---------------------------------+
                                  | UniFFI (foldclip-ffi)
                                  v
+-------------------------------------------------------------------+
| core/foldclip-core (Rust) — 唯一写入、去重与编排层                   |
|  - ClipyXmlParser: 解析 Clipy snippets.xml（纯 Rust 跨平台可用）     |
|  - ImportService:                                                 |
|      1. 校验体积上限与图片魔数 (image_meta.rs)                      |
|      2. 计算 BLAKE3 全内容哈希并执行去重（含 pinned/ 跳过检查）       |
|      3. 原子写入 history/ / pinned/ / snippets/ 与 .meta.toml       |
|      4. 单次批量 LocalCache::reconcile + 发出统一汇总报告             |
+-------------------------------------------------------------------+
```

**关键分工理由**：
1. **`Clipy snippets.xml` 解析放在 `foldclip-core`**：纯 UTF-8 XML，无任何 macOS 专有依赖，Android/CLI 也能复用同一套导入逻辑与测试。
2. **Maccy SQLite 与 Clipy 历史提取放在 `apps/macos`**：
   - Maccy 的 `RTF`/`HTML` 转纯文本、`TIFF`/`HEIC` 转 PNG 需要 AppKit / ImageIO；
   - Clipy 1.2.x 的 `NSKeyedArchiver` `.data` 文件强依赖 Objective-C/Swift `NSKeyedUnarchiver` 与 `NSImage` 运行时；
   - 访问 `~/Library/Containers/org.p0deje.Maccy/` 或 `~/Library/Application Support/Clipy/` 需要 macOS 原生文件选择与权限弹窗。
3. **`foldclip-ffi`（`CoreEngine`）只需新增少量批处理入口**：例如 `import_clips(items: Vec<ImportClipInput>) -> ImportReport` 与 `import_snippet_groups(groups: Vec<ImportSnippetGroupInput>) -> ImportReport`，在内部直接复用 `write_text_history_clip` / `write_image_history_clip` / `pin_clip` / `create_snippet_group` / `create_snippet`，避免跨 FFI 逐条往返触发数百次 `Reconcile` 与事件风暴。
