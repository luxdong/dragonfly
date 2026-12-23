# AGENTS.md

面向在本仓库中工作的 AI / 人类贡献者的操作指南。项目说明见 `README.md`，本文件只记录**必须遵守的约定、架构边界与验证方式**。

## 项目概览

Dragonfly（蜻蜓）是一个 MQTT 3.1.1 / 5.0 桌面客户端：**Tauri 2 + Vue 3 + Rust**。

- 前端：Vue 3 `<script setup>` + TypeScript + Pinia + vue-router，Vite 构建
- 后端：Rust（tokio），rumqttc 负责 MQTT，rusqlite（bundled SQLite）负责持久化
- 目标：把连接与消息洪峰留在 Rust 侧，前端只做展示；不要退回“渲染进程跑 MQTT + 逐条写库”的架构

## 快速命令

在仓库根目录执行：

```bash
npm install            # 安装前端依赖
npm run tauri dev      # 开发（Vite HMR + Rust 重编）
npm run build          # 仅前端：vue-tsc 类型检查 + vite build
npm run tauri build    # 发布构建（Windows 产出 NSIS + MSI）
```

仅 Rust 侧：

```bash
cd src-tauri
cargo check
cargo test             # 含联网集成测试，见“测试”
cargo run --example db_dump   # 只读打印本地数据库版本与表结构
```

环境要求：Node ≥ 18、Rust stable（MSVC）、Windows 需 VS Build Tools（链接器）。

## 代码地图

| 路径 | 职责 |
|---|---|
| `src/api.ts` | 所有 `invoke()` 与事件监听的唯一封装层 |
| `src/types.ts` | 与 Rust 结构体一一对应的前端类型 |
| `src/stores/app.ts` | 全局设置、toast、连接表单可见性、更新状态 |
| `src/stores/connections.ts` | 连接/订阅/消息/发布历史的前端运行态 |
| `src/views/` | `WorkspaceView`（工作区）、`SettingsView`（设置） |
| `src/components/` | 侧栏、连接表单、消息列表、发布栏、虚拟列表等 |
| `src/i18n.ts` | 中英文文案与 `t()` |
| `src/styles/global.css` | 设计 token（明/暗主题）与全局控件样式 |
| `src-tauri/src/lib.rs` | Tauri 入口：`setup` + 命令注册 |
| `src-tauri/src/commands.rs` | 命令层：参数校验、数据库与 `MqttManager` 编排 |
| `src-tauri/src/mqtt_manager.rs` | 每连接一个 tokio 任务，负责 MQTT 生命周期、TLS、批处理 |
| `src-tauri/src/db.rs` | SQLite 打开/迁移、模型、所有查询 |
| `src-tauri/src/settings.rs` | settings 表 KV 读写 |
| `src-tauri/src/updater.rs` | 检查/下载/安装更新（Windows 安装包） |
| `src-tauri/tests/integration.rs` | TLS 配置与真实 broker 回环测试 |
| `src-tauri/capabilities/default.json` | 主窗口权限；新增 window API 时必须同步 |

## 架构边界（重要）

1. **MQTT 连接只能存在于 Rust 侧。** 前端不得直接引入或调用 mqtt 客户端库。
2. **消息必须攒批落库后再推前端。** 规则在 `mqtt_manager.rs`：达到 `FLUSH_AT`（100 条）或 150ms tick 时，单事务写入 SQLite，成功后 emit 一次 `messages` 事件。不要改成逐条 `emit` 或逐条事务。
3. **数据库访问串行化。** `Db` 是 `Mutex<rusqlite::Connection>`。同步命令用 `lock_db(&db)`；异步命令必须在 `await` 前用块作用域释放 guard（参考 `commands::connect`），不要把 `MutexGuard` 跨 `await` 持有。
4. **连接重入语义。** 同一 `id` 重新连接时先优雅断开旧任务并等待退出（最多 3s），再创建新任务；不要并发保留同一连接的两个 EventLoop。
5. **事件名不可随意改。** 前端依赖 `conn-status`、`messages`、`update-progress`。
6. **窗口无系统装饰。** 标题栏由 `src/components/TitleBar.vue` 自绘；窗口最小化/最大化/关闭/拖拽权限在 `capabilities/default.json` 中显式声明。

## 前端约定

- TypeScript 严格模式，且开启 `noUnusedLocals` / `noUnusedParameters`；`npm run build` 会因类型错误失败。
- 组件统一使用 `<script setup lang="ts">`，样式优先 `scoped`。
- 颜色、圆角、阴影等使用 `src/styles/global.css` 中的 CSS 变量（`var(--panel)`、`var(--primary)` 等），不要写死颜色；暗色主题通过 `document.documentElement.dataset.theme` 切换。
- 所有用户可见文案走 `useI18n().t('key')`，**同时在 `zh` 和 `en` 两个字典中添加 key**；插值格式为 `t('update.newFound', { v })` 对应文案里的 `{v}`。
- 新增后端调用：先在 `src/types.ts` 定义/复用类型，再在 `src/api.ts` 添加封装，组件和 store 不直接 `invoke`。
- 组件的持久化 UI 偏好使用 `localStorage`，key 以 `dragonfly.` 开头（如 `dragonfly.sidebarCollapsed`）；业务设置走 SQLite（`settings_get` / `settings_set`）。
- 消息列表必须继续使用 `VirtualList`（虚拟滚动：行高由 ResizeObserver 实测缓存、`itemHeight` 仅作未实测行的估算兜底，用户已确认放弃定高模式）。可以改行高策略，但**绝不可改成一次性渲染全量数组**；prepend 用 `captureAnchor` 锚定，同 key 行内容形态变化（如格式化开关）必须 `clearHeights()` 后再渲染。
- 路由使用 hash history：`/workspace`、`/workspace/:id`、`/settings`。

