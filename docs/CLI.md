# CLI 参考

二进制 `bin\wynd.exe`（加进 PATH 后命令名即 `wynd`），面向脚本与 AI Agent。
全局选项：`--json`（机器可读输出）、`--port <PORT>`（覆盖 IPC 端口）、`-V/--version`。

## 命令

| 命令 | 说明 |
|---|---|
| `status` | 查看 daemon / 服务状态（含 pid、监听端口、uptime、daemon_uptime_ms） |
| `daemon start` | 启动 NFS 服务（daemon 不存在时自动拉起并等待就绪） |
| `daemon stop` | 停止 NFS 服务（daemon 保持运行） |
| `daemon status` | 同 `status` |
| `daemon kill` | 优雅终止 daemon 进程（超时强制结束并清理 pid/port） |
| `daemon autostart on\|off\|status` | 管理当前用户登录自启（HKCU Run，无需管理员） |
| `export list` | 列出导出 |
| `export add <PATH> <EXPORT_POINT> [--ro\|--rw] [--allow <CIDR>]... [--version v3\|v4]` | 新增导出（导出节点以 `/` 开头、不重复、CIDR 合法；默认读写、v3） |
| `export remove <EXPORT_POINT>` | 删除导出 |
| `config get` | 获取当前生效配置（JSON） |
| `config set [--file <FILE>]` | 写入配置；`--file` 指定 JSON 文件，省略或 `-` 时从 stdin 读取 |
| `logs stream` | 流式接收审计事件（Ctrl+C 退出） |
| `meta stats` | chmod 元数据统计 |
| `meta list` | 列出 chmod 记录 |
| `meta clear` | 清空元数据 |
| `env install` | 把 `<root>\bin` 注册到用户 PATH |
| `env uninstall` | 从用户 PATH 移除 `<root>\bin` |
| `env show` | 显示目录布局与 PATH 注册状态 |

> `--ro`/`--rw` 为导出读写开关（默认 `--rw`）；`--allow` 可重复传入 IPv4 CIDR 或单个 IPv4。
> 导出变更在服务运行时实时下发后端；监听端口、协议版本、默认访问策略变更会重启后端。

## 退出码

`0` 成功，`1` 参数/通用错误，`2` daemon 未运行，`3+` 后端错误（含单实例冲突）。

## 示例

```powershell
wynd status --json
wynd daemon start --json
wynd export add D:\data /data --ro --allow 192.168.1.0/24 --json
wynd export list --json
wynd config get --json
wynd config set --file .\config.json --json
wynd logs stream --json
wynd meta stats --json
wynd daemon autostart status
```

Linux / WSL 客户端挂载示例（若未带 `port=`，需 Windows 放行 111 上的 PORTMAP）：

```bash
sudo mount -t nfs -o vers=3,nolock,proto=tcp,port=2049,mountport=2049 10.0.0.2:/data /mnt/data
```

## 环境变量

| 变量 | 用途 |
|---|---|
| `WYND_HOME` | 指定程序根目录（数据目录随之定位） |
| `WYND_IPC_PORT` | 指定 daemon IPC 端口（优先于 `data\ipc.port`） |
| `WYND_DAEMON_EXE` | 覆盖 daemon 可执行文件发现路径（测试/自定义安装用） |
| `WYND_MOCK_EVENTS` | 仅 debug 构建且值为 `1` 时，mock 扩展点生成带 `mock-N` 的合成事件（调试用） |

端口解析优先级：`--port` > `WYND_IPC_PORT` > `data\ipc.port` > 编译默认值 `19421`。
