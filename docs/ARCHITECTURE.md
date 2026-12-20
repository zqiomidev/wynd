# 架构设计

## 1. 总体原则

- **内核-外壳分离**：`wynd_core` 是纯业务库（无 UI / CLI / 进程交互），三个薄外壳围绕它。
- **daemon-first**：daemon 持有配置、导出表、元数据、审计状态，是唯一权威；GUI/CLI 只通过
  IPC 读写，不直接持有状态。GUI 可随时挂接/断开，不影响服务。
- **传输无关**：消息契约在 `core::ipc`，传输实现隔离在 `core/src/ipc.rs`，当前为 TCP
  loopback，可替换为命名管道而不动业务层。

## 2. Cargo workspace 模块

```
crates/
├── core    纯业务库
│   ├── protocol.rs     NfsProtocolBackend trait + ProtocolFactory 工厂 + ModeStore
│   ├── nfs_server/     NFSv3 后端：backend.rs 生命周期、vfs.rs 文件系统适配、portmap.rs rpcbind
│   ├── exports.rs      导出表校验与原子更新
│   ├── bus.rs          事件总线（NfsEvent 分发）
│   ├── metadata.rs     chmod 元数据（sled / 防抖 JSON 双后端）
│   ├── audit.rs        审计日志（环形上限 + 编号切片轮转 + 历史份数清理 + 运行时重配置）
│   ├── ipc.rs          IPC 消息契约 + TCP loopback 传输
│   ├── service.rs      daemon 进程生命周期（探测/拉起/停止/自启）
│   ├── net.rs / mount.rs / config.rs / paths.rs ...
├── nfs      vendored nfsserve 0.11.0（BSD-3-Clause）`wynd_nfs`，NFSv3/MOUNTv3 RPC 线协议
├── daemon   常驻服务：托管 core 状态，暴露 IPC，驱动后端产生事件
├── cli      命令行薄壳：子命令 + --json + 标准退出码
└── gui      eframe/egui 薄壳：操作 / 配置两页 + 弹窗 + 系统托盘
```

## 3. 协议抽象与扩展点

```rust
type EventCallback = Arc<dyn Fn(NfsEvent) + Send + Sync>;

trait NfsProtocolBackend: Send + Sync {
    fn version(&self) -> NfsVersion;
    fn is_running(&self) -> bool;
    fn start(&self, cfg: &ExportConfig) -> Result<(), ServiceError>;
    fn stop(&self) -> Result<(), ServiceError>;
    fn reload_exports(&self, exports: &[ExportItem]) -> Result<(), ServiceError>;
    fn subscribe_events(&self, cb: EventCallback);
    fn attach_mode_store(&self, store: Arc<dyn ModeStore>);
}

trait ModeStore: Send + Sync {
    fn get_mode(&self, export_id: &str, file_index: u64) -> Option<u32>;
    fn invalidate(&self, export_id: &str, file_index: u64);
}
```

- `NfsVersion::V3` 是真实 NFSv3 服务端（`crates/core/src/nfs_server`）：
  - 线协议由 vendored `wynd_nfs`（nfsserve 0.11.0，BSD-3-Clause）实现，扩展了每请求客户端
    IP 传播、多导出 MOUNT/EXPORT、ACCESS 回调、READDIR 分页与 COMMIT。
  - `VfsHandle` 把合成文件句柄映射为 `(export_path, 相对路径)`，每个操作在
    `spawn_blocking` 中执行 Windows 文件系统调用；支持读写/创建/改名/删除/符号链接/时间与大小设置。
  - 每个导出独立执行只读与 CIDR 白名单检查；拒绝事件不带 chmod 详情，避免污染元数据。
  - 监听 `0.0.0.0:<listen_port>`，MOUNTv3 与 NFSv3 共用该端口；另在 TCP/UDP 111 上尽力提供
    PORTMAP v2（绑定失败不影响服务，生成的挂载命令已带 `port=`/`mountport=`）。
  - chmod 写入通过 `ModeStore` 落盘并在 GETATTR 恢复；删除/覆盖时调用 `invalidate` 失效旧记录。
  - V4 已注册占位（`start()` 返回未实现），仍使用 `MockNfsBackend` 仅作扩展点演示。
- 新增协议版本：实现 trait → 注册进 `ProtocolFactory`，CLI/GUI/元数据/审计全部不改。
- 所有事件（access、chmod）经 trait 回调汇入 `EventBus`，统一供审计、元数据与 IPC 订阅者消费。

## 4. IPC 契约

- 传输：**TCP loopback `127.0.0.1`**，零 UAC；分层隔离，可换命名管道。
- 消息：serde JSON + 换行分帧（`core::ipc::{Request, Response}`）。
- 端口：默认 `19421`（低于 Windows 动态端口范围，规避 Hyper-V/WSL/Docker 端口排除导致的
  `WSAEACCES`）；绑定失败自动回退到 OS 临时端口，通过 `data/ipc.port` 与 `WYND_IPC_PORT` 通告。
- 解析优先级：`--port` > `WYND_IPC_PORT` > `data/ipc.port` > 编译默认值。
- 订阅：`Subscribe` 建立长连接推送审计事件；GUI/CLI 断线重连并去重。
- 单实例：每个数据目录一个 daemon（命名互斥体 + 端口探测），冲突退出码 `3`。

## 5. 进程生命周期（`core::service`）

参考 Tailscale / Syncthing / Docker Desktop 的“守护进程 + 薄客户端”模型：

