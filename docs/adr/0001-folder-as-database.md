# 文件夹即数据库（Folder-as-Database）

Status: Accepted

Foldclip 将用户指定的 **Sync Folder** 作为唯一的持久数据源，**Clip**、**Snippet** 与跨端配置均以可读的纯文件落盘；**Local Cache**（SQLite FTS5 搜索索引与缩略图）和本机偏好设置则严格隔离在本机应用目录中，绝不写入 **Sync Folder**。

## Considered Options

- **直接同步 SQLite 数据库**：跨设备并发写入必然触发二进制文件损坏或 Syncthing 冲突副本，难以恢复。
- **自建云端同步服务**：引入账号体系、服务器运维成本与隐私顾虑，用户失去对数据的直接控制权。

## Consequences

- 任意第三方同步工具（Syncthing、Git、网盘）均可直接完成跨端同步，无需专有服务端。
- 用户可在 Finder、文件管理器或外部编辑器中直接查看、增删和备份所有数据，文件变更由核心引擎通过 **Reconcile** 实时吸收。
- 本机 **Local Cache** 损坏或缺失时，可直接从 **Sync Folder** 全量重建，零数据丢失风险。
