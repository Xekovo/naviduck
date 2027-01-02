# M11 批次 A 验收记录：AI 配置、加密与流式客户端（`F-AI-001`）

分支：`m11-batch-a-config-client`（基线 `main` `bf385ec` / PR #83）

## 1. 交付摘要

1. **纯数据模型与配置迁移（`naviduck-model`）**
   - 新增 [crates/naviduck-model/src/ai.rs](../../crates/naviduck-model/src/ai.rs)（零 GPUI 依赖）：覆盖 `AiProviderKind`（11 种预设 + 自定义 OpenAI 兼容）、`AiWireProtocol`（`OpenAiCompatible`、`Anthropic`、`GoogleGemini`）、`AiAssistantProfile`、`AiConfigFile`（`ai.json` v1）、`AiChatThread` / `AiMessage` / `AttachedSchemaRef` / `AttachedTabRef`（`ai_chats/*.json` v1，防路径穿越）与 `CustomAiAction` / `AiActionsFile`（`ai_actions.json` v1）。
   - `api_key` 使用 `naviduck_model::crypto::Secret` 加密信封，AAD 绑定 `ai/{assistant_id}/api_key`，支持 `rekey` 重加密与无法解密项清理报告。
   - [crates/naviduck-model/src/migration.rs](../../crates/naviduck-model/src/migration.rs) 纳入 `ConfigKind::AiConfig`（`ai.json`）与 `ConfigKind::AiActions`（`ai_actions.json`）升级与未来版本隔离。
2. **应用状态与跨 Feature 桥接（`naviduck-app-state`）**
   - [crates/naviduck-app-state/src/settings.rs](../../crates/naviduck-app-state/src/settings.rs) 新增 `AiPreferences`（`show_ai_features`、`enable_ai_assistant`、`enter_action`、`enable_compare`、`ask_ai_language`、`context_window_limit`、`auto_compact_enabled`、`auto_compact_ratio`、`active_assistant_id`）。
   - [crates/naviduck-app-state/src/actions.rs](../../crates/naviduck-app-state/src/actions.rs) 新增 M11 跨 feature typed Action（预留给批次 B/C）。
   - [crates/naviduck-app-state/src/ai_bridge.rs](../../crates/naviduck-app-state/src/ai_bridge.rs) 实现 `AiStore`、`AiPaneSlot`、`UnlockRequester` 以及 `set_master_password_all`（设置/修改/清除主密码时事务性同步重加密 `connections.json` 与 `ai.json`，任一写入失败自动回滚并保留内存态；未存储 `api_key` 的助手不触碰系统钥匙串）。
3. **流式 HTTP/SSE 客户端与偏好设置 UI（`naviduck-ai`、`naviduck-ui`、`naviduck`）**
   - [crates/naviduck-ai/src/client.rs](../../crates/naviduck-ai/src/client.rs) 基于工作区既有 `reqwest`（`rustls-tls-native-roots`、`stream`）+ `tokio` 实现 `normalize_api_host`（回环地址自动绕过系统代理 `no_proxy`）、`fetch_models`、`test_connection`（`/models` 探测，404/405 时回退单 token 探测）与 `stream_chat`（增量 SSE 跨包拼接解析与取消）。
   - [crates/naviduck-ai/src/prefs.rs](../../crates/naviduck-ai/src/prefs.rs) 与 [crates/naviduck-ai/src/model_chooser.rs](../../crates/naviduck-ai/src/model_chooser.rs) 落地 `Preferences > AI` 与 `Select Model`（`480×360`）弹窗，并在 [crates/naviduck-ui/src/tokens.rs](../../crates/naviduck-ui/src/tokens.rs) 写入 `tokens::ai`（与 `02-design-tokens.md` 一致）。
   - [crates/naviduck/src/preferences.rs](../../crates/naviduck/src/preferences.rs) 与 [crates/naviduck/src/lib.rs](../../crates/naviduck/src/lib.rs) 接入 `Page::Ai`、主密码同步重加密 `set_master_password_all` 与解锁桥接。

## 2. 验证结果

| 检查项 | 命令 | 结果 |
| --- | --- | --- |
| 格式检查 | `cargo fmt --all --check` | 通过 |
| 依赖方向 | `scripts/check-deps.sh` | 通过（`naviduck-model` 等无 GPUI 依赖） |
| 文案与动态 key | `scripts/check-i18n.sh` | 通过（`en` / `zh-CN` 完整对称） |
| 方言分支 | `scripts/check-dialect-branches.sh` | 通过 |
| 裸像素/颜色 | `env -u CARGO_TARGET_DIR scripts/check-raw-px.sh` | 通过 |
| 静态分析 | `env -u CARGO_TARGET_DIR cargo clippy --workspace --all-targets --offline -- -D warnings` | 通过（最后一次 `.rs` 修改后执行，无新增警告） |
| 全工作区离线测试 | `env -u CARGO_TARGET_DIR cargo test --workspace --offline` | 通过（包含 `naviduck-model` 40 项、`naviduck-app-state` 43 项、`naviduck-ui` 29 项、`naviduck` `preferences_entry` 等） |
| `naviduck-ai` 单测与 UI 测试 | `env -u CARGO_TARGET_DIR cargo test -p naviduck-ai --offline` | 通过（最后一次 `ai.yml` 修改后复跑：4 项单测含 Mock OpenAI/Anthropic/Gemini HTTP+SSE 端到端，1 项 `ai_prefs_ui` 含添加助手、密钥加密落盘、模型选择器搜索确认、200/401 测试连接、界面配置与删除确认） |
| 浅深色截图与目测 | `env -u CARGO_TARGET_DIR cargo test -p naviduck --test snapshot --offline` | 通过（生成并逐张查看 `m11-prefs-ai-{light,dark}.png` 与 `m11-model-chooser-{light,dark}.png`；目测发现并修复了 `FormRow` 标签重复冒号问题，重跑截图复验通过） |
| 依赖审计 | `cargo-deny` / `cargo-audit` | 本机未安装 `cargo-deny` / `cargo-audit`，留待 CI `security-audit` 工作流执行 |
