# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [1.0.1] - 2026-12-20

### Added

- 新增 `log_keep_files` 配置项（默认 7，合法范围 1–100）及 GUI 配置页「历史日志」选项（3 / 5 / 7 / 14 份）。
- 新增公共日志轮转模块 `wynd_core::logrotate`：`audit.log` 编号切片为 `audit.log.1…N` 并自动清理超出份数的旧文件；
  `daemon.out.log` 同样编号切片并保留最近 2 份。
- GUI 导出的 `audit-export-*.log` 自动保留最近 10 份。
- 新增文档 [docs/USAGE.md](docs/USAGE.md)（使用、挂载、WSL2、防火墙、日志位置）与
  [docs/BUILDING.md](docs/BUILDING.md)（构建、门禁、打包部署、元数据单一来源）。
- 新增本 `CHANGELOG.md`，Release 工作流自动提取对应版本章节生成 GitHub Release 说明。

### Changed

- 项目许可证由 MIT 切换为 [MIT + NO CLAUDE License (MITNC-1.0)](LICENSE)（source-available，非 OSI 开源定义）；
  Cargo 元数据改用 `license-file = "LICENSE"` 与 `workspace.metadata.project.license-id = "MITNC-1.0"`；
  vendored `crates/nfs` 保留 BSD-3-Clause 许可证。
- GUI 操作页「访问日志」改为按客户端 IP 汇总展示（最近访问时间、访问次数、拒绝次数），
  新访问置顶并实时刷新，不再逐条刷屏；完整逐操作明细仍写入 `audit.log` / `wynd logs stream`。
- GUI 内存优化：系统字体改用 `memmap2` 只读文件映射，关闭 eframe 默认 `accesskit`/`wayland`/`x11` 特性；
  release 实测 Working Set 155.4 → 79.0 MB、Private 150.4 → 76.3 MB。
- 托盘菜单精简为「显示」「关闭」「退出」（退出仍会结束后台服务），原生菜单宽度收窄。
- 精简 README，将使用与构建细节分流到 `docs/USAGE.md`、`docs/BUILDING.md`。
- 工作区版本升级至 1.0.1。

### Fixed

- 修复访问日志不自动刷新：新事件置顶更新，不再因滚动区停留在顶部而看不到新访问。
- 修复日志框滚动条配色错误：终端使用独立深色轨道与滑块配色，不随浅色主题变成白底黑条。
- 修复网卡下拉框打开时左侧边框缺失：显式配置 `widgets.open` 样式，并将页面 `clip_rect` 外扩 2px
  以容纳居中描边。
- 修复托盘「关闭」菜单项无效：菜单回调内同步调用 Win32 `ShowWindow(SW_HIDE)` 隐藏窗口，
  不再依赖下一次 egui tick。
- 修复审计日志轮转只覆盖单个 `.1` 文件的问题：改为编号切片并按配置保留份数自动清理。
- 修复审计轮转配置变更后旧切片残留：重配置时立即清理超出的历史文件。

## [1.0.0] - 2026-12-20

### Added

- 建立 Cargo workspace 架构：`wynd_core` 纯业务库、vendored `wynd_nfs` 线协议、
  `wynd-daemon` 常驻服务、`wynd` CLI 与 `wynd-gui` GUI 三个薄外壳。
- 实现真实 NFSv3 服务端（基于 vendored nfsserve 0.11.0 / BSD-3-Clause）：
  TCP NFSv3 + MOUNTv3 共用监听端口（默认 2049），TCP/UDP 111 尽力提供 PORTMAPv2；
  支持多导出、读写文件/目录、创建/重命名/删除、符号链接、truncate、时间戳、READDIR 分页与 COMMIT。
- 导出级访问控制：独立只读开关与 IPv4 CIDR 白名单，拒绝访问写入审计日志。
- chmod 元数据持久化：sled / 防抖 JSON 双后端，重启后经 GETATTR 恢复；文件删除/覆盖时自动失效，
  与审计日志分离存储；提供统计、列出与清空操作。
- 审计日志：记录时间、客户端 IP、导出路径、操作与结果；内存环形上限、JSONL 文件持久化、
  按大小/按天/不轮转策略、IPC 实时订阅流与 CLI `logs stream`。
- daemon-first 控制面：TCP loopback IPC（默认 19421，绑定失败回退临时端口；`ipc.port` /
  `WYND_IPC_PORT` / `--port` 解析）、单实例命名互斥体、自动拉起、崩溃自愈、干净退出标记、
  优雅停止与有界强制结束、PID 镜像校验。
- GUI（eframe/egui）：操作页（状态指示、网卡选择/刷新、共享目录单选、挂载命令生成与复制、
  访问日志、告警栏）与配置页（导出增删改、NFS 参数、IPC 端口、挂载参数、系统行为、存储策略、
  主题与日志策略），自定义标题栏、无边框缩放、系统托盘、关于页、应用图标与 Windows 版本资源。
- CLI：支持 `--json` 机器输出与标准退出码，覆盖 `status`、`daemon`、`export`、`config`、`logs`、
  `meta`、`env` 子命令及用户 PATH 注册。
- 免安装便携布局：基于可执行文件位置解析根目录（`WYND_HOME` / `bin` 父目录 / exe 目录），
  `build.ps1` 一键构建、门禁、打包（zip + sha256）与部署，HKCU Run 开机自启。
- 元数据单一来源：项目名称、版本、描述、作者、许可证、仓库地址集中在根 `Cargo.toml`，
  经由 `workspace = true`、`wynd_core::meta` 与 GUI `build.rs` 动态生成复用。
- GitHub Actions：CI 执行 fmt / clippy / test / 打包并上传产物；tag 驱动 Release 校验版本并发布
  zip 与 sha256；工作流固定 Rust 1.98.1。
- 在 WSL2 Ubuntu 24.04 中使用真实 `mount -t nfs` 验证读写、大文件、目录分页、rename、truncate、
  时间戳、chmod 持久化/失效、只读导出、CIDR 拒绝、PORTMAP 与 `showmount -e`。
- 项目以 MIT 许可证发布（v1.0.1 起切换为 MITNC-1.0）。

### Fixed

- 文件时间戳设置改用标准库 `std::fs::FileTimes` 与 `File::set_times`，移除 core 对已废弃
  `filetime::set_file_times` 的直接依赖，修复 clippy `-D warnings` 下的 CI 失败，并补充单测。
- 加固审计轮转并发写入（文件锁覆盖检查、轮转与写入），避免并发 appender 互相覆盖句柄。
- 修复保存配置前未同步导出列表、导出弹窗快捷键以及表格滚动残留/列宽排版等 GUI 问题。

### Security

- IPC 单行消息设置 64 KiB 上限，限制本地对端无限增长内存。
- 校验挂载参数与导出路径，规避命令注入。
- EventBus 订阅随连接断开自动回收，限制日志订阅连接数量，避免空闲订阅泄漏。
- 发布构建编译期禁用合成模拟访问事件；daemon 强制结束前校验进程镜像名，避免 PID 复用误杀。

[Unreleased]: https://github.com/zqiomidev/wynd/compare/v1.0.1...HEAD
[1.0.1]: https://github.com/zqiomidev/wynd/compare/v1.0.0...v1.0.1
[1.0.0]: https://github.com/zqiomidev/wynd/releases/tag/v1.0.0
