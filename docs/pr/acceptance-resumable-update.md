# 在线更新断点续传验收

日期：2026-11-30。分支：`m15-resumable-update`，基于 `main` 的 `f90ab7b`；规格先独立提交为 `0487c63`，代码实现提交为 `f470595`。对应 F-APP-018、F-REL-003，规格见 [10-shell.md](../design/10-shell.md)。

## 实现

- **临时文件与原子元数据**：流式写入 `naviduck-update/<文件名>.part`，并通过 `naviduck_model::paths::write_atomic` 持久化 `<文件名>.part.json`（记录 `tag`、`built_at`、可选 `asset_id`/`updated_at`、原始 `url`、`size`、小写 `sha256`、`etag` 与 `last_modified`），不持久化 302 重定向后的 CDN URL，续传偏移以 `.part` 实际文件大小为准。
- **HTTP 断点续传与容错**：每次续传从原始 `asset.url` 发起请求，`ureq` 自动跟随重定向并保持 `RedirectAuthHeaders::Never`（不透传 `Authorization`），携带 `Range` 与强 `ETag` / `Last-Modified` 的 `If-Range`；覆盖 `206`（校验 `Content-Range` 起点）、`200`（降级全量重下）、`416`（先校验再决定复用或重下）、`401`/`403`/`410`（重新解析原始 URL 退避重试）、`408`/`429`/`5xx` 及断流重试；写入每 1 MiB 调用 `sync_data()` 落盘。
- **校验、锁与空间检查**：完整计算 `.part` 的 SHA-256（兼容 `sha256:` 前缀 `digest` 及 `SHA256SUMS` 回退），通过后重命名为正式文件；下载前校验磁盘可用空间（Unix 用 `libc::statvfs`，Windows 用 `GetDiskFreeSpaceExW`）；通过进程内 `ACTIVE_DOWNLOADS` + `<文件名>.lock`（`File::try_lock`）阻止并发写同一断点。
- **UI 与生命周期**：弹窗打开前在后台检查断点状态，提示可续传字节或已校验就绪状态，进度条从已下载进度起步；下载中提供「暂停」（保留 `.part` 与 `.part.json`）与「取消」（清理断点文件），关闭弹窗视为暂停；已校验安装包若安装阶段中断，下次跳过下载直接进入安装。

## 本机验证

环境：macOS（arm64），Rust 1.99.0。

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all --check` | 通过 |
| `scripts/check-i18n.sh` | 通过 |
| `scripts/check-dialect-branches.sh` | 通过 |
| `scripts/check-deps.sh` | 通过 |
| `scripts/check-raw-px.sh` | 通过 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 通过 |
| `cargo check -p xtask` | 通过 |
| `cargo test -p naviduck-util` | 33 项通过（含 `normalize_sha256`、`parse_sha256sums`、`parse_content_range`） |
| `env -u CARGO_TARGET_DIR cargo test -p naviduck` | `lib` 33 项通过（含 `update::tests` 23 项：302+Range+If-Range 续传、403 签名过期重解析、断流重连、200 降级、416 完整/损坏处理、tag/asset_id/损坏元数据丢弃、已校验安装包跳过下载、并发文件锁、限流识别）及 8 个集成测试套件全部通过 |

## 验证边界

- CI `Security Audit`（`cargo-deny` / `cargo-audit`）因上游新增漏洞 `RUSTSEC-2026-0620`（`curve25519-dalek 5.0.0`）失败，已通过 `cargo update -p curve25519-dalek` 升级至 `5.1.0` 修复，未新增豁免项；本地未安装 `cargo-deny` / `cargo-audit`，升级后由 CI 复跑验证。
- 网络流转与状态码由本地 `127.0.0.1` mock HTTP 服务实测验证；真实 GitHub Releases CDN 端到端链路及 Windows `GetDiskFreeSpaceExW` 分支待对应平台/发版验证。
