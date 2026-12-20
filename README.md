# Wynd

Windows 平台 NFS 服务端管理工具。一个 `wynd_core` 库承载全部业务与协议抽象，
外加三个薄外壳：常驻服务 `wynd-daemon.exe`、命令行 `wynd.exe`、图形界面 `wynd-gui.exe`。
采用 **daemon-first / 内核-外壳分离** 架构：daemon 是状态唯一权威，CLI 与 GUI 都是走
loopback IPC 的薄客户端，行为一致。

[![CI](https://github.com/zqiomidev/wynd/actions/workflows/ci.yml/badge.svg)](https://github.com/zqiomidev/wynd/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/zqiomidev/wynd)](https://github.com/zqiomidev/wynd/releases/latest)
[![License: MITNC-1.0](https://img.shields.io/badge/License-MITNC--1.0-red.svg)](LICENSE)

> **NFSv3 真实服务端**：TCP，NFSv3 + MOUNTv3 + 可选 PORTMAPv2，基于 vendored `wynd_nfs`，
> 面向 Linux/Unix 客户端导出 Windows 目录；审计日志与 chmod 元数据来自真实客户端访问。
> 挂载命令自动附带 `port=`/`mountport=`，不依赖 rpcbind；NFSv4 仅保留协议扩展点，尚未实现。

## 主要特性

- **真实 NFSv3 服务端**：多导出、读写文件/目录、rename、删除、符号链接、truncate、时间戳。
- **访问控制**：每个导出可设只读、IPv4 CIDR 白名单；拒绝访问写入审计日志。
- **chmod 元数据**：客户端 `chmod` 以 NFS mode 持久化（sled / 防抖 JSON），重启后经 GETATTR 恢复；
  文件删除/覆盖时自动失效旧记录，不混入审计日志存储。
- **审计日志**：记录时间、客户端 IP、导出路径、操作、结果；支持环形上限、按大小/按天轮转、
  编号切片（`audit.log.1…N`）与历史份数自动清理；`daemon.out.log` 同样自动切片；支持实时流与导出。
  GUI 操作页的「访问日志」按客户端 IP 汇总展示访问者，完整逐操作明细在审计日志中查看。
- **双入口同源**：GUI（eframe/egui）与 CLI（`--json` + 标准退出码）通过 loopback IPC 管理同一个 daemon。
- **免安装便携**：解压即用、删目录即卸载；支持开机自启（HKCU Run）与系统托盘。
- **协议可扩展**：`NfsProtocolBackend` trait + `ProtocolFactory`，新增 NFS 版本不改 CLI/GUI。

## 下载与运行

从 [Releases](https://github.com/zqiomidev/wynd/releases) 下载 `Wynd-<version>.zip`（版本号见最新 Release）并解压：

```
Wynd\
├── bin\wynd.exe      CLI（加进 PATH 后命令名就是 wynd）
├── wynd-gui.exe      GUI
├── wynd-daemon.exe   后台服务
├── data\             运行期状态（删掉 = 重置）
├── share\            默认导出根 → /share
├── README.md
└── LICENSE
```

启动 GUI（会自动拉起后台 daemon）：

```powershell
.\wynd-gui.exe
```

或只用 CLI（无需管理员）：

```powershell
.\bin\wynd.exe env install     # 把 bin\ 加入用户 PATH，之后可直接敲 wynd
wynd daemon start              # 启动 daemon 与 NFS 服务
wynd status --json
wynd export add D:\data /data --ro --allow 192.168.1.0/24 --json
wynd logs stream
```

完整命令见 [CLI 参考](docs/CLI.md)。

## 客户端挂载

Linux 客户端需要安装 `nfs-common`（Debian/Ubuntu：`sudo apt install nfs-common`）。
GUI 生成的挂载命令已自动带上 `port=` 与 `mountport=`，例如：

```bash
sudo mkdir -p /mnt/nfs
sudo mount -t nfs -o vers=3,nolock,proto=tcp,port=2049,mountport=2049 10.0.0.2:/share /mnt/nfs
```

- 请放行 Windows 防火墙入站 TCP `2049`（如需不传端口参数的 `mount.nfs` / `showmount -e`，
  另放行 TCP/UDP `111`；服务会在 111 上尽力提供 PORTMAPv2，绑定失败不影响 NFS）。
- WSL2 访问 Windows 主机时，使用 WSL 内默认网关地址（`ip route show default` 的网关）或主机局域网 IP，
  例如 `172.19.32.1:/share`。
- 项目已在 WSL2 Ubuntu 24.04 中用真实 `mount -t nfs` 验证读写、大文件、目录分页、rename、
  truncate、时间戳、chmod 元数据持久化/失效、只读导出、CIDR 拒绝、PORTMAP 与 `showmount -e`。

## 从源码构建

```powershell
cargo build --release --workspace          # 或 .\scripts\build.ps1 -Package 一键打包
.\target\release\wynd-gui.exe
```

质量门禁（CI 在 `windows-latest` 上执行相同检查，工作流固定 Rust `1.98.1` 以避免 lint 漂移）：

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

`scripts/build.ps1` 可一键执行构建 + 门禁 + 打包/部署：

```powershell
.\scripts\build.ps1                              # debug 构建 + 门禁
.\scripts\build.ps1 -Release                     # release 构建 + 门禁
.\scripts\build.ps1 -Package                     # release + 门禁 + dist\Wynd-<version>.zip 与 sha256
.\scripts\build.ps1 -Install                     # 部署到默认目录 D:\Apps\Dev\Wynd 并建快捷方式
.\scripts\build.ps1 -Install -DeployDir D:\My\Wynd   # 部署到自定义目录
.\scripts\build.ps1 -Install -NoShortcuts        # 部署但不建快捷方式
```

执行策略：本地脚本需 `RemoteSigned`（`Set-ExecutionPolicy -Scope CurrentUser RemoteSigned`）；
或单次绕过：`powershell -ExecutionPolicy Bypass -File .\scripts\build.ps1`。

## 仓库结构

| 路径 | 说明 |
|---|---|
| `crates/core` | 纯业务库：协议抽象、NFSv3 后端、导出/元数据/审计/IPC/进程生命周期 |
| `crates/nfs` | vendored `wynd_nfs`（基于 nfsserve 0.11.0，BSD-3-Clause）NFSv3/MOUNTv3 线协议 |
| `crates/daemon` | 常驻服务，托管 core 状态并暴露 IPC |
| `crates/cli` | 命令行薄壳（`wynd.exe`） |
| `crates/gui` | eframe/egui 图形界面（`wynd-gui.exe`） |
| `docs/` | SPEC、ARCHITECTURE、CLI、RISKS 文档 |
| `scripts/` | 构建打包脚本 `build.ps1` 与图标生成脚本 `gen_icon.py` |
| `.github/workflows/` | CI（fmt/clippy/test/打包）与 tag 触发的 Release 工作流 |

## 文档

- [SPEC.md](docs/SPEC.md) — 产品需求、边界与验收要点
- [ARCHITECTURE.md](docs/ARCHITECTURE.md) — 架构分层、协议扩展、IPC、进程生命周期、CI/发布
- [CLI.md](docs/CLI.md) — 命令行完整参考、退出码与环境变量
- [RISKS.md](docs/RISKS.md) — 已知限制、平台差异与技术风险
- [AGENTS.md](AGENTS.md) — 面向开发 Agent 的角色、规则与交付清单

## 版本与元数据单一来源

项目名称、版本号、描述、作者、许可证与仓库地址统一维护在根 `Cargo.toml`：
`[workspace.package]` 与 `[workspace.metadata.project]`。各 crate 通过 `workspace = true` 继承，
Rust 代码通过 `wynd_core::meta` 读取，GUI 的 Windows 版本资源由 `build.rs` 动态生成，
`scripts/build.ps1` 与 GitHub Actions 通过 `cargo metadata` 解析；请勿在其他代码或文档中硬编码版本号。

## 许可证

项目代码采用 [MIT + NO CLAUDE License (MITNC-1.0)](LICENSE)（source-available，非 OSI 开源协议定义）。
协议保留 MIT 的宽松授权，但明确排除 Anthropic, PBC 及其关联方、Claude / Claude Code 等产品与内部研究模型。

`crates/nfs`（`wynd_nfs`）基于 [nfsserve](https://github.com/huggingface/nfsserve) 0.11.0 修改，
保留其 BSD-3-Clause 许可证，见 [crates/nfs/LICENSE](crates/nfs/LICENSE)。
