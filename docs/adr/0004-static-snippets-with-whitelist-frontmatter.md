# 纯静态片段与白名单 Frontmatter 解析

Status: Accepted

**Snippet** 正文坚持 100% 纯静态原样粘贴，不解析任何动态占位符（如 `{{date}}`）；当且仅当文件首行与闭合行均为 `---` 且中间 YAML Mapping 的全部顶层键均属于 Foldclip 白名单（`title`、`order`、`enabled`、`foldclip`）时，才剥离元数据头，否则整篇文件作为粘贴正文。

## Considered Options

- **内置模板变量语法**：会误伤包含花括号的代码模板（如 Mustache、JSX、Ansible、Shell 变量），增加转义心智负担。
- **无条件解析 YAML Frontmatter**：本身以 `---` 开头的 Markdown 文章模板、YAML 配置或分隔线文本会被错误截断。

## Consequences

- 代码、命令与自带任意 Frontmatter 的 Markdown 模板均可安全存为 **Snippet**，粘贴结果逐字节可预期。
- 通过内置编辑器保存 **Snippet** 时，若无额外标题别名或禁用需求，默认不写入 Frontmatter，保持 `.md` 文件纯净。
