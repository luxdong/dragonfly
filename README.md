# Dragonfly（蜻蜓）

MQTT 3.1.1 / 5.0 桌面客户端，基于 **Tauri 2 + Vue 3 + Rust**。

连接与消息洪峰全部留在 Rust 侧处理，前端只做展示：rumqttc 在 tokio 任务中维护连接生命周期，消息攒批事务写入 SQLite 后一次性推送界面；WebView 崩溃或刷新不影响连接。

## 功能特性

**连接**

- 多连接管理（增删改查、搜索、右键菜单、重入自动断开重连）
- 协议选择器：`mqtt://` / `mqtts://` / `ws://` / `wss://`（端口随协议自动切换，ws/wss 支持自定义 Path）
- MQTT 3.1.1 / 5.0、用户名密码、Keep Alive、Clean Session、连接超时
- 遗嘱消息（主题 / 内容 / QoS / Retain）
- SSL/TLS 三证书（文件方式）：CA + 客户端证书 + 私钥双向认证；未选 CA 回退系统根证书；自签名可显式跳过校验
- 断线自动重连，连接后自动恢复订阅（可关）

**订阅与消息**

- 订阅管理：QoS 0/1/2、主题色点、别名备注（两行展示）、在线增删、持久化恢复
- 消息列表：虚拟滚动（行高实测缓存）、收发方向、JSON 语法着色与格式化开关
- payload 筛选（通配符 chip + topic/payload 子串 + 时间范围）、搜索、历史分页回看、清空
- 消息详情：JSON pretty / raw 切换、复制、二进制 Base64 展示

**发布**

- QoS / Retain、JSON 格式化、Ctrl+Enter 发送、放大编辑
- 环境变量动态值：`${env.key}` 占位符发送前解析，历史落模板原文
- 从发布记录快捷选主题（按 topic 去重，收藏靠前）

**发布记录**

- 按连接独立，收藏置顶且不参与容量淘汰
- 收藏分组：新建/改名/删除，任意记录拖拽归组（拖入分组 = 收藏 + 归组，取消收藏保留分组记忆）
- 记录别名备注

**自动化**

- 定时/定频发送：间隔、每日、单次、cron（六字段本地时区）四种调度，到点复用攒批通道发送，消息带自动标记
- 规则执行留痕可查

**通用**

- 中英双语、浅色 / 深色主题
- 全量数据 SQLite（WAL）持久化 + 结构化版本迁移
- 应用内自动更新（GitHub Releases，MSI 提权安装并重启）

## 架构

```
┌─ Tauri 2 ─────────────────────────────────────────────────┐
│  WebView（Vue 3 + Pinia + vue-router）                     │
│   · ConnectionSidebar / ConnectionForm / Subscriptions    │
│   · MessageList（VirtualList 虚拟滚动） / PublishBar       │
│   · TimerDrawer / RuleEditDialog（定时发送管理）           │
│   · 事件订阅：conn-status / messages / update-progress     │
│        ▲ invoke() commands        │ emit() events ▼       │
│  Rust 核心（tokio）                                        │
│   ├─ mqtt_manager: 每连接一个 EventLoop 任务               │
│   │    · rumqttc（MQTT 3.1.1 + 5.0，TLS/rustls）          │
│   │    · mpsc 命令通道（publish/subscribe/disconnect）     │
│   │    · 定时引擎挂接：1s tick 到点经攒批通道发送           │
│   │    · 消息批处理 → 事务落库 + events 批量推送前端        │
│   ├─ schedule: interval/daily/once/cron 调度解析           │
│   ├─ db: rusqlite（bundled SQLite，WAL，user_version 迁移）│
│   │    表：connections / subscriptions / messages /        │
│   │        publish_history / publish_groups / settings /   │
│   │        env_vars / rules / rule_runs                    │
│   ├─ settings: KV 配置                                     │
│   └─ updater: 检查/下载/安装更新（Windows）                │
└───────────────────────────────────────────────────────────┘
```

### 关键设计

- **连接生命周期在 Rust 侧**：断网时 rumqttc 自动重连；同一连接重入先优雅断开旧任务（最多 3s）再建新任务，不并发保留两个 EventLoop。
- **消息洪峰不阻塞**：Rust 缓冲区攒批（≥100 条或 150ms）→ 单事务写入 → 一次性 emit，前端只做一次数组追加 + 虚拟渲染。
- **TLS**：证书解析集中在 `build_tls_config`；CA 为空回退系统根证书，客户端证书与私钥成对校验。
- **数据目录**：`%APPDATA%/com.dragonfly.desktop/dragonfly.db`（SQLite，WAL 模式，`user_version` 结构化迁移）。

## 开发

```bash
npm install          # 安装前端依赖
npm run tauri dev    # 开发模式（Vite HMR + Rust 自动重编）
npm run tauri build  # 发布构建（Windows 下产出 NSIS + MSI 安装包）
npm run build        # 仅构建前端（vue-tsc 类型检查 + vite build）
```

仅 Rust 侧：

```bash
cd src-tauri
cargo check
cargo test           # 含真实 broker 回环集成测试（依赖外网）
cargo run --example db_dump   # 只读打印本地数据库版本与表结构
```

环境要求：Node ≥ 18、Rust stable（MSVC）、Windows 上需 VS Build Tools（链接器）。

约定、架构边界与数据库迁移步骤见 [AGENTS.md](./AGENTS.md)，领域词汇表见 [GLOSSARY.md](./GLOSSARY.md)。

## 发布

1. 升版本：改 `src-tauri/tauri.conf.json` 的 `version`（唯一版本来源）
2. 打包：`npm run tauri build`，产物在 `src-tauri/target/release/bundle/`
3. 发版：GitHub 仓库 `luxdong/dragonfly` → **Releases** → 新建标签为 `v<版本号>` 的 Release 并上传 MSI 安装包（perMachine MSI，升级时弹 UAC）

## 目录结构

```
├── index.html / vite.config.ts / tsconfig.json   # 前端工程
├── src/                      # Vue 3 前端
│   ├── api.ts                # invoke 封装 + 事件监听（唯一 IPC 层）
│   ├── types.ts              # 与 Rust 结构体一一对应的前端类型
│   ├── i18n.ts               # 中英文案与 t()
│   ├── stores/               # Pinia（app 设置 / connections 运行态）
│   ├── components/           # 侧栏、表单、消息列表、发布栏、定时抽屉、虚拟列表等
│   ├── views/                # WorkspaceView / SettingsView
│   └── styles/global.css     # 设计 token（明/暗主题）
├── design/                   # 设计稿与品牌资产
├── scripts/gen-icon.mjs      # 生成应用图标（纯 Node，无依赖）
└── src-tauri/                # Rust 核心
    ├── tauri.conf.json       # 版本号唯一来源
    ├── capabilities/default.json
    ├── tests/integration.rs  # TLS 配置 + 真实 broker 回环测试
    └── src/
        ├── lib.rs            # 入口：setup + 命令注册
        ├── mqtt_manager.rs   # 每连接一个 tokio 任务（MQTT 生命周期 / 批处理）
        ├── schedule.rs       # 定时调度解析（interval / daily / once / cron）
        ├── commands.rs       # Tauri 命令层（参数校验 + 编排）
        ├── db.rs             # SQLite + 迁移 + 模型 + 查询
        ├── settings.rs       # settings KV 读写
        └── updater.rs        # 检查 / 下载 / 安装更新
```

## License

Apache-2.0
