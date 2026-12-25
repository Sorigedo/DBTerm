# AGENTS.md

## 项目
DBterm — Tauri v2 桌面数据库终端（类 Tabby + TablePlus）
React 18 + TS + Zustand + xterm.js / Rust + Tauri v2 IPC

## 规范
- 安全第一；UI 全中文；设计参考 Termius / TablePlus，代码简洁不过度封装
- 弹出层用 `createPortal`；SSH 用纯 Rust（russh），不用 C 绑定库

## SSH / DB 隔离（铁律）
**两侧代码完全隔离，改一侧绝不影响另一侧。**
- SSH 侧：`Terminal/`、`SshPanels/`；后端 `ssh/`、`commands/ssh.rs`、`pty.rs`
- DB 侧：`SqlEditor/`、`SchemaBrowser/`、`RedisBrowser/`、`DbTools/`、`DbSchemaTree`；后端 `commands/db.rs`、`query.rs`、`clickhouse.rs`、`db_tunnel.rs`
- 共享外壳（App / Workspace / TabBar / AssetPanel / Settings / index.css / appStore）：改动需双侧回归；共享 CSS 类先 grep 使用范围
- ID 约定：终端会话 key = **tab.id**；SSH 面板命令与 SFTP key = **连接 ID**（混用曾出故障）

## 数据库策略与行为兼容（铁律）
- **所有数据库相关能力都必须审计，但不要求每个能力都拆成策略。** 新增或修改数据库方法时，先明确入口、IPC、支持矩阵，并判断各数据库的实际行为是否不同。若行为共用，就保留一个共享实现；只有 SQL/协议/连接细节/值转换/错误或能力边界确有差异时，才从共用入口按 `ConnType` 分派到对应策略。此要求覆盖连接/测试、查询与元数据、事务、表与数据操作、导入导出、比较迁移、DBA/管理等全部已有能力，不得只审本次计划列出的模块。
- 策略按能力组织，并在能力内按数据库类型实现。不同数据库即使属于同一产品族，也必须保留各自实际的语法、协议、能力和限制；只有逐项确认实现与行为兼容后才可共用具体实现，不能仅因 SQL 方言相似而合并，也不能为命名对称复制共同行为。
- 公共 facade/IPC 层保持现有命令、参数、返回值和调用兼容，只负责校验、按连接类型路由，以及数据库无关的生命周期协调、安全控制、取消、进度和结果汇总。数据库专属 SQL、协议、连接/会话细节、值转换和错误适配必须放在对应策略中；不得只改名或包装分支而把实现继续留在公共层。
- 前端数据库页面也遵循同一边界：若按钮需要在客户端生成数据库专属 SQL、DDL、字面量、标识符或结果解释，应放入对应能力的 `ConnType` 策略/adapter；页面组件只负责交互与调用。确实与数据库类型无关的生成与展示逻辑可以共享。
- 支持与不支持必须由明确的数据库策略分支表达，并保持既有支持矩阵及错误行为；禁止静默回退到另一数据库的实现，也禁止因重构擅自增加或删除能力。
- 这是结构拆分规范，不是业务逻辑变更授权。除非需求明确要求改变行为，必须保持当前基线的 IPC、SQL、结果与错误语义、权限和安全检查、事务边界、锁、原子性、取消与清理行为不变；不得以性能优化为由改变这些语义。
- 改动前记录受影响能力的现有行为与支持矩阵；为每个受影响数据库类型验证路由和行为等价，并运行相关既有回归测试。测试应覆盖支持/不支持分支及关键安全、事务、错误和结果行为；未运行或依赖外部服务的测试须如实注明，不得视为通过。
- Redis、MongoDB 保持各自原生协议和驱动路径，不纳入 SQL 策略或跨协议回退。数据库改动不得触及 SSH 专属实现；若改动共享外壳，按上文要求完成双侧回归。
- 导出体积回归遵循 `docs/export-size-regression.md`：使用固定 20,000 行样本锁定文本格式字节基线；压缩格式需实际生成并验证压缩、可读性和完整行数；该规范不设置实际文件大小上限。

## UI 规范
- 所有支持 Ctrl/Cmd（Mod）+F 的搜索入口必须提供上一个、下一个匹配按钮；可用方向箭头，需有中文提示和无障碍名称。
- **禁止硬编码颜色**，用 CSS 变量：`--bg` `--surface` `--surface-2` `--surface-hover` `--border` `--border-subtle` `--text-bright` `--text` `--text-muted` `--accent`
- 卡片/模态：`var(--surface)` + `1px solid var(--border)` + 圆角 14px + slideUp；遮罩 `rgba(0,0,0,0.55)+blur(6px)`，卡片禁止毛玻璃
- 按钮：主操作 `--accent`，危险 `#dc2626`，警告 `#ea580c`，取消 `--surface-2`+border；圆角 8px
- 图标色：错 `#dc2626` 警 `#ea580c` 信息 `--accent` 成功 `#16a34a`

## 约定
- 版本号规则：补丁号到 20 时递增次版本号，并将补丁号重置为 1，例如 `0.1.20 → 0.2.1`；之后依此类推，发版前统一同步各处版本号。
- `local` 连接存 localStorage（`local-conn-{id}`）；SSH Extra 存 `ssh-extra-{connId}`
- 本地终端与 SSH 同属"终端"类，面板分 section

## 命令
```bash
npm run dev              # 前端开发
npx tsc --noEmit         # 类型检查
cd src-tauri && cargo tauri dev  # 完整运行
```