1. **单实例**：daemon 持有数据目录作用域的命名互斥体（`Local\wynd-daemon-<hash>`），
   进程崩溃自动释放，无陈旧锁。
2. **就绪通告**：绑定并完成初始化后才写 `data/ipc.port` 与 `data/daemon.pid`；客户端用真实
   `Status` 请求探测端口，不盲信文件。
3. **自动拉起**：GUI 启动即拉起 daemon；CLI `daemon start` 在 daemon 不存在时拉起并等待就绪
   （8s 超时，失败附 `daemon.out.log` 尾部）。
4. **崩溃自愈**：GUI 轮询发现 daemon 意外消失（无干净退出标记）自动重启，并恢复原 NFS 服务状态。
5. **优雅停止 + 有界升级**：先发 IPC `daemon_shutdown` 等刷盘（5s），超时则校验进程镜像名
   后 `TerminateProcess`，最后清理残留文件。
6. **干净退出标记**：`data/daemon.stopped` 区分“故意停止”与“崩溃”，防止 GUI 误重启。
7. **管道安全**：拉起前将自身标准句柄设为不可继承，避免被管道捕获时 daemon 继承写端导致调用方挂起。
8. **开机自启**：HKCU Run `WyndDaemon` = `"<daemon.exe>" --autostart`，无需管理员权限。

## 6. 数据流

```
后端事件 (NfsEvent)
   │  trait 回调
   ▼
EventBus ──► audit.rs        审计缓冲 + 落盘（按级别过滤）
   │
   ├──► metadata/           chmod 元数据持久化（过滤重复、失效检测）
   │
   └──► IPC Subscribe ──► GUI 访问面板（按客户端 IP 汇总，上限 200 个来源）
                      └──► CLI logs stream（完整逐事件流）
```

配置/导出变更：`GUI 表单` / `CLI 子命令` → IPC 请求 → daemon 更新 core 状态并广播 →
另一端轮询/订阅同步。配置项即时生效，文本输入失焦/回车提交。

## 7. 目录布局与路径解析

免安装布局与根目录解析顺序见 [README](../README.md) 与 [SPEC](SPEC.md)。
要点：`bin/` 只放 CLI，根目录放 daemon 与 GUI；根目录由 exe 位置解析（`WYND_HOME` >
exe 目录名为 `bin` 则取父目录 > exe 目录本身），**不依赖进程 CWD**——因为 CLI 拉起的子进程
会继承调用方 CWD，按 CWD 解析会让同一份程序从不同位置启动读到不同配置。

## 8. Windows 特质处理

- 无边框窗口的缩放由指针边缘检测直接发 `BeginResize`（顶层全屏 Area 会拦截全部点击，已移除）。
- 托盘：`Visible(false)` 后 winit/egui 停止 tick，托盘回调直接用 Win32 `ShowWindow` 恢复并唤醒重绘。
- 托盘图标用 exe 内嵌 `RT_GROUP_ICON #1`；`Icon::from_rgba` 在 Windows 走 `CreateIcon` 掩码有问题，
  故不用 RGBA 路径。
- 应用图标由 `scripts/gen_icon.py` 生成（多尺寸 .ico + 原始 RGBA），同时用于 exe 资源、
  窗口/任务栏、标题栏与托盘。
- **Windows file index**：`std::os::windows::fs::MetadataExt::file_index` 尚未稳定，后端通过
  `CreateFileW(FILE_FLAG_BACKUP_SEMANTICS) + GetFileInformationByHandle` 读取目录/文件的真实
  file index（失败回退路径哈希），用于 chmod 元数据 key 与审计 `win_file_index`。
- **符号链接**：`symlink_file`/`symlink_dir` 需要管理员或开发者模式；无权限时按 NFS 错误码返回失败。

## 9. 构建、CI 与发布

- **元数据单一来源**：根 `Cargo.toml` 的 `[workspace.package]`（version / authors / license-file /
  description / repository / homepage）与 `[workspace.metadata.project]`（name / license-id）。各 crate 用
  `workspace = true` 继承；Rust 运行时从 `wynd_core::meta` 读取；GUI Windows 资源由 `build.rs`
  动态生成（不再维护静态 `.rc` 版本号/名称）；`scripts/build.ps1` 与 CI/Release 通过
  `cargo metadata` 解析包名、版本、描述与二进制名。
- **工具链**：CI/Release 固定 Rust `1.98.1`（含 rustfmt/clippy），避免新 stable 的 lint 漂移导致本地与 CI
  结果不一致；本地 `rust-toolchain.toml` 声明所需组件并跟随已安装的 stable。
- **本地脚本**：`scripts/build.ps1` 负责构建、门禁（fmt/clippy/test）、便携打包（`dist\<项目名>-<version>.zip`
  与 `.sha256`）与部署。
- **CI**（`.github/workflows/ci.yml`）：push / PR 在 `windows-latest` 上运行 cargo fmt、clippy、
  test，再执行 `scripts/build.ps1 -Package -SkipChecks` 并上传构建产物。
- **Release**（`.github/workflows/release.yml`）：推送 `v*` tag 触发，校验 tag 与 Cargo 版本一致，
  从 `CHANGELOG.md` 提取对应版本章节生成 Release 说明，打包后通过 `gh release create` 发布 zip 与 sha256
  （已存在 Release 时覆盖上传资产并同步更新说明）。
- **许可证**：项目根采用 MITNC-1.0（MIT + NO CLAUDE，source-available，见根 `LICENSE`）；
  `crates/nfs` 保留 vendored nfsserve 的 BSD-3-Clause。