## Rust 约定

- 命令统一放在 `commands.rs`（更新相关留在 `updater.rs`），并在 `lib.rs` 的 `generate_handler!` 中注册，漏注册会导致前端 `invoke` 报 “command not found”。
- 跨 IPC 的结构体统一 `#[serde(rename_all = "camelCase")]`；前端类型保持 camelCase。Rust 命令参数保持 snake_case，前端 `invoke` 时传 camelCase（Tauri 自动转换）。
- 命令返回 `Result<T, String>`，错误信息应可读；参数校验在命令层完成（例如 topic 不能为空）。
- 日志使用 `eprintln!("[mqtt:{id}] ...")` 风格；**不要打印密码、证书、私钥或完整 payload**。
- TLS 逻辑集中在 `build_tls_config`：CA 为空时回退系统根证书；客户端证书与私钥必须成对；`insecure` 仅在用户显式勾选时启用。不要在其他地方另写一套证书解析。
- `mqtt_manager` 的重连策略：`err_streak >= 30 && !ever_connected` 才进入终态 `error`；已连接过的连接交给 rumqttc 持续重连。改动前先理解该状态机。

## 数据库与迁移

- 数据目录：`%APPDATA%/com.dragonfly.desktop/dragonfly.db`（WAL；首启动自动从旧 `com.mqttxx.desktop/mqttxx.db` 迁移）。
- 当前 `user_version = 11`。表：`connections`、`subscriptions`、`messages`、`settings`、`publish_history`、`publish_groups`、`env_vars`、`rules`、`rule_runs`（v9 加 `publish_history.alias` + `env_vars`，v10 加 `messages.origin` + 规则两表，v11 加 `publish_history.group_id` + `publish_groups` 收藏分组表）。
- **新增字段/表的完整步骤**（缺一不可）：
  1. 更新 `SCHEMA_LATEST`（新库直接建到最新结构）
  2. 新增 `MIGRATE_VN` 语句
  3. 在 `migrate()` 的每个旧版本分支中依次执行新迁移，并把目标 `user_version` 提升
  4. 更新 `CONN_COLS`、行映射、INSERT/UPDATE 参数
  5. 同步 `src/types.ts`
- SQLite 没有布尔类型：统一存 `INTEGER`，读取时 `!= 0`；Rust 结构体暴露 `bool`。
- 时间统一用 `db::now_ms()`（Unix 毫秒）。
- `messages` 清空不影响 `publish_history`；发布历史按连接独立，`pinned` 记录不参与容量淘汰。

## 常见改动路径

**新增一个 Tauri 命令**

1. `src-tauri/src/commands.rs` 写命令并校验参数
2. `src-tauri/src/lib.rs` 注册
3. `src/types.ts` 定义类型
4. `src/api.ts` 添加封装
5. 在 store/组件中调用；错误用 `useAppStore().toast(...)`

**新增一个连接字段**

按“数据库与迁移”五步 + `ConnectionProfile` / `ConnectionInput` / `src/types.ts` / `ConnectionForm.vue` / `build_client()`（若影响连接）同步修改。

**新增界面文案**

`src/i18n.ts` 的 `zh` 与 `en` 同时添加；组件中使用 `t()`，不要在模板里硬编码中文或英文。

## 测试与验收

- 前端没有单测框架，也没有 ESLint/Prettier 配置；提交前至少跑 `npm run build`（含 `vue-tsc`）。
- Rust 侧至少 `cargo check`；涉及核心逻辑时跑 `cargo test`。
- `src-tauri/tests/integration.rs` 包含：
  - TLS 三证书解析测试：仅当设置环境变量 `DRAGONFLY_CERT_DIR`（目录内含 `ca-cert.pem`、`client-cert.pem`、`client-key.pem`）时执行，否则跳过
  - 对 `broker.emqx.io` 的真实回环测试（v4/v5/TCP/TLS/WS/WSS），依赖外网，失败是有效验收信号
- **禁止**在仓库中提交任何证书、私钥、token 或本机绝对路径。

## 发布与版本

- 版本号唯一来源是 `src-tauri/tauri.conf.json` 的 `version`；`package.json` 的 version 不参与更新比较。
- 更新源当前是 **GitHub Releases**（`updater.rs` 中的 `luxdong/dragonfly`）。
- 安装包仅支持 Windows：优先 `.msi`（现有安装均为 perMachine MSI，升级需 UAC），没有 MSI 时回退 NSIS `-setup.exe`；安装由 PowerShell 辅助脚本提权/等待并重启新版本。
- 发版流程：升 `tauri.conf.json` 版本 → `npm run tauri build` → 创建 tag 为 `v<版本号>` 的 Release 并上传安装包。

## 禁止事项

- 不要提交 `node_modules/`、`dist/`、`src-tauri/target/`、`src-tauri/gen/`、`MQTTX-main/`。
- 不要为了“省事”把消息持久化改成逐条写、把 MQTT 移到前端、或绕开 `api.ts`。
- 不要在未更新迁移逻辑的情况下直接改表结构；老用户数据库会启动失败或静默丢字段。
- 不要把明文密码/证书写入日志或提交到仓库（当前凭据仍以明文存 SQLite，这是已知待改进项）。