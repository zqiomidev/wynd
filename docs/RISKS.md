# 已知限制与技术风险

## 功能边界

1. **NFSv3 真实后端的平台限制**：后端基于 vendored `wynd_nfs`，文件系统语义完全落在 Windows 上：
   - **句柄与权限**：文件句柄按 `(export_path, 相对路径)` 生成并绑定本次服务运行（重启后旧句柄
     失效，客户端自动重挂）；导出路径或本地目录改名需在 GUI/CLI 中重新配置。
   - **Windows 符号链接**：创建符号链接需要管理员或开发者模式；无权限时 WSL 实测返回
     `Input/output error`（底层 `ERROR_PRIVILEGE_NOT_HELD` 映射为 `NFS3ERR_IO`）。
   - **COMMIT**：写入走 Windows 缓存，`COMMIT` 返回成功但不强制 `FlushFileBuffers`，断电场景可能
     丢失最近写入；需要强持久化时可后续接入 `FILE_FLAG_WRITE_THROUGH`。
   - **PORTMAP 111**：仅为不传 `port=`/`mountport=` 的 Linux `mount.nfs` 与 `showmount -e` 提供便利，
     绑定失败或端口被占用不影响 NFS 服务；生成的挂载命令已显式附带两个端口参数。
   - **IPv4 CIDR**：白名单仅支持 IPv4 CIDR；IPv6 客户端只有在默认允许全部时才能访问。
2. **NFSv4 未实现**：已注册占位，`start()` 返回未实现。
3. **共享目录单选**：多目录挂载交互复杂、收益低；多导出仍可在配置页管理，操作页下拉切换。

## 平台与系统

4. **Windows ACL ↔ NFS mode**：两者天然不一致，`chmod` 只记录 NFS 语义 mode（如 `0o644`）到
   元数据并在 GETATTR 返回，不改写 NTFS ACL，也不限制 Windows 用户实际读写权限。这是已知边界。
5. **端口排除**：IPC 默认 `19421`（低于动态端口范围 49152–65535）以规避 Hyper-V/WSL/Docker
   保留端口排除导致的 `WSAEACCES`（10013）。仍被占用时自动回退到 OS 临时端口并通告。
6. **系统托盘**：Windows 默认把新图标收进「隐藏的图标」溢出面板，属系统行为；左键或右键菜单
   均可恢复窗口。托盘用 exe 内嵌 `RT_GROUP_ICON #1`，不走 RGBA→`CreateIcon` 路径（会失真/不可见）。
7. **多用户共用目录**：`data\` 含 sled 独占锁与 `ipc.port`，不要让多个 Windows 用户同时运行
   同一份解压目录；每个用户各解压一份。
8. **沙箱环境**：受控沙箱中 CLI 自动 spawn 的 daemon（孙进程）可能被拒绝写文件；真实环境
   （cmd/Explorer 直接运行）无此问题，直启 daemon 可绕开。
   **客户端接入**：Linux 客户端需安装 `nfs-common`；Windows 防火墙默认不放行入站端口，需手动放行
   TCP 监听端口（默认 2049），可选放行 111。WSL2 需用其默认网关或主机局域网 IP，而非 `127.0.0.1`。

## 运行语义

9. **设置的重启语义**：NFS 监听端口、协议版本与默认访问策略在运行中修改会即时重启后端
   （失败时 InfoBar 报错）；IPC 端口与存储策略需重启 daemon 生效；
   真实 NFSv3 后端启动/重启时通过 `ModeStore` 从元数据恢复客户端设置的 chmod mode。
10. **日志级别过滤**：`info` 全量；`warn` 仅拒绝访问与 chmod；`error` 仅拒绝访问。过滤同时作用于
    审计缓冲/落盘与实时流，元数据持久化不受影响。
11. **日志缓冲**：后台环形缓冲上限 2000 条，淘汰最旧记录；停止/重启服务不清空，仅「清空」按钮清空。
12. **无边框窗口交互**：缩放由指针边缘检测直接发 `BeginResize`；此前顶层全屏 Area 会拦截全部点击，已移除。

## 数据可靠性

13. **sled 损坏兜底**：daemon 启动时若 sled 打开失败，自动回退到 `DebouncedJson` 后端，不崩溃。
14. **file index 失效**：文件删除重建后 Windows file index 变化，旧元数据会标记失效；
    NFSv3 后端在删除/改名覆盖文件时同时通过 `ModeStore::invalidate` 主动清理对应记录。
15. **IPC 流控**：大量审计事件推送时，GUI 日志用有界缓冲、CLI 流读取稳定，避免阻塞 daemon。
16. **协议扩展契约**：新增 NFS 版本不得破坏 `NfsProtocolBackend` 事件回调契约，保证 core 审计/元数据稳定。

## 开发规则

开发约束与交付清单见 [AGENTS.md](../AGENTS.md)。
