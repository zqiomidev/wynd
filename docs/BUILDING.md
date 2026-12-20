# 构建指南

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

## 打包与部署脚本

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
| `docs/` | 产品、使用、构建、架构与风险文档 |
| `scripts/` | 构建打包脚本 `build.ps1` 与图标生成脚本 `gen_icon.py` |
| `.github/workflows/` | CI（fmt/clippy/test/打包）与 tag 触发的 Release 工作流 |

## 版本与元数据单一来源

项目名称、版本号、描述、作者、许可证与仓库地址统一维护在根 `Cargo.toml`：
`[workspace.package]` 与 `[workspace.metadata.project]`。各 crate 通过 `workspace = true` 继承，
Rust 代码通过 `wynd_core::meta` 读取，GUI 的 Windows 版本资源由 `build.rs` 动态生成，
`scripts/build.ps1` 与 GitHub Actions 通过 `cargo metadata` 解析；请勿在其他代码或文档中硬编码版本号。
