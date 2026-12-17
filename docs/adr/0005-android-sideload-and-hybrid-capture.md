# Android 侧载优先分发与混合剪贴板采集

Status: Accepted

> **实现状态**：Android 客户端目前处于规划中，尚未实现；本 ADR 记录后续 Android 客户端的设计决策。

Android 端优先通过 GitHub Releases APK 与 F-Droid 分发，申请 `MANAGE_EXTERNAL_STORAGE` 权限让 Rust 核心直接以原生 POSIX 路径读写并监听 **Sync Folder**；剪贴板采集采用“前台自动捕获 + 快捷磁贴 + 系统分享 + 可选悬浮窗 + 可选 Shizuku 后台监听”的混合方案。

## Considered Options

- **仅上架 Google Play 并依赖 SAF（Storage Access Framework）**：Google Play 严格限制全文件访问权限，而 SAF 无法把真实目录路径交给 Rust 核心做高效原生 IO 与 `inotify` 监听。
- **强依赖 Shizuku 或 Root 才能使用**：普通用户激活门槛过高，无法做到下载即用。

## Consequences

- 与 Syncthing / Git 目录互通顺畅，核心层无需维护两套差异化的文件访问适配。
- 普通用户无需额外权限工具即可通过前台回切、下拉磁贴和系统分享完成日常采集；进阶用户开启可选 Shizuku 模块即可获得无感后台自动监听。
