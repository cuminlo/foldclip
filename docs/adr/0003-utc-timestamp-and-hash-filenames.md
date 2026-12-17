# UTC 时间戳与哈希文件名及置顶物理隔离

Status: Accepted

**History Clip** 采用 `history/YYYY-MM-DD/<HHMMSSmmm>_<hash8>.<ext>` 命名（UTC 日期分目录 + UTC 毫秒时间 + BLAKE3 内容哈希前 8 位），**Pinned Clip** 则独立存放在 `pinned/` 目录中，而非通过 **Sidecar** 元数据字段标记置顶状态。

## Considered Options

- **UUID 文件名 + 文件系统 `mtime` 排序**：`git clone` 或跨设备复制文件会重置 `mtime`，导致历史时序错乱。
- **在 **Sidecar** 或文件名中打置顶标签**：自动清理逻辑需要跨状态过滤，存在误删风险，且用户无法在文件管理器中直接拖放实现置顶。

## Consequences

- 排序完全不依赖易失的文件 `mtime`，即使重新 `git clone` 也能精准还原毫秒级时间线。
- 多设备同一毫秒复制不同内容时哈希不同、绝不撞车；复制相同内容时文件名一致，同步工具可直接幂等合并。
- 自动清理器只需扫描 `history/` 目录，物理上不可能误删任何 **Pinned Clip**；用户把任意文件拖进 `pinned/` 目录即可完成置顶。
