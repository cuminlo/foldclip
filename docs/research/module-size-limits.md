# 模块/文件大小限制：一手资料调研

> 调研日期：2026-12-15。范围：官方语言风格指南、官方 linter/工具文档或源码默认值、第一方工程指导、一手实证研究论文。所有外链均在当日直接抓取核对；访问受限或无法完全核实之处在文末单独列出。
>
> 本地背景：[`CODING_STANDARDS.md` 的 “Module Sizing & Test Layering”](../../CODING_STANDARDS.md#module-sizing--test-layering) 目前把“单个 Rust 模块实现代码（不含测试）超过约 600 行”作为拆分信号；Issue #16 提议把“600 行非空非注释实现行”升级为 CI 硬失败门槛。本笔记不预设 600 是否正确，只回答“别人怎么制定规则、有哪些一手依据”。

## 结论摘要

1. **没有找到任何被调研的语言官方风格指南规定源文件/模块总行数的硬上限。** 官方指南主要规定**单行宽度**（多为 80 或 100 字符）和**函数长度软指导**（常见“约 40 行”或“一两个屏幕”），并且通常明说“无硬限制 / 由判断决定”。唯一直接提到“文件大小”的是 Kotlin 官方约定：文件大小“保持合理（不超过几百行）”，且是软性措辞（[Kotlin coding conventions](https://kotlinlang.org/docs/coding-conventions.html)）。
2. **文件/模块级行数限制存在于 linter 中，但都是可配置、需项目显式启用的规则，而且默认值相差很大。** ESLint `max-lines` 默认 300，Checkstyle `FileLength` 默认 2000，Sonar S104 默认 Java 750 / Python 1000 / Go 750，RuboCop `Metrics/ModuleLength` 默认 100——但 RuboCop 官方配置注释称其“预计在下个主版本默认禁用”，因为三分之一项目拒绝该规则（[ESLint](https://eslint.org/docs/latest/rules/max-lines)、[Checkstyle](https://checkstyle.org/checks/sizes/filelength.html)、[SonarCloud API](https://sonarcloud.io/api/rules/show?key=java:S104&organization=sonarsource)、[RuboCop 默认配置](https://github.com/rubocop/rubocop/blob/master/config/default.yml)）。没有默认值为 600 的。
3. **Clippy 没有模块/文件大小 lint。** 最接近的是 `too_many_lines`，只检查**函数/方法**，默认阈值 100，归类 `pedantic` 且默认 `allow`（需显式启用）。PMD 的 Java 规则则没有 `FileLength`，且在 7.0.0 删除了旧的 `ExcessiveClassLength`/`ExcessiveMethodLength`，改用与物理行数脱钩的 NCSS（[Clippy lint 索引](https://rust-lang.github.io/rust-clippy/master/index.html#too_many_lines)、[PMD 7.0.0 release notes](https://docs.pmd-code.org/pmd-doc-7.0.0/pmd_release_notes.html)）。
4. **“100 行”的著名数字是变更（CL/patch）大小，不是文件大小。** Google 工程实践说的是“100 行通常是合理的 CL 大小，1000 行通常太大，由 reviewer 判断”，并强调改动分散在多少文件里也影响大小（[Google eng-practices: Small CLs](https://google.github.io/eng-practices/review/developer/small-cls.html)）。
5. **一手实证研究不支持“超过某个具体行数就必然更差”的简单阈值。** Koru 等（IEEE TSE 2009）在四个大型面向对象产品中发现尺寸—缺陷关系呈**对数形式**：小类按比例反而更有问题。Yamashita 等（QRS 2016）在 1000 个开源 Java 项目与 200+ 工业系统上发现：极大文件组缺陷概率更高，但**缺陷密度一致更低**，并明确建议尺寸/复杂度风险阈值“谨慎使用，甚至不要使用”，把 Java 代码重新分配到更小文件“可能适得其反”（[OpenAlex 摘要记录](https://api.openalex.org/works/doi:10.1109/TSE.2008.90)、[Yamashita 论文 PDF](https://posl.ait.kyushu-u.ac.jp/~kamei//publications/Yamashita_QRS2016.pdf)）。
6. **现实中的大型、受尊重代码库广泛存在远超 600 行的文件。** 实测（`wc -l`，含空行与注释）：TypeScript 编译器 `checker.ts` 53,776 行、Chromium `document.cc` 10,868 行、Linux `fs/ext4/inode.c` 8,158 行、Rust `rustc_middle/src/ty/mod.rs` 2,643 行、Rust `core/src/ptr/mod.rs` 2,865 行（[文件链接见第 6 节](#6-大型代码库中的可核实样例)）。这只能说明 600 行不是“顶尖项目普遍遵循的行业硬线”，不能证明大文件更优。
7. **综合判断（推论）：** 把 600 行作为**软性拆分信号和代码评审判断依据**，与主流官方指南和工程实践最一致；把它作为**所有 CI 变红的硬门槛**，在本次调研的一手来源中既找不到依据，也相当少见。600 本身没有一手来源支持，若必须自动化，更合理的是非阻断告警/度量先行，或把变更大小控制与文件大小分开管理。

## 1. 概念区分与调研方法

不同的“大小”不是一回事，很多争论混淆了以下四类约束：

| 概念 | 典型例子 | 作用对象 | 本调研观察到的性质 |
|---|---|---|---|
| **行宽（line length）** | Google C++ 80 字符、Rust 100 字符 | 单行文本 | 官方格式风格指南最常见的规定，通常由 formatter 管理；与模块大小无关 |
| **函数/方法长度** | Google C++/Python/TS “约 40 行”；Clippy `too_many_lines` 默认 100 | 单个函数 | 官方指南多为软指导；linter 多为可配置阈值 |
| **文件/模块长度** | ESLint `max-lines` 300；Checkstyle `FileLength` 2000；RuboCop `ModuleLength` 100；Kotlin “a few hundred lines” | 单个源文件/模块/类 | 少数官方指南以软措辞提及；工具中以可配置规则出现；默认值跨度大 |
| **变更大小（change/CL size）** | Google Small CLs：约 100 行合理，1000 行通常过大 | 一次代码评审的 diff | 第一方工程指导，取决于 reviewer 判断，并考虑改动跨多少文件；不是文件大小 |

规则强度也需要区分：

- **官方风格指南的软指导**：如“超过约 40 行时考虑拆分”“无硬限制”，由作者/评审判断（[Google C++ Style Guide](https://google.github.io/styleguide/cppguide.html)）。
- **可配置 linter 规则的默认阈值**：如 ESLint、Checkstyle、RuboCop、Sonar 规则；只有项目启用并配置规则/质量门时才会产生失败或告警（[ESLint max-lines 配置示例](https://eslint.org/docs/latest/rules/max-lines)、[Checkstyle FileLength 配置示例](https://checkstyle.org/checks/sizes/filelength.html)）。
- **硬 CI 门禁**：在构建/CI 中遇到超限即阻止合并或使构建失败。是否把某个 linter 规则设成硬门禁是项目治理决策，不是工具默认行为。
- **实证阈值**：由数据估计出的风险分界，强调与具体上下文相关，不能直接等价于风格规则（[Yamashita et al. 2016](https://posl.ait.kyushu-u.ac.jp/~kamei//publications/Yamashita_QRS2016.pdf)）。

调研方法：优先阅读官方文档、官方仓库源码/默认配置、第一方工程指南和论文原文；对关键数字抓取正文核查。代码库行数在 2026-12-15 用 `curl` 拉取 raw 文件后 `wc -l` 实测，属于**总行数（含空行、注释）**，与 Foldclip 的“非空非注释实现行”口径不同，但相差数量级时仍可用于说明大文件存在。

## 2. 来源与规则总览表

### 2.1 官方语言/工程风格指南

| 来源 | 文件/模块总行数上限 | 函数长度 | 行宽/其他 | 性质与备注 |
|---|---|---|---|---|
| [Google C++ Style Guide](https://google.github.io/styleguide/cppguide.html) | 未发现 | “no hard limit”；超过约 40 行考虑拆分 | 每行最多 80 字符 | 软性风格指南；函数长度明确非硬限制 |
| [Google Java Style Guide](https://google.github.io/styleguide/javaguide.html) | 未发现 | 本次未核对 | 4.4 列限 100 字符 | 格式风格指南 |
| [Google Python Style Guide](https://google.github.io/styleguide/pyguide.html) | 未发现 | “no hard limit”；超过约 40 行考虑拆分 | 最大 80 字符 | 软性风格指南 |
| [Google TypeScript Style Guide](https://google.github.io/styleguide/tsguide.html) | 未发现 | “no hard limit”；超过约 40 行考虑拆分 | 未引用行宽规则 | 软性风格指南 |
| [Google Go Style Guide](https://google.github.io/styleguide/go/guide) | 未发现 | Go 评审指南反对按行数判函数（见下） | 无固定行宽 | 官方 Go 风格指南 |
| [Google Shell Style Guide](https://google.github.io/styleguide/shellguide.html) | 未发现 | 未引用 | 最大 80 字符 | 官方风格指南 |
| [Effective Go](https://go.dev/doc/effective_go) | 未发现 | — | “Go has no line length limit.” | 官方语言指南 |
| [Go Code Review Comments](https://go.dev/wiki/CodeReviewComments) | — | 无“N 行”规则；应改变函数边界而非数行数 | 无 rigid 行宽限制 | 官方评审软指导 |
| [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/) | 未发现 | — | — | 仅 API 设计建议 |
| [Rust Style Guide](https://doc.rust-lang.org/nightly/style-guide/) | 未发现 | — | 最大行宽 100 字符；纯注释行 80 | 官方格式风格指南 |
| [rustfmt](https://rust-lang.github.io/rustfmt/) / [默认配置源码](https://github.com/rust-lang/rustfmt/blob/master/src/config/options.rs) | 未发现 | — | `MaxWidth` 默认 100 | 官方 formatter；只管格式 |
| [Clippy `too_many_lines`](https://rust-lang.github.io/rust-clippy/master/index.html#too_many_lines) | **无文件/模块级 lint** | 函数/方法默认 100 行 | `pedantic`、默认 `allow` | 需显式启用；见 [源码默认值](https://github.com/rust-lang/rust-clippy/blob/master/clippy_config/src/conf.rs) |
| [Microsoft Pragmatic Rust Guidelines](https://microsoft.github.io/rust-guidelines/)（[全文](https://microsoft.github.io/rust-guidelines/print.html)） | 全文检索未发现 | 全文检索未发现 | — | 第一方 Rust 工程指南 |
| [Linux kernel coding style](https://www.kernel.org/doc/html/latest/process/coding-style.html) | 未发现 | 一两个屏幕（80×24）；与复杂度/缩进成反比 | 单行首选 80 列 | 内核官方风格指南 |
| [Kotlin coding conventions](https://kotlinlang.org/docs/coding-conventions.html) | **软性**：“file size remains reasonable (not exceeding a few hundred lines)” | — | — | 官方约定；鼓励语义相关的多声明放同一文件 |
| [Swift.org API Design Guidelines](https://www.swift.org/documentation/api-design-guidelines/) | 检索未发现 | — | 检索未发现行宽规则 | API 命名/设计指南，不是文件格式规范 |
| [PEP 8](https://peps.python.org/pep-0008/) | 未发现 | — | 行最多 79 字符；docstring/注释 72；团队可一致同意放宽到 99 | Python 官方样式指南 |

### 2.2 Linter / 静态分析工具

| 工具/规则 | 作用对象 | 默认阈值 | 其他属性 | 性质 |
|---|---|---|---|---|
| [ESLint `max-lines`](https://eslint.org/docs/latest/rules/max-lines) | 文件 | `max`: **300** | `skipBlankLines`/`skipComments` 可设为 `true` | 可配置规则，需启用 |
| [ESLint `max-lines-per-function`](https://eslint.org/docs/latest/rules/max-lines-per-function) | 函数 | `max`: **50** | `skipBlankLines`/`skipComments` 默认 `false` | 可配置规则 |
| [Checkstyle `FileLength`](https://checkstyle.org/checks/sizes/filelength.html) | 源文件 | 文件最多 **2000** 行 | `fileExtensions` 默认所有文件 | 可配置检查；需在 Checkstyle 配置中启用 |
| [Checkstyle `MethodLength`](https://checkstyle.org/checks/sizes/methodlength.html) | 方法/构造器 | 最多 **150** 行 | `countEmpty` 默认 `true`（计入空行和注释） | 可配置检查 |
| PMD Java：[当前规则页](https://pmd.github.io/pmd/pmd_rules_java_design.html)、[7.0.0 release notes](https://docs.pmd-code.org/pmd-doc-7.0.0/pmd_release_notes.html)、[旧 4.2.5 文档](https://pmd.sourceforge.io/pmd-4.2.5/rules/codesize.html) | 类/方法/文件 | 当前无 Java `FileLength`；7.0 删除 `ExcessiveClassLength`/`ExcessiveMethodLength`，改用 `NcssCount`（方法 NCSS 60、类 NCSS 1500） | 旧 4.2.5 `ExcessiveClassLength` 默认 `minimum 1000` | PMD 转向 NCSS，不再以物理行数为类/方法主指标 |
| [RuboCop Metrics](https://docs.rubocop.org/rubocop/latest/cops_metrics.html) / [默认配置](https://github.com/rubocop/rubocop/blob/master/config/default.yml) | 类/模块/块/方法 | `ClassLength` **100**、`ModuleLength` **100**、`BlockLength` **25**、`MethodLength` **10** | `CountComments: false`；下个主版本预计默认禁用 | 可配置 cop；有社区拒绝证据 |
| [SonarQube S104（Java）](https://sonarcloud.io/api/rules/show?key=java:S104&organization=sonarsource)（[Python](https://sonarcloud.io/api/rules/show?key=python:S104&organization=sonarsource)、[Go](https://sonarcloud.io/api/rules/show?key=go:S104&organization=sonarsource)） | 文件 | Java **750**、Python **1000**、Go **750** | `severity=MAJOR`，`type=CODE_SMELL`，参数可配置 | 规则默认值；是否阻断取决于质量门配置 |
| [Clippy `too_many_lines`](https://rust-lang.github.io/rust-clippy/master/index.html#too_many_lines) | 函数/方法 | 默认 **100** 行 | `pedantic allow`，需显式启用 | 可配置 lint；无模块级检查 |

### 2.3 工程评审指导与实证研究

| 来源 | 对象 | 关键结论/默认值 | 备注 |
|---|---|---|---|
| [Google eng-practices: Small CLs](https://google.github.io/eng-practices/review/developer/small-cls.html) | 变更（CL） | 约 **100 行**通常合理，**1000 行**通常过大；无硬规则，由 reviewer 判断；还需考虑跨多少文件 | 第一方工程指导；**不是文件大小限制** |
| [Koru et al., IEEE TSE 2009（DOI 10.1109/TSE.2008.90）](https://doi.org/10.1109/TSE.2008.90) | 模块/类 | 尺寸—缺陷关系呈对数形式；小类按比例更有问题 | 同行评审期刊论文；全文抓取受限，摘要经 [OpenAlex](https://api.openalex.org/works/doi:10.1109/TSE.2008.90) 核对 |
| [Yamashita et al., QRS 2016（DOI 10.1109/QRS.2016.31）](https://doi.org/10.1109/QRS.2016.31) | Java 文件（尺寸/复杂度阈值） | 极高风险组缺陷概率更高，但缺陷密度一致更低；阈值应谨慎甚至不用；重新分配到更小文件可能适得其反 | 1000 开源 Java 项目 + 200+ 工业系统；[PDF](https://posl.ait.kyushu-u.ac.jp/~kamei//publications/Yamashita_QRS2016.pdf) |
| [Herraiz et al., ICSOFT 2011（DOI 10.5220/0003426200050014）](https://www.scitepress.org/PublishedPapers/2011/34262) | 源代码文件大小分布 | 文件大小呈 double Pareto 分布；大文件比 lognormal 预测更常见，旧模型低估成本 | Debian GNU/Linux 5.0.2 实证；[SCITEPRESS 页面](https://www.scitepress.org/PublishedPapers/2011/34262) |

## 3. 官方语言风格指南：细节与原文

### 3.1 Google 系列（C++ / Java / Python / TypeScript / Go / Shell）

- **Google C++**：行宽规定是 “Each line of text in your code should be at most 80 characters long.”；函数规定是 “Prefer small and focused functions. We recognize that long functions are sometimes appropriate, so **no hard limit** is placed on functions length. If a function exceeds about 40 lines, think about whether it can be broken up without harming the structure of the program.” 全文未给出文件/模块总行数上限（[Google C++ Style Guide](https://google.github.io/styleguide/cppguide.html)）。
- **Google Java**：明确列宽为 100：“Java code has a column limit of 100 characters.”；未发现文件/模块长度规则（[Google Java Style Guide](https://google.github.io/styleguide/javaguide.html)）。
- **Google Python**：行宽 “Maximum line length is 80 characters.”；函数长度 “Prefer small and focused functions... **no hard limit** is placed on function length. If a function exceeds about 40 lines, think about whether it can be broken up without harming the structure of the program.”；未给出文件/模块行数（[Google Python Style Guide](https://google.github.io/styleguide/pyguide.html)）。
- **Google TypeScript**：函数与类方法 “Even though **no hard limit** is placed on function and method length, if it exceeds about 40 lines, think about whether it can be broken up without harming the structure of the program.”；未给出文件/模块行数（[Google TypeScript Style Guide](https://google.github.io/styleguide/tsguide.html)）。
- **Google Go**：行宽 “There is no fixed line length for Go source code. If a line feels too long, prefer refactoring instead of splitting it.”；未给出文件/模块行数（[Google Go Style Guide](https://google.github.io/styleguide/go/guide)）。
- **Google Shell**：行宽 “Maximum line length is 80 characters.”；未给出文件/模块行数（[Google Shell Style Guide](https://google.github.io/styleguide/shellguide.html)）。

### 3.2 Go 官方指南

- **Effective Go** 明确写明 “Line length: Go has no line length limit.”（[Effective Go](https://go.dev/doc/effective_go)）。
- **Go Code Review Comments** 对行宽说：“There is no rigid line length limit in Go code, but avoid uncomfortably long lines.” 对函数长度则直接反对按行数设限：“There’s no rule ‘never have a function more than N lines long’, but there is definitely such a thing as too long of a function, and of too repetitive tiny functions, and the solution is to change where the function boundaries are, not to start counting lines.”（[Go Code Review Comments](https://go.dev/wiki/CodeReviewComments)）。这是本次调研中语气最明确反对“数行数”规则的官方来源之一。

### 3.3 Rust 生态

- **Rust API Guidelines** 是 API 设计建议，未发现模块/文件行数规则（[Rust API Guidelines](https://rust-lang.github.io/api-guidelines/)）。
- **Rust Style Guide** 规定 “The maximum width for a line is 100 characters.”，纯注释行 80 字符；未给出模块/文件行数限制（[Rust Style Guide](https://doc.rust-lang.org/nightly/style-guide/)）。
- **rustfmt** 配置源码中 `MaxWidth` 的默认值为 `100`（[rustfmt options.rs](https://github.com/rust-lang/rustfmt/blob/master/src/config/options.rs)），它与风格指南的行宽一致，不负责文件长度。
- **Clippy `too_many_lines`** 的官方说明是 “Checks for functions with a large amount of lines.”，配置项 “too-many-lines-threshold: The maximum number of lines a function or method can have (default: 100)”。lint 索引标记为 `pedantic`、`allow`（默认不启用），源码默认值也是 100（[Clippy lint 索引](https://rust-lang.github.io/rust-clippy/master/index.html#too_many_lines)、[Clippy 配置源码](https://github.com/rust-lang/rust-clippy/blob/master/clippy_config/src/conf.rs)）。它不由官方提供任何模块/文件行数检查。
- **Microsoft Pragmatic Rust Guidelines** 全文（[print 版](https://microsoft.github.io/rust-guidelines/print.html)）检索 line length / file size / module size / large file / long function 均未发现文件/模块行数限制；该指南侧重 API、错误处理、依赖等工程原则（[主页](https://microsoft.github.io/rust-guidelines/)）。

### 3.4 Linux 内核

Linux kernel coding style 规定了行宽偏好：“The preferred limit on the length of a single line is 80 columns.”；函数则要求 “Functions should be short and sweet, and do just one thing. They should fit on one or two screenfuls of text (the ISO/ANSI screen size is 80x24...)”，并补充 “The maximum length of a function is inversely proportional to the complexity and indentation level of that function.” 没有文件/模块总行数上限（[Linux kernel coding style](https://www.kernel.org/doc/html/latest/process/coding-style.html)）。

### 3.5 Kotlin

Kotlin 官方编码约定是调研中**唯一直接写文件大小数值量级**的官方语言风格指南，但措辞是软性的、非精确阈值：

> “Placing multiple declarations (classes, top-level functions or properties) in the same Kotlin source file is encouraged as long as these declarations are closely related to each other semantically, and **the file size remains reasonable (not exceeding a few hundred lines)**.”
>
> —— [Kotlin coding conventions: Source file organization](https://kotlinlang.org/docs/coding-conventions.html)

它同时鼓励把语义紧密相关的声明放在同一文件，而不是单纯按行数切碎。没有给出“几百行”的精确数字，也没有说超过就失败。

### 3.6 Swift.org 与 PEP 8

- **Swift.org API Design Guidelines** 是 API 命名和设计指南；抓取正文（200）后检索 `line length`、`file size`、`lines of code`、`length limit`、`file length` 均未命中，没有文件/模块行数或行宽限制（[Swift.org API Design Guidelines](https://www.swift.org/documentation/api-design-guidelines/)）。
- **PEP 8** 规定 “Limit all lines to a maximum of 79 characters.”，docstring 与注释 72 字符；团队若一致同意可放宽到 99。未发现文件/模块长度限制（[PEP 8](https://peps.python.org/pep-0008/)）。

## 4. Linter 规则：默认值、作用域与可配置性

### 4.1 文件/模块级规则

- **ESLint `max-lines`**：说明为 “Enforce a maximum number of lines per file”，选项 `"max" (default 300)`；`skipBlankLines: true` 可忽略纯空白行，`skipComments: true` 可忽略纯注释行；文档示例需要把规则写进配置（如 `"max-lines": ["error", 300]`）才会执行（[ESLint max-lines](https://eslint.org/docs/latest/rules/max-lines)）。
- **Checkstyle `FileLength`**：说明为 “Checks for long source files.”，理由是“文件太长难以理解，长类通常应拆成多个聚焦的类”；属性 `max` 默认 **2000**，`fileExtensions` 默认所有文件；文档示例需要在 `<module name="Checker">` 中配置 `<module name="FileLength"/>`（[Checkstyle FileLength](https://checkstyle.org/checks/sizes/filelength.html)）。
- **RuboCop Metrics**：默认配置中 `Metrics/ClassLength` 与 `Metrics/ModuleLength` 的 `Max` 都是 **100**，`CountComments: false`。但默认配置源码同时写明这些指标类规则 “Expected to be disabled by default in the next major release.”，原因注释为：
  - ClassLength：“Rejected by a third of projects; those that keep it set the limit three times higher.”
  - ModuleLength：“Same story as `ClassLength`.”
  - MethodLength：“Rejected outright by a third of projects; the ones that keep it disagree on the limit.”
  - BlockLength：“Rejected by nearly a third of projects; the raised limits range from 30 to 300.”
  官方文档的 “Preview defaults” 表也显示这些 cops 的 `Enabled` 将从 `true` 变为 `false`，并称这些预览默认值预计成为下个主版本的常规默认值（[RuboCop 默认配置源码](https://github.com/rubocop/rubocop/blob/master/config/default.yml)、[RuboCop Metrics 文档](https://docs.rubocop.org/rubocop/latest/cops_metrics.html)）。
- **SonarQube S104**：规则名 “Files should not have too many lines of code”。官方规则网页是需登录/JavaScript 渲染的单页应用，无法直接抓取正文；用 SonarCloud 官方公开 API 核实默认参数：Java `Max=750`、Python `Max=1000`、Go `Max=750`，三者均为 `severity=MAJOR`、`type=CODE_SMELL`。这说明它们是“代码异味”分类的规则阈值，是否阻断构建取决于 Sonar 质量门/项目配置（[java:S104](https://sonarcloud.io/api/rules/show?key=java:S104&organization=sonarsource)、[python:S104](https://sonarcloud.io/api/rules/show?key=python:S104&organization=sonarsource)、[go:S104](https://sonarcloud.io/api/rules/show?key=go:S104&organization=sonarsource)）。
- **PMD（Java）**：当前 [PMD Java Design 规则页](https://pmd.github.io/pmd/pmd_rules_java_design.html) 没有 `FileLength` 或 `ExcessiveFileLength`；[PMD 7.0.0 release notes](https://docs.pmd-code.org/pmd-doc-7.0.0/pmd_release_notes.html) 列出 `design.xml/ExcessiveClassLength` 与 `design.xml/ExcessiveMethodLength` 为 “deleted”，并标注 “use `NcssCount`”。官方 issue #2127 标题为 “[java] Deprecate rules ExcessiveClassLength and ExcessiveMethodLength”，理由是 LoC is noisy、NCSS 是与代码风格无关的更稳健指标（[PMD issue #2127](https://github.com/pmd/pmd/issues/2127)）。当前 `NcssCount` 在 design 规则页上默认 `methodReportLevel=60`、`classReportLevel=1500`；历史 [PMD 4.2.5 codesize 文档](https://pmd.sourceforge.io/pmd-4.2.5/rules/codesize.html) 中 `ExcessiveClassLength` 默认 `minimum 1000`。因此 PMD 不能作为“文件 600 行”规则的先例，其方向反而是从物理行数转向 NCSS。
- **Clippy**：没有模块/文件级 lint；`too_many_lines` 只查函数/方法，默认 100，`pedantic allow`（[Clippy 索引](https://rust-lang.github.io/rust-clippy/master/index.html#too_many_lines)）。

### 4.2 函数/方法级规则

- ESLint `max-lines-per-function`：`"max" (default 50)`，`skipBlankLines` 与 `skipComments` 默认 `false`（[ESLint](https://eslint.org/docs/latest/rules/max-lines-per-function)）。
- Checkstyle `MethodLength`：`max` 默认 **150**，`countEmpty` 默认 **true**，即默认把空行和注释计入（[Checkstyle](https://checkstyle.org/checks/sizes/methodlength.html)）。
- RuboCop `Metrics/MethodLength`：`Max: 10`（[默认配置](https://github.com/rubocop/rubocop/blob/master/config/default.yml)）。
- Clippy `too_many_lines`：函数/方法默认 **100**，需显式启用（[Clippy](https://rust-lang.github.io/rust-clippy/master/index.html#too_many_lines)）。

### 4.3 关键观察

这些默认阈值不是语言语义或编译器错误，而是项目可以覆盖的检查配置：ESLint 需要写规则配置；Checkstyle 需要在配置文件中声明模块；RuboCop 默认配置里有 `Enabled` 开关且官方预告将默认关闭部分长度 cops；Sonar 的规则阈值由质量配置/质量门决定；Clippy 的 `too_many_lines` 默认 `allow`。从默认数值看，文件级默认值从 100（RuboCop）到 2000（Checkstyle）不等，函数级从 10（RuboCop）到 150（Checkstyle）不等——说明生态对“合理行数”没有统一共识（以上链接见 2.2 表）。

## 5. 代码评审中的“大小”：变更大小 ≠ 文件大小

Google 第一方工程指南 *Small CLs* 讨论的是 **CL（changelist，代码评审变更）**：

> “There are no hard and fast rules about how large is ‘too large.’ 100 lines is usually a reasonable size for a CL, and 1000 lines is usually too large, but it's up to the judgment of your reviewer. The number of files that a change is spread across also affects its ‘size.’ A 200-line change in one file might be okay, but spread across 50 files it would usually be too large.”
>
> —— [Google eng-practices: Small CLs](https://google.github.io/eng-practices/review/developer/small-cls.html)

该指南同时强调“CL 应是一个自包含的改动，通常只是功能的一小部分而不是整个功能”，并建议宁可比你以为需要的更小。**这三点都与“现有某个源文件不得超过 N 行”不同**：

1. 它衡量的是本次 diff 的大小，不是仓库中文件的物理长度；
2. 没有硬性数字，明确交给 reviewer 判断；
3. 它把“跨多少个文件”纳入大小判断，而不是要求把文件保持在某个行数以下。

因此，引用 Google 的“100 行”来支持文件 600 行上限是口径错位；它可以支持“PR 保持小而聚焦”的评审规范（[Google eng-practices](https://google.github.io/eng-practices/review/developer/small-cls.html)）。

## 6. 大型代码库中的可核实样例

下表均为 2026-12-15 直接拉取官方 raw/源文件后用 `wc -l` 统计的**总行数**（含空行与注释）；未按 Foldclip 的“非空非注释实现行”口径折算。Rust 的三个文件另用 `grep -c "cfg(test)"` 检查，均无内联测试标记。

| 仓库/版本 | 文件 | 实测总行数 | 一手链接 | 说明 |
|---|---|---:|---|---|
| TypeScript `v5.9.3` | `src/compiler/checker.ts` | **53,776** | [raw v5.9.3](https://raw.githubusercontent.com/microsoft/TypeScript/v5.9.3/src/compiler/checker.ts) | 类型检查器核心文件；`main` 分支该路径已 404，故固定到官方 tag |
| Chromium `main` | `third_party/blink/renderer/core/dom/document.cc` | **10,868** | [gitiles](https://chromium.googlesource.com/chromium/src/+/refs/heads/main/third_party/blink/renderer/core/dom/document.cc)（[raw base64](https://chromium.googlesource.com/chromium/src/+/refs/heads/main/third_party/blink/renderer/core/dom/document.cc?format=TEXT)） | Blink DOM 核心实现；基 64 解码后 `wc -l` |
| Linux `master` | `fs/ext4/inode.c` | **8,158** | [raw](https://raw.githubusercontent.com/torvalds/linux/master/fs/ext4/inode.c) | ext4 inode 实现（2026-12-15 `master`） |
| Linux `master` | `mm/memory.c` | **7,865** | [raw](https://raw.githubusercontent.com/torvalds/linux/master/mm/memory.c) | 内存管理核心 |
| Linux `master` | `kernel/fork.c` | **3,417** | [raw](https://raw.githubusercontent.com/torvalds/linux/master/kernel/fork.c) | 进程创建核心 |
| Rust `master` | `compiler/rustc_middle/src/ty/mod.rs` | **2,643** | [raw](https://raw.githubusercontent.com/rust-lang/rust/master/compiler/rustc_middle/src/ty/mod.rs) | rustc 类型系统核心；无 `cfg(test)` |
| Rust `master` | `library/core/src/ptr/mod.rs` | **2,865** | [raw](https://raw.githubusercontent.com/rust-lang/rust/master/library/core/src/ptr/mod.rs) | 标准库核心指针 API；无 `cfg(test)` |
| Rust `master` | `library/std/src/io/mod.rs` | **347** | [raw](https://raw.githubusercontent.com/rust-lang/rust/master/library/std/src/io/mod.rs) | 对照样例：同属 Rust 标准库，也存在较小模块；无 `cfg(test)` |
| Cargo `0.86.0` | `src/cargo/core/resolver/mod.rs` | **1,086** | [raw 0.86.0](https://raw.githubusercontent.com/rust-lang/cargo/0.86.0/src/cargo/core/resolver/mod.rs) | 依赖解析核心；当前 `master` 该路径 404，固定到官方 tag |

**如何解读这些样例（推论）：**

- 它们证明“大型、受尊重的项目一定把所有源文件压在 600 行以内”不符合事实；尤其 Rust 官方自身的 `rustc`/标准库文件就超过 2,000 行，而官方 Clippy 并不对模块行数设限，只提供需显式启用的函数级 100 行 lint（[Clippy](https://rust-lang.github.io/rust-clippy/master/index.html#too_many_lines)）。
- 这些文件往往是高度内聚的核心模块（类型检查器、DOM、内存管理、inode），拆分会带来跨文件跳转和 API/借用边界成本；但反过来说，拥有大文件也不能证明“大文件更好”。
- 存在 347 行的小模块说明同一大型项目里不同职责模块的大小分布很广；用单一数值阈值管理所有模块需要谨慎。

## 7. 实证与理论研究：相关不等于因果，阈值证据薄弱

### 7.1 Koru et al. (IEEE TSE 2009)

- 论文：Koru, El Emam, Zhang, Liu, Wang, “An Investigation into the Functional Form of the Size-Defect Relationship for Software Modules”, *IEEE Transactions on Software Engineering*, 2009，DOI [10.1109/TSE.2008.90](https://doi.org/10.1109/TSE.2008.90)。
- 方法/对象（据摘要）：考察 Mozilla、Cn3d、JBoss、Eclipse 四个大型面向对象产品；摘要称 “Our results consistently revealed a significant effect of size on defect proneness; however, contrary to common intuition, the size-defect relationship took a **logarithmic form**, indicating that **smaller classes were proportionally more problematic than larger classes**.” 摘要还称在 Mozilla 和 Eclipse 中，把 80% 资源投入 100-LOC 类和其余投入 1,000-LOC 类，比相反策略成本效益高两倍以上（[OpenAlex 摘要记录](https://api.openalex.org/works/doi:10.1109/TSE.2008.90)，[该论文页面](https://ieeexplore.ieee.org/document/4693715)）。
- 解读与局限（推论）：这说明“文件越大，总缺陷数越多”与“按比例看大文件更危险”是两回事；大类/大文件的**缺陷密度**可能更低。该研究是观察性研究，对象为特定大型面向对象系统，不能推出“把模块拆到某个行数以下能减少缺陷”。全文页面抓取受限，以上仅依据摘要/元数据。

### 7.2 Yamashita et al. (QRS 2016)

- 论文：Yamashita, McIntosh, Kamei, Hassan, Ubayashi, “Thresholds for Size and Complexity Metrics: A Case Study from the Perspective of Defect Density”, *QRS 2016*，DOI [10.1109/QRS.2016.31](https://doi.org/10.1109/QRS.2016.31)，[PDF 原文](https://posl.ait.kyushu-u.ac.jp/~kamei//publications/Yamashita_QRS2016.pdf)。
- 数据：摘要与正文显示，研究基于 1,000 个开源 Java 项目与 200 多个工业系统，研究按大小/复杂度分组的风险阈值与缺陷密度关系（PDF 第 1 页摘要）。
- 结论（摘要原文要点）：极高风险组文件出现缺陷的概率更高（少数例外），但 “Surprisingly, the defect density was **uniformly lower** in the very high-risk group of files.” 作者解释为“更少代码关联更少缺陷”，但同样数量的代码位于更大、更复杂的文件中，反而比位于更小、更不复杂的文件中关联更少缺陷；因此 “risk thresholds for size and complexity metrics have to be used with caution if at all... the redistribution of Java code into smaller and less complex files may be **counterproductive**.”（[PDF](https://posl.ait.kyushu-u.ac.jp/~kamei//publications/Yamashita_QRS2016.pdf)）
- 解读与局限：这是唯一直接研究“文件大小阈值与缺陷密度”的一手论文，且其结论直接警告阈值拆分可能事与愿违；但同样只覆盖 Java 文件、特定历史数据集与特定阈值方法，不能直接外推到 Rust、Foldclip 或 600 行这个具体数。

### 7.3 Herraiz et al. (ICSOFT 2011)

- 论文：“On the Distribution of Source Code File Sizes”，Herraiz, German, Hassan，SCITEPRESS，2011，DOI [10.5220/0003426200050014](https://doi.org/10.5220/0003426200050014)，[SCITEPRESS 页面](https://www.scitepress.org/PublishedPapers/2011/34262)。
- 结论：测量 Debian GNU/Linux 5.0.2 的大量代码后，发现源文件大小符合 **double Pareto 分布**，“large files are to be found more often than predicted by the lognormal distribution, therefore the previously proposed models underestimate the cost of software.”（[SCITEPRESS 页面](https://www.scitepress.org/PublishedPapers/2011/34262)）
- 解读与局限：说明真实软件中大文件并不罕见，且呈重尾分布；它支持“大文件确实存在且应被计量”，但不是缺陷因果研究，也不能给出任何阈值。

### 7.4 证据综合

- 没有找到任何一手研究支持“600 行（或 600 行非空非注释实现行）”这一具体阈值（以上检索范围内）。
- 现有研究提示：尺寸与缺陷存在统计关联，且大模块往往包含更多绝对缺陷；但缺陷密度、功能内聚、复杂度、领域和语言都会影响结论，**相关不等于因果**，按固定阈值强制拆分可能带来跨文件复杂度、API 边界成本与内聚性下降（[Koru 摘要](https://api.openalex.org/works/doi:10.1109/TSE.2008.90)、[Yamashita 原文](https://posl.ait.kyushu-u.ac.jp/~kamei//publications/Yamashita_QRS2016.pdf)）。
- 因此，从实证证据出发只能得到“模块大小值得关注、应结合职责内聚和复杂度判断”这类定性建议，**不能推出一个可辩护的 600 行硬数字**（推论）。

## 8. 综合：顶尖实践者到底怎么做？

从一手来源可归纳出四种做法，而不是一个统一数字：

1. **官方语言风格指南基本不管文件/模块总行数。** 它们管行宽（80/100）和函数可读性，而且函数长度通常是软指导、明确“无硬限制”：Google C++/Python/TS 的“约 40 行”、Linux 的“一两个屏幕”、Go 的“不设 N 行规则、不要数行数”（[C++](https://google.github.io/styleguide/cppguide.html)、[Python](https://google.github.io/styleguide/pyguide.html)、[TS](https://google.github.io/styleguide/tsguide.html)、[Linux](https://www.kernel.org/doc/html/latest/process/coding-style.html)、[Go Review](https://go.dev/wiki/CodeReviewComments)）。
2. **少数风格指南只给软性文件大小提醒。** Kotlin 说文件大小保持合理、“不超过几百行”，同时鼓励语义相关的声明放在同一文件（[Kotlin](https://kotlinlang.org/docs/coding-conventions.html)）；这是一个软性经验法则，不是硬阈值。
3. **需要自动化的组织使用可配置的 linter 规则，但阈值各不相同，且常需显式启用。** ESLint 300、Sonar 750/1000、Checkstyle 2000、RuboCop 100（且计划默认禁用）、Clippy 只查函数 100 且默认 `allow`；PMD 甚至移除行数规则改 NCSS（[ESLint](https://eslint.org/docs/latest/rules/max-lines)、[Sonar](https://sonarcloud.io/api/rules/show?key=java:S104&organization=sonarsource)、[Checkstyle](https://checkstyle.org/checks/sizes/filelength.html)、[RuboCop](https://github.com/rubocop/rubocop/blob/master/config/default.yml)、[Clippy](https://rust-lang.github.io/rust-clippy/master/index.html#too_many_lines)、[PMD 7 notes](https://docs.pmd-code.org/pmd-doc-7.0.0/pmd_release_notes.html)）。生态没有出现“600 行”这一共同默认值。
4. **代码评审层面控制的是变更大小。** Google 工程实践主张小 CL（约 100 行合理、1000 行通常过大、由 reviewer 判断、还考虑文件数），并强调自包含的单一改动（[Google Small CLs](https://google.github.io/eng-practices/review/developer/small-cls.html)）。

### 600 行硬 CI 门禁常见吗？

**基于本次调研（推论）：不常见，且没有一手来源背书。**

- 在本次检查的官方语言指南、官方 linter 默认值与第一方工程指导中，**没有任何一处规定 600 行硬上限**；Kotlin 的“几百行”是软性、非精确的，且没有 CI 失败含义（[Kotlin](https://kotlinlang.org/docs/coding-conventions.html)）。
- 文件级 linter 默认值分布在 100～2000，600 只是落在宽泛区间内，无法从默认值推导出“600 是行业标准”；Sonar Java 的 750 最接近，但它是可配置的 `CODE_SMELL` 规则值，不是语言规范（[ESLint](https://eslint.org/docs/latest/rules/max-lines)、[Checkstyle](https://checkstyle.org/checks/sizes/filelength.html)、[Sonar](https://sonarcloud.io/api/rules/show?key=java:S104&organization=sonarsource)、[RuboCop](https://github.com/rubocop/rubocop/blob/master/config/default.yml)）。
- 没有任何依据表明 600 行硬门禁“错误”——它只是一个**本地治理选择**；但如果说它“符合顶尖专业人士的普遍做法”或“有行业证据支持”，则与本次一手资料不符（推论）。
- 另外，Foldclip 提议的“非空非注释实现行、排除测试”口径也不是主流工具的默认口径：ESLint 默认把空行和注释都算入，除非开启 `skipBlankLines`/`skipComments`；Checkstyle `FileLength` 没有跳过注释/空行的选项；RuboCop 默认 `CountComments: false`，但仍有 `CountAsOne` 等其他折叠规则；Sonar 用文件行数配置（[ESLint](https://eslint.org/docs/latest/rules/max-lines)、[Checkstyle](https://checkstyle.org/checks/sizes/filelength.html)、[RuboCop](https://docs.rubocop.org/rubocop/latest/cops_metrics.html)）。自定义口径可以更贴近实现规模，但更需要自我定义和维护。

## 9. 证据与推论/意见的明确分离

### 9.1 可直接核验的事实（证据）

1. Google C++、Python、TypeScript 官方指南对函数长度的措辞都是“无硬限制，超过约 40 行考虑拆分”，没有文件/模块行数上限；Google Java 在本次检查的大小相关规则中只列了列宽 100（未发现文件/模块行数上限）；Google Go/Effective Go/Go Review 明确不设固定行宽或函数行数规则（[C++](https://google.github.io/styleguide/cppguide.html)、[Python](https://google.github.io/styleguide/pyguide.html)、[TS](https://google.github.io/styleguide/tsguide.html)、[Java](https://google.github.io/styleguide/javaguide.html)、[Go Style](https://google.github.io/styleguide/go/guide)、[Effective Go](https://go.dev/doc/effective_go)、[Go Review](https://go.dev/wiki/CodeReviewComments)）。
2. Rust 官方风格指南规定最大行宽 100，rustfmt 默认 `MaxWidth=100`；Rust 官方 Clippy 没有模块/文件长度 lint，`too_many_lines` 只针对函数且默认阈值 100、`pedantic allow`（[Rust Style Guide](https://doc.rust-lang.org/nightly/style-guide/)、[rustfmt 源码](https://github.com/rust-lang/rustfmt/blob/master/src/config/options.rs)、[Clippy](https://rust-lang.github.io/rust-clippy/master/index.html#too_many_lines)、[Clippy 配置源码](https://github.com/rust-lang/rust-clippy/blob/master/clippy_config/src/conf.rs)）。
3. Microsoft Pragmatic Rust Guidelines、Rust API Guidelines、Swift API Design Guidelines 中未发现文件/模块行数上限（[MS](https://microsoft.github.io/rust-guidelines/print.html)、[Rust API](https://rust-lang.github.io/api-guidelines/)、[Swift](https://www.swift.org/documentation/api-design-guidelines/)）。
4. Linux 内核官方风格指南只规定行宽偏好 80 和函数应短、约 1～2 屏、与复杂度成反比，未规定文件/模块总行数（[Linux](https://www.kernel.org/doc/html/latest/process/coding-style.html)）。
5. Kotlin 官方约定提到文件大小应“保持合理（不超过几百行）”，是软性措辞；PEP 8 只规定行宽 79（团队可至 99），未规定文件长度（[Kotlin](https://kotlinlang.org/docs/coding-conventions.html)、[PEP 8](https://peps.python.org/pep-0008/)）。
6. 各 linter 的默认值分别是：ESLint `max-lines` 300，`max-lines-per-function` 50；Checkstyle `FileLength` 2000，`MethodLength` 150（`countEmpty=true`）；RuboCop `ClassLength`/`ModuleLength` 100、`MethodLength` 10、`BlockLength` 25，且默认配置注释与文档称计划在下个主版本默认禁用长度 cops；Sonar S104 Java 750 / Python 1000 / Go 750，`CODE_SMELL`/MAJOR；PMD 当前无 Java FileLength，7.0.0 删除 ExcessiveClassLength/ExcessiveMethodLength 并用 `NcssCount`（[ESLint](https://eslint.org/docs/latest/rules/max-lines)、[ESLint fn](https://eslint.org/docs/latest/rules/max-lines-per-function)、[Checkstyle](https://checkstyle.org/checks/sizes/filelength.html)、[Checkstyle method](https://checkstyle.org/checks/sizes/methodlength.html)、[RuboCop](https://github.com/rubocop/rubocop/blob/master/config/default.yml)、[Sonar](https://sonarcloud.io/api/rules/show?key=java:S104&organization=sonarsource)、[PMD notes](https://docs.pmd-code.org/pmd-doc-7.0.0/pmd_release_notes.html)）。
7. Google Small CLs 的 100/1000 行数字指的是 CL 变更大小，不是文件大小；无硬规则，由 reviewer 判断且考虑文件数（[Google](https://google.github.io/eng-practices/review/developer/small-cls.html)）。
8. Koru 2009 摘要称尺寸—缺陷关系为对数形式，小类按比例更有问题；Yamashita 2016 摘要称极高风险组缺陷概率更高但缺陷密度一致更低，阈值应谨慎甚至不用，重新分配代码到更小文件可能适得其反；Herraiz 2011 摘要称源文件大小呈 double Pareto，大文件比 lognormal 预测更常见（[OpenAlex](https://api.openalex.org/works/doi:10.1109/TSE.2008.90)、[Yamashita PDF](https://posl.ait.kyushu-u.ac.jp/~kamei//publications/Yamashita_QRS2016.pdf)、[SCITEPRESS](https://www.scitepress.org/PublishedPapers/2011/34262)）。
9. 实测大型代码库存在远超 600 行的文件：TypeScript checker.ts 53,776、Chromium document.cc 10,868、Linux inode.c 8,158、Rust ty/mod.rs 2,643、Rust core ptr/mod.rs 2,865、Cargo resolver/mod.rs 1,086；Rust std io/mod.rs 为 347 行（[TypeScript](https://raw.githubusercontent.com/microsoft/TypeScript/v5.9.3/src/compiler/checker.ts)、[Chromium](https://chromium.googlesource.com/chromium/src/+/refs/heads/main/third_party/blink/renderer/core/dom/document.cc)、[Linux](https://raw.githubusercontent.com/torvalds/linux/master/fs/ext4/inode.c)、[Rust](https://raw.githubusercontent.com/rust-lang/rust/master/compiler/rustc_middle/src/ty/mod.rs)、[Rust ptr](https://raw.githubusercontent.com/rust-lang/rust/master/library/core/src/ptr/mod.rs)、[Cargo](https://raw.githubusercontent.com/rust-lang/cargo/0.86.0/src/cargo/core/resolver/mod.rs)、[Rust io](https://raw.githubusercontent.com/rust-lang/rust/master/library/std/src/io/mod.rs)）。
10. 在本次检查的一手来源中，没有找到任何规定“600 行硬上限”或“600 行非空非注释实现行硬上限”的条款/默认值（这是检索结论，范围见文末；不等于证明世上不存在此类内部规范）。

### 9.2 推论、判断与意见（非证据）

- **[推论]** 600 是一个局部的、经验性的、可调整的阈值，而不是从语言规范或实证研究推导出的常数。若 Foldclip 把它设为硬失败，应明确承认这是团队治理选择，而不是引用行业标准。
- **[推论]** 因为官方指南和 linter 阈值差异巨大（文件级 100～2000、函数级 10～150），600 行硬门禁在顶尖项目中**不常见**；本次一手调研没有为“600 行硬门禁是行业通行做法”提供支持。
- **[推论]** 实证研究不支持“拆分到更小行数必然改善质量”；反过来也没有证据证明“大文件更好”。更一致的结论是：文件大小与缺陷存在统计相关，但缺陷密度、职责内聚、复杂度、变更历史与语言特性会改变结论，因此单一数值阈值只能作为启发式信号，不能当作质量因果律（[Koru](https://api.openalex.org/works/doi:10.1109/TSE.2008.90)、[Yamashita](https://posl.ait.kyushu-u.ac.jp/~kamei//publications/Yamashita_QRS2016.pdf)）。
- **[意见]** 对 Foldclip 这种“判断调用（judgement call）”已有的规则，把它升级为 CI 硬失败可能会促使作者为了过线而机械拆文件（甚至拆出内聚性更差的碎片模块），这与 Kotlin 鼓励语义相关声明放同一文件、Go 反对数行数、Yamashita 关于重新分配可能适得其反的提醒相冲突（[Kotlin](https://kotlinlang.org/docs/coding-conventions.html)、[Go Review](https://go.dev/wiki/CodeReviewComments)、[Yamashita](https://posl.ait.kyushu-u.ac.jp/~kamei//publications/Yamashita_QRS2016.pdf)）。这是一项基于原则和间接证据的判断，不是直接实验结论。
- **[意见]** 600 对一个小型项目的本地约定而言未必“太严”或“有害”；问题在于把它包装成普遍规则或用 CI 阻断来强制执行。如果团队确实想降低单文件认知负担，保留软规则并在评审中看职责/复杂度，比数字本身更重要。

## 10. 对 Foldclip 的可选方案（建议，非事实）

以下方案均为基于上述证据的**建议/意见**，不是一手来源规定：

### 方案 A（最贴近主流指南）：保留 600 为软性拆分信号，不做 CI 硬失败

- 保留 [`CODING_STANDARDS.md`](../../CODING_STANDARDS.md#module-sizing--test-layering) 的判断调用规则，明确“约 600 行实现代码（不含测试）时考虑拆分，但拆分应优先基于职责内聚/可读性，而非机械过线”。
- 依据：Google C++/Python/TS 的 40 行函数指导明确“no hard limit”；Linux 用“一两个屏幕”且与复杂度成反比；Kotlin 只说“几百行”；Go 明确反对数行数（[C++](https://google.github.io/styleguide/cppguide.html)、[Python](https://google.github.io/styleguide/pyguide.html)、[TS](https://google.github.io/styleguide/tsguide.html)、[Linux](https://www.kernel.org/doc/html/latest/process/coding-style.html)、[Kotlin](https://kotlinlang.org/docs/coding-conventions.html)、[Go Review](https://go.dev/wiki/CodeReviewComments)）。
- 风险（推论）：没有自动提醒，可能让个别模块持续膨胀；可以通过评审关注或非阻断度量缓解。

### 方案 B（需要自动化时）：用非阻断信号，优先函数级官方 lint

- CI 中把超限作为**警告/报表**而非失败：可以把 Clippy `too_many_lines` 显式启用为 warn（默认阈值 100 是函数/方法级，可配置），并对模块实现行数用脚本输出趋势但设置 `continue-on-error`/非阻断（[Clippy](https://rust-lang.github.io/rust-clippy/master/index.html#too_many_lines)）。
- 优点：获得数据与提醒，不制造“为过线而拆分”的硬压力；符合 RuboCop 社区对长度 cops 的反弹、PMD 从 LoC 转向 NCSS 的方向，以及 Yamashita 对阈值的警告（[RuboCop](https://github.com/rubocop/rubocop/blob/master/config/default.yml)、[PMD](https://docs.pmd-code.org/pmd-doc-7.0.0/pmd_release_notes.html)、[Yamashita](https://posl.ait.kyushu-u.ac.jp/~kamei//publications/Yamashita_QRS2016.pdf)）。
- 注意：Clippy 的 `too_many_lines` 默认 100 行是**函数**限制，不是模块限制；如果只想观察大模块，需要自定义统计脚本，且统计口径（是否跳过空行/注释/测试）要在脚本和文档中明确。

### 方案 C（若团队坚持硬门禁）：把本地约定说清楚、限定范围并定期复盘

- 明确写出“600 非空非注释实现行”是**Foldclip 本地约定**，不是语言规范或实证阈值，并解释为什么选 600（例如当前 crate 的模块分布、团队偏好）。
- 只对**新增/本次修改越线的模块**做门禁或采用 ratchet（允许存量文件保持现状、新增代码不得增加），避免一次性大规模机械拆分；为确有内聚理由的大模块提供书面例外/allowlist。
- 复盘指标：拆分后模块间依赖/公开 API 复杂度、review 认知负担、Bug/回归是否下降；如果无法证明收益，应回到软信号。依据：Google 小 CL 指南强调改动应自包含且有意义而非机械；Yamashita 提醒重新分配可能反效果；Kotlin 鼓励语义相关声明同文件（[Google](https://google.github.io/eng-practices/review/developer/small-cls.html)、[Yamashita](https://posl.ait.kyushu-u.ac.jp/~kamei//publications/Yamashita_QRS2016.pdf)、[Kotlin](https://kotlinlang.org/docs/coding-conventions.html)）。
- 这是治理设计意见，不是本次调研能证明有效的方案；需要团队自行做成本收益判断。

### 方案 D（与文件大小分开）：用变更大小管理评审负担

- 在 PR 评审规范中使用 Google Small CLs 的思想：一个 PR 聚焦一个自包含改动，通常约 100 行合理、过大时拆分，并注意跨文件数量；这解决的是 review 负担，不需要和“单文件 600 行”绑定（[Google Small CLs](https://google.github.io/eng-practices/review/developer/small-cls.html)）。
- 这是第一方工程指导的直接应用；同样不是文件大小规则。

**推荐组合（意见）：** 方案 A + 方案 D 为主，若确需自动化再叠加方案 B 的非阻断提醒；方案 C 仅在团队明确愿意承担硬门槛成本、并建立例外与复盘机制时考虑。是否采用 600 作为软阈值本身属于团队判断；本次调研只能说明它**没有外部一手证据背书，也不是行业通行的硬门禁**。

## 11. 来源核验、不可访问项与不确定项

- **核验方式**：2026-12-15 直接抓取上述 URL 的 HTML/raw 内容并检索关键段落；linter 阈值与代码库行数均从文档/源码/原始文件实测。除下列限制外，引用的来源页面均返回 HTTP 200 且内容与描述一致。
- **Koru et al. 2009 全文**：DOI 页面指向 IEEE Xplore（[https://doi.org/10.1109/TSE.2008.90](https://doi.org/10.1109/TSE.2008.90)）；命令行抓取 [IEEE 页面](https://ieeexplore.ieee.org/document/4693715) 返回空/202，**未能直接核对论文全文**，本笔记只引用其摘要与元数据（[OpenAlex 记录](https://api.openalex.org/works/doi:10.1109/TSE.2008.90)）。论文详细方法/统计模型未独立复核。
- **SonarQube 规则网页**：[rules.sonarsource.com 的 Java S104 页面](https://rules.sonarsource.com/java/RSPEC-104/) 返回 200，但为需登录/JavaScript 渲染的 SPA，未直接提取正文；默认阈值、severity、type 通过 SonarCloud 官方公开 API 核实（[java](https://sonarcloud.io/api/rules/show?key=java:S104&organization=sonarsource)、[python](https://sonarcloud.io/api/rules/show?key=python:S104&organization=sonarsource)、[go](https://sonarcloud.io/api/rules/show?key=go:S104&organization=sonarsource)）。不同 Sonar 版本/Quality Profile 可能覆盖默认值。
- **TypeScript / Cargo 当前 `main`/`master` 路径变化**：`microsoft/TypeScript` 当前 `main` 分支的 `src/compiler/checker.ts` 与 `rust-lang/cargo` 当前 `master` 的 `src/cargo/core/resolver/mod.rs` 返回 404，因此行数样例分别固定到官方标签 `v5.9.3` 与 `0.86.0`；这两个 URL 均返回 200 并已实测行数。其他样例使用 `master`/`main` 默认分支的 raw URL，访问日期为 2026-12-15。
- **Clippy 直接单 lint 页面**：`https://clippy.rust-lang.org/master/lints/too_many_lines.html` 返回 404，因此只引用官方 lint 索引锚点 [too_many_lines](https://rust-lang.github.io/rust-clippy/master/index.html#too_many_lines) 与配置源码，二者均核实了 100 默认值和 `pedantic allow` 标记。
- **PMD 旧版 4.2.5 文档**：使用 [旧版文档](https://pmd.sourceforge.io/pmd-4.2.5/rules/codesize.html) 只用于说明历史默认值（`ExcessiveClassLength` 1000），当前状态以 [PMD 7.0.0 release notes](https://docs.pmd-code.org/pmd-doc-7.0.0/pmd_release_notes.html) 和 [当前 Java Design 规则页](https://pmd.github.io/pmd/pmd_rules_java_design.html) 为准。
- **“未发现文件/模块行数规则”的表述**：对于 Google C++/Java/Python/TS/Shell/Go、Rust API Guidelines、Rust Style Guide、Microsoft Rust Guidelines、Effective Go、Linux、PEP 8、Swift API Design Guidelines，这是基于对抓取到的当前官方页面做全文/关键词检索后的**未发现**，不等于该文档历史上从未讨论过；引用时按“本次核验的当前版本未规定”理解。Swift 页面使用 `curl --compressed` 确认正文并检索关键词。
- **大文件行数口径**：表中行数为 `wc -l` 总行数（含空行、注释），且未对 Chromium/Linux/TypeScript 做测试代码排除；Rust 三个文件经 `grep -c "cfg(test)"` 为 0。它们仅用于反驳“顶尖项目都 <600 行”，不能直接换算为 Foldclip 的“非空非注释实现行”数量。

## 12. 一句话给决策者的结论

**没有权威一手规范规定 600 行模块硬上限；官方语言指南通常不管文件行数（Kotlin 仅给“几百行”的软提醒），文件级 linter 默认值分散在 300/750/1000/2000 且均可配置，RuboCop 还计划默认关闭长度规则；Google 的“100 行”是变更大小而非文件大小；实证研究明确警告按行数阈值拆分可能适得其反。把 600 保留为 Foldclip 的软性拆分信号是稳妥且最接近主流实践的；把它做成 CI 硬失败缺乏一手依据，也相当少见。**
