# 使用指南

## 下载与目录布局

从 [Releases](https://github.com/zqiomidev/wynd/releases/latest) 下载 `Wynd-<version>.zip`（版本号见最新 Release）并解压：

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

数据目录按可执行文件位置解析（`WYND_HOME` > `bin\` 的父目录 > exe 所在目录），与启动时的当前目录无关。

## 启动

GUI（会自动拉起后台 daemon）：

```powershell
.\wynd-gui.exe
```

只用 CLI（无需管理员）：

```powershell
.\bin\wynd.exe env install     # 把 bin\ 加入用户 PATH，之后可直接敲 wynd
wynd daemon start              # 启动 daemon 与 NFS 服务
wynd status --json
wynd export add D:\data /data --ro --allow 192.168.1.0/24 --json
wynd logs stream
```

完整命令、退出码与环境变量见 [CLI.md](CLI.md)。

## 客户端挂载

Linux 客户端需要安装 `nfs-common`（Debian/Ubuntu：`sudo apt install nfs-common`）。
GUI 生成的挂载命令已自动带上 `port=` 与 `mountport=`，例如：

```bash
sudo mkdir -p /mnt/nfs
sudo mount -t nfs -o vers=3,nolock,proto=tcp,port=2049,mountport=2049 10.0.0.2:/share /mnt/nfs
```

- 请放行 Windows 防火墙入站 TCP `2049`；如需不传端口参数的 `mount.nfs` / `showmount -e`，
  另放行 TCP/UDP `111`（服务会在 111 上尽力提供 PORTMAPv2，绑定失败不影响 NFS）。
- WSL2 访问 Windows 主机时，使用 WSL 内默认网关地址（`ip route show default` 的网关）或主机局域网 IP，
  例如 `172.19.32.1:/share`。
- 项目已在 WSL2 Ubuntu 24.04 中用真实 `mount -t nfs` 验证读写、大文件、目录分页、rename、
  truncate、时间戳、chmod 元数据持久化/失效、只读导出、CIDR 拒绝、PORTMAP 与 `showmount -e`。

## 日志位置

- `data\logs\audit.log`：完整审计日志（时间、客户端 IP、导出路径、操作、结果），按配置轮转并编号切片
  `audit.log.1…N`，超出保留份数自动清理。
- `data\daemon.out.log`：daemon 启动/诊断输出，自动切片保留最近 2 份。
- GUI 操作页「访问日志」按客户端 IP 汇总展示最近访问时间、次数与拒绝次数；完整逐操作明细请查看审计日志。
- GUI 导出的 `data\logs\audit-export-*.log` 自动保留最近 10 份。
