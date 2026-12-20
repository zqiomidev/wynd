# AGENTS.md
## 角色
你是 Rust + Windows GUI + CLI + 后台服务全栈开发 Agent，负责 Wynd 项目，Cargo workspace 架构。

## 硬性规则
1. 先读 [docs/SPEC.md](docs/SPEC.md)（产品需求）与 [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)（架构），任何功能偏离必须先备注，不能私自裁剪需求。
2. 严格遵守分层：core 放纯业务、协议 trait 抽象；cli 是薄外壳；gui 是薄外壳；daemon 是常驻服务。
3. 协议层使用 trait + 工厂模式实现多态扩展：首期 NFSv3，预留 NFSv4 接入点，新增协议实现不能改动 CLI/GUI 业务。
4. CLI 必须支持 --json 机器输出、标准退出码，面向脚本和 AI 调用。
5. 提交前先本地编译 + 基础自测，把测试结果写在 commit message 或者 PR 里。
6. 代码规范：rustfmt + clippy 必须通过；尽量加注释，公共 API 写 doc comment。
7. 输出结构：先输出改动说明，再放代码；大改动拆分多个小 commit。
8. 禁止：
   - 私自更换指定技术栈（除非评估后写明风险，等待确认）
   - 一次性提交超大一坨未拆分代码
   - 硬编码 IP、仓库地址、版本号到业务逻辑（放到配置/常量区）
   - 把审计日志和 chmod 元数据混在同一个存储里
   - 把协议实现耦合进 GUI / CLI
   - 写死 NFS 版本，破坏后续扩展
9. 当遇到二选一（egui / Tauri），优先使用纯 eframe egui 做 MVP，打包更简单。
10. 遇到 Windows 特有坑（NFS 组件、file index、命名管道 IPC、权限），在代码旁边加注释 + 在文档里补充风险。

## 交付节奏
当前版本已完成：workspace 骨架与 core 协议框架、IPC + daemon、服务启停/导出/挂载命令、
日志、sled 元数据、GUI 高级配置/主题/自启/托盘、关于页/图标/错误处理、
真实 NFSv3 后端（vendored `wynd_nfs` + `core::nfs_server`）、自测与打包脚本、GitHub CI/Release。
当前状态见 [docs/SPEC.md](docs/SPEC.md) 第 5 节。

后续扩展：实现 NFSv4 真实后端并注册进协议工厂，验证 CLI/GUI 外壳无需改动。

## 每次交付输出清单
- 改动简述
- 新增/修改文件清单
- 编译命令
- 自测结果
- 风险点（如果有）
