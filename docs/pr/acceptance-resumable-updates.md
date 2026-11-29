# 应用内更新断点续传验收记录

日期：2026-11-29。分支：`m15-resumable-updates`。对应 F-APP-018、F-REL-003，规格见 [151-resumable-updates.md](../design/151-resumable-updates.md)。规格已先单独提交：`c0b50ed`。

## 原有行为与本次改动

项目已有 GitHub Releases 应用内更新：读取 `latest.json`、选择稳定版或预发布版本、下载并检查 SHA-256，再交给平台安装逻辑。原下载器使用临时目录，开始新下载和取消时都会删除文件，因此不能跨应用进程续传。

- 下载缓存改为配置目录下的 `updates/<SHA-256>/download.part`，遵循 `NAVIDUCK_HOME`；以实际文件长度为断点。暂停、传输错误、关闭应用和进程被 kill 均保留已写入内容。每 4 MiB 同步数据，正常暂停或返回错误时再同步；断电后仍以文件系统保留下来的长度为准。
- 恢复时先重算已有前缀的摘要，再向原始资源地址发送 Range 请求，不保存 GitHub 临时重定向地址。校验 206 的 `Content-Range`、长度、总大小和内容编码后才追加。200 表示服务器忽略 Range，改为覆盖下载；416 最多触发一次不带 Range 的重试。
- 完整校验长度及 SHA-256 后才重命名并交给安装器。已完成的缓存或刚好写完的 `.part` 再次校验成功后直接复用，不再下载。摘要缺失、非法或不匹配均不能安装，损坏文件会被清理。安装包上限仍为 512 MiB。
- 同名不同摘要的包使用独立目录；文件锁防止同一包并发下载，锁持有到本次安装操作返回，kill 后由系统释放。安装失败保留已校验的包；macOS 就地替换成功只清理本包，不能删除其他版本的进度。
- 对话框增加已下载大小和保留进度的说明。下载时可点「暂停」，请求后禁用按钮并显示「正在暂停…」；结束后显示「继续更新」。Escape 或关闭对话框会请求暂停，对话框消失后不能自动开始安装；安装阶段禁止关闭。暂停遇到网络请求或读取失败时仍按暂停处理，不弹下载失败通知。
- 保持既有渠道选择、两天一次的启动检查和平台安装方式；中英文文案同步，没有新增依赖或调整全局界面尺寸。

## 可运行回归

`crates/naviduck/src/update/download_tests.rs` 使用隔离缓存目录和本机 HTTP 服务，覆盖：

1. 下载一部分后暂停，重建下载器，从磁盘断点发送 Range，最终内容与摘要一致；完整缓存可在资源地址离线时复用。
2. 真实子进程在写入前缀后阻塞，由父进程强制 kill；随后父进程创建新的下载器，取得已释放的文件锁并从记录的实际字节数继续下载，不复用子进程的任何内存状态。
3. 响应体提前结束时保留前缀；新下载器继续成功。暂停发生于失败的 HTTP 请求期间时返回暂停结果并保留原前缀。
4. 原始资源地址发生 302 重定向后仍携带 Range 和 identity 编码请求；清单大小未知时使用合法 `Content-Range` 的总大小。
5. 200 忽略 Range 时覆盖而不是追加；416 仅重试一次；错误范围、错误大小、异常编码和 HTTP 错误不改动原前缀；超限包不能进入安装器。
6. 已完成的 `.part` 离线校验与复用，完整缓存重校验，损坏文件清理；同名不同摘要隔离，名称不能逃出缓存目录，符号链接被拒绝，同一包的锁在交给安装逻辑时仍持有。

`crates/naviduck/src/update/ui_tests.rs` 复用生产更新对话框、真实按钮和下载任务，验证暂停按钮、禁用状态、继续更新按钮、真实 Range 下载及错误后的保存大小、Escape 关闭与焦点恢复、安装阶段的 Escape 守卫。

UI 测试中的「正在下载」起点由已播种的状态构造：GPUI 确定性执行器会内联轮询阻塞 I/O，不能让 HTTP 读取一直挂起再等待同一执行器点击暂停。按钮确实通过真实指针事件触发；传输暂停和进程 kill 的行为由独立下载回归验证。这不等同于一次真实桌面上并发网络与指针交互的端到端升级测试。

## 验证结果

