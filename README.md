# Wynd

Windows 平台 NFSv3 服务端管理工具：一个 `wynd_core` 业务库 + 三个薄外壳
（`wynd-daemon.exe` 常驻服务、`wynd.exe` CLI、`wynd-gui.exe` GUI）。
采用 daemon-first 架构，GUI 与 CLI 通过 loopback IPC 管理同一个 daemon，行为一致。

[![CI](https://github.com/zqiomidev/wynd/actions/workflows/ci.yml/badge.svg)](https://github.com/zqiomidev/wynd/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/zqiomidev/wynd)](https://github.com/zqiomidev/wynd/releases/latest)
[![License: MITNC-1.0](https://img.shields.io/badge/License-MITNC--1.0-red.svg)](LICENSE)

## 特性

- **真实 NFSv3 服务端**：TCP，NFSv3 + MOUNTv3 + 可选 PORTMAPv2，支持多导出与完整文件操作。
- **访问控制**：每个导出可设只读与 IPv4 CIDR 白名单，拒绝访问写入审计日志。
- **chmod 元数据**：NFS mode 持久化（sled / 防抖 JSON），重启后恢复，删除/覆盖自动失效。
- **审计日志**：按大小/按天轮转，编号切片并自动清理；GUI 按客户端 IP 汇总展示访问者。
- **双入口同源**：GUI（eframe/egui）与 CLI（`--json` + 标准退出码）共享同一 daemon。
- **免安装便携**：解压即用、删目录即卸载；支持开机自启与系统托盘。
- **协议可扩展**：`NfsProtocolBackend` trait + `ProtocolFactory`，NFSv4 仅保留扩展点。

## 快速开始

从 [Releases](https://github.com/zqiomidev/wynd/releases/latest) 下载 `Wynd-<version>.zip` 解压后直接运行：

```powershell
.\wynd-gui.exe                 # GUI（自动拉起后台 daemon）
```

或只用 CLI（无需管理员）：

```powershell
.\bin\wynd.exe env install     # 把 bin\ 加入用户 PATH
wynd daemon start
wynd status --json
wynd export add D:\data /data --ro --allow 192.168.1.0/24 --json
```

客户端挂载、WSL2、防火墙与日志位置见 [使用指南](docs/USAGE.md)；完整命令见 [CLI 参考](docs/CLI.md)。

## 构建

```powershell
cargo build --release --workspace   # 或 .\scripts\build.ps1 -Package 一键打包
```

详细构建、质量门禁、打包/部署参数见 [构建指南](docs/BUILDING.md)。

## 文档

- [CHANGELOG.md](CHANGELOG.md) — 版本变更记录（Keep a Changelog 格式）
- [USAGE.md](docs/USAGE.md) — 目录布局、启动、客户端挂载、WSL2、防火墙与日志
- [BUILDING.md](docs/BUILDING.md) — 构建、门禁、打包/部署脚本与元数据单一来源
- [CLI.md](docs/CLI.md) — 命令行参考、退出码与环境变量
- [SPEC.md](docs/SPEC.md) — 产品需求、边界与验收要点
- [ARCHITECTURE.md](docs/ARCHITECTURE.md) — 分层架构、协议扩展、IPC、进程生命周期、CI/发布
- [RISKS.md](docs/RISKS.md) — 已知限制、平台差异与技术风险
- [AGENTS.md](AGENTS.md) — 面向开发 Agent 的角色、规则与交付清单

## 许可证

项目代码采用 [MIT + NO CLAUDE License (MITNC-1.0)](LICENSE)（source-available，非 OSI 开源定义）。
`crates/nfs` 基于 nfsserve 0.11.0 修改，保留其 BSD-3-Clause 许可证，见 [crates/nfs/LICENSE](crates/nfs/LICENSE)。