| 检查 | 命令 / 证据 | 结果 |
| --- | --- | --- |
| 更新模块回归 | `env -u CARGO_TARGET_DIR cargo test -p naviduck --lib update:: --locked --offline -j 2` | 27 项通过；1 项渲染器截图测试默认忽略，已单独运行通过 |
| 全工作区测试 | `env -u CARGO_TARGET_DIR cargo test --workspace --no-fail-fast --locked --offline -j 2` | 通过，退出码 0；含单元、headless UI 和文档测试 |
| Clippy | `env -u CARGO_TARGET_DIR cargo clippy --workspace --all-targets --locked --offline -j 2 -- -D warnings` | 通过，退出码 0 |
| 格式与静态约束 | `cargo fmt --all --check`、`git diff --check`；`scripts/check-raw-px.sh`、`scripts/check-i18n.sh`、`scripts/check-dialect-branches.sh`、`scripts/check-deps.sh` | 通过；裸值检查在沙箱外运行 |
| 更新对话框浅深色截图 | `env -u CARGO_TARGET_DIR cargo test -p naviduck --lib update::ui::tests::update_dialog_snapshots --locked --offline -j 2 -- --ignored --exact --nocapture` | 8 张生成并逐张检查，通过 |
| 现有应用截图回归 | `env -u CARGO_TARGET_DIR cargo test -p naviduck --test snapshot --locked --offline -j 2` | 8 张生成并逐张检查，通过 |
| 依赖审计 | `cargo deny --all-features check`、`cargo audit`（本机使用临时安装在 `/tmp/naviduck-oracle-check-tools/bin/` 的工具） | 均成功；deny 的 advisories / bans / licenses / sources 通过，audit 报告既有策略允许的 21 条警告。本轮未修改依赖、锁文件或审计忽略项 |
| Docker 实库与查询解释 | `docker compose up -d --wait` | 拉取镜像时 Docker Hub 连接超时，未能启动；已执行 `docker compose down` 清理。未将工作区中由环境门禁提前返回的用例算作实库通过 |
| 网格、导航树、编辑器性能 | progress.md 第 5 节的 `spike` / `tree_spike` / `editor_spike` | 现有性能测量需 macOS / Metal，本轮 Linux 未验证 |

Rust 构建仍提示既有 `proc-macro-error2 2.0.1` 未来不兼容警告；Clippy 的 `-D warnings` 检查通过。

## 截图目测

Linux 实际 WGPU headless 渲染，输出位于本地 `target/snapshots/`，不提交测试图片：

- `update-saved-{light,dark}.png`：保留进度说明、已下载大小、「继续更新」和「以后再说」可见。
- `update-downloading-{light,dark}.png`：百分比、已下载与总大小、进度条及暂停按钮清晰。
- `update-pausing-{light,dark}.png`：「正在暂停…」按钮禁用，长度不裁切。
- `update-installing-{light,dark}.png`：安装阶段显示不定进度与阶段文案，没有关闭或暂停入口。
- `linux-{main,menu,preferences,oracle-connection}-{light,dark}.png`：现有主窗口、菜单、偏好设置和 Oracle 连接表单回归，无新增裁切或重叠。

上述 16 张截图均逐张打开检查，浅深色下的文案、控件和对话框布局可读。

## 使用方式与平台边界

1. 在应用中执行「检查更新」，选择「更新」。需要暂停时点击「暂停」，也可关闭对话框或退出应用。
2. 下次打开应用后重新执行「检查更新」；同一摘要的安装包会显示已下载大小，点击「继续更新」从磁盘断点继续。
3. 下载完成后先完整校验，再进入原有平台安装流程。macOS 可写 `.app` 就地替换并提示重启；Windows 启动安装程序；Linux 交给桌面打开包或 AppImage。Windows/Linux 仍可能需要系统安装交互。

本轮在 Linux 验证下载、进程恢复和 UI，没有在 macOS/Windows 原生系统上实际安装新发布版本，也没有执行真实 GitHub 发布包的整条升级链路。既有安装逻辑的本地替换、失败恢复和归档路径测试仍通过，不能据此宣称原生安装端到端已验。

恢复仍需重新获得同一更新的清单；若 latest/nightly 的摘要已改变则下载另一版本，不拼接旧内容。不自动安装、不改变两天一次的启动检查策略，不做差量更新。服务器不支持 Range 时会从零下载。暂停在数据块之间生效，阻塞中的连接或读取需要先完成或超时（请求全局上限 300 秒）。本轮没有缓存回收策略，旧版本残留允许手动清理配置目录的 `updates` 子目录后重下。
