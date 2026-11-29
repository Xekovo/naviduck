# Oracle 驱动阶段 0 验收记录

本文保留阶段 0 完成时的范围与结论；后续已按用户确认的基础范围接入应用，当前状态见 [基础接入验收](acceptance-oracle-integration.md)。

2026-11-29，分支 `m14-oracle-spike`，对应 [144-oracle.md](../design/144-oracle.md)。结论：**有条件继续官方 Thin 路线**。连接、目录、常用类型、LOB、事务和分页满足本阶段判据；普通账号停止查询、超时后的事务丢失处理以及 TLS/SSH 仍是正式接入的条件。应用尚未注册 Oracle 驱动，F-ORA 产品功能均未实现。

## 1. 可复现环境

| 项目 | 实际值 |
| --- | --- |
| 日期 / 平台 | 2026-11-29；Linux x86_64；Rust 1.99.0 |
| 驱动 | 官方 `oracledb = "=26.0.0-beta.6"`，crates.io 发布源码，未打补丁；无需 OCI / Instant Client |
| 驱动许可 | `UPL-1.0 OR Apache-2.0`，可选择 Apache-2.0；依赖许可检查通过 |
| crate 校验和 | `03813952b1aeba41b54330ea0fb993c0807c785720ff0b9c3e2c8385c1eda9fe`，见独立 Cargo.lock |
| 容器运行时 | `/usr/bin/kiri`，Kiri 0.2.2，Docker 兼容 API 1.47 |
| 镜像 | `ghcr.io/gvenzl/oracle-free:23-slim-faststart`，linux/amd64 |
| 镜像摘要 | `sha256:cebd977833411a42170777d8e9ccf616a028a2bb137ae96498354ab6c7510268`；Compose 已按此摘要固定 |
| 实库 banner | `Oracle AI Database 26ai Free Release 23.26.4.0.0`，版本 `23.26.4.0.0`；记录实际 banner，不把标签中的 23 当作另一个实测版本 |
| 服务 / 字符集 | `FREEPDB1`；`AL32UTF8` / `AL16UTF16` |
| 端口 / 用户 | `127.0.0.1:15240`；独立普通账号 `NAVIDUCK_SPIKE` |

探针、初始化 SQL、TNS 别名及运行说明在 [tools/oracle-spike](../../tools/oracle-spike/README.md)。该目录是独立 Cargo workspace，使用独立 lockfile 和忽略的 target，不改变应用 workspace、生产依赖或驱动注册。所有对象只在可丢弃的验证数据库中创建。

空库运行及其后的重复运行均为 `16 passed, 0 failed; cleanup ok`，退出码 0。原始逐项证据和耗时分别见 [空库 JSON](../../tools/oracle-spike/results/2026-11-29-cold.json) 与 [重复运行 JSON](../../tools/oracle-spike/results/2026-11-29-warm.json)。16 项中 15 项连接实库，最后一项只检查配置。`PASS` 表示预期断言成立，包含对限制的确认，不能解释成所有产品能力通过。

## 2. 逐项结果

| 探针 | 结果 / 核对内容 |
| --- | --- |
| `connection_and_authentication` | 版本、服务、SID/serial 可读；错误密码保留 ORA-01017；错误服务返回结构化 `InvalidServiceName` 和类似 ORA-12514 的诊断 |
| `descriptor_tns_sid` | Easy Connect、完整服务描述符、tnsnames.ora 别名、SYSTEM 的 `SID=FREE` 根容器连接及 SYSDBA 认证成功 |
| `catalog_and_ddl` | 普通用户读取 13 类 ALL_* 目录，核对列类型/字符长度语义/可空性、主外键、索引、注释及源码；函数和过程实际执行；GET_DDL 的 CLOB 读回 938 字节且含主键和 NCLOB 定义 |
| `unicode_and_bindings` | 引用中文表列名、简繁中文、补充平面字符、看似 SQL 的文本、位置/具名参数完整往返；空串与 NULL 都读为 None |
| `types_and_metadata` | NUMBER(38) 的 38 位数字按字符串精确读回；负小数、DATE、TIMESTAMP(9)、TIMESTAMP WITH TIME ZONE、RAW、BINARY_FLOAT/DOUBLE、NULL 及列名/precision/scale 可读；受影响行数为 1/1/0/1；ORA-12899 和 ORA-00942 后连接可用 |
| `lob_materialized` | CLOB、NCLOB 各 208000 个 Unicode 标量 / 432000 个 UTF-8 字节；BLOB 200000 字节；提交后用另一连接逐字节核对，全等 |
| `lob_locators` | 三种 locator 可 trim/write；另一连接用 4096 字节缓冲循环读取并逐字节比对，全等；CLOB/NCLOB 大小为 240000 个 Oracle UTF-16 单元，BLOB 为 200000 字节 |
| `transactions_and_savepoints` | 两连接证明默认不自动提交，commit/rollback 和 SAVEPOINT/ROLLBACK TO 成功；RELEASE SAVEPOINT 返回 ORA-00900；BEGIN TRANSACTION 返回 ORA-06550 / PLS-00103 |
| `ddl_implicit_commit` | ALTER TABLE 隐式提交之前的 INSERT；随后的 rollback 不撤销 DML 或 DDL |
| `pagination_and_incremental_fetch` | 确定排序下 OFFSET/FETCH 与 ROWNUM 包装均得 4991–5000；prefetch=7 / fetch=13 连续读取 5000 行不漏不重；提前丢弃 cursor 后原连接可查询 |
| `explain_and_schema_context` | EXPLAIN PLAN + DBMS_XPLAN.DISPLAY 得到 9 行计划，包含 SELECT STATEMENT 与 INDEX UNIQUE SCAN；CURRENT_SCHEMA 切到 SYSTEM 后能回读并恢复 |
| `ordinary_cancel_permission` | 测试用户没有 ALTER SYSTEM；普通账号取消返回 ORA-01031；这是停止功能缺口的证据 |
| `admin_cancel_and_session_reuse` | SYSTEM 取消实际正在 DBMS_SESSION.SLEEP 的会话；从发出取消到原调用返回约 3ms / 1ms，得到 ORA-01013；SID/serial 未变，原会话可复用，已有未提交 INSERT 保留且可回滚 |
| `call_timeout_and_session_reuse` | 200ms 超时约 417ms / 410ms 后返回 UnableToRecover，随后 ping 证实原连接不可用；新连接可查询；等待旧事务释放表锁后证明未提交写入没有提交 |
| `blocking_worker_contract` | 编译断言 Connection/Cursor 为 Send + Sync；将连接移入 tokio::spawn_blocking 后查询成功 |
| `tls_configuration_surface` | TCPS、DN 选项及 PEM wallet API 编译/解析成功；仅为配置核对，没有进行 TLS 或 SSH 握手 |

## 3. 失败定位与接入条件

首轮原探针为 12 项通过、3 项失败。三项没有跳过，后续均补充了核对：

- 目录：最初 15 秒的调用超时不足。将 GET_DDL 调用预算改为 60 秒后，空库与重复运行的完整目录组分别耗时 19.2 / 17.0 秒并读回完整定义。保留普通读写的 15 秒预算；不据此认定驱动有目录缺陷。
- 时间值：`2026-11-28 12:34:56.123456789 +08:00` 经 OracleTimestamp 返回 `2026-11-28T04:34:56.123456789Z`。发布源码 `src/ora_type/timestamp.rs` 只保留 UTC 标志，没有原始 offset 字段。修正探针，核对转换后的准确时刻及纳秒；另用服务端 TO_CHAR 证明原始偏移仍可取得。正式接入必须明确显示及编辑策略，不能声称直接映射会保留原始时区。
- 超时：预期的 CallTimeoutExceeded 实际可能变成 UnableToRecover。发布源码 `src/client/mod.rs::recover_from_error` 在发送 interrupt/reset 后恢复失败就关闭连接。本机两轮都确认连接不可复用。探针接受这一已确认限制，并继续显式验证新连接、未提交数据和旧锁释放。最初清理碰到 ORA-00054，正是服务端仍在退出旧调用；补上锁释放检查和清理的 DDL_LOCK_TIMEOUT 后，两轮清理成功。

正式接入前必须处理以下边界：

1. **停止查询**：发布版 Connection 的公开 API 没有 cancel/break 方法。管理员 ALTER SYSTEM CANCEL SQL 的成功不能推广为普通账号能力。普通账号路径需等待上游公开取消能力，或另行设计经权限审核的受限服务端取消接口；不能默认要求或暗授 ALTER SYSTEM。若“任意普通账号都能停止查询”是首版硬条件，应再验证依赖 OCI 的备选驱动，本阶段尚未验证它。
2. **超时与恢复**：CallTimeoutExceeded 与 UnableToRecover 要分别映射，后者必须使旧会话失效并报告事务丢失。不能用重连或重复执行原 SQL 隐藏错误，也不能把固定调用超时当作用户即时取消。此次锁释放验证最多等待 5 秒，完整超时探针约 3.1 秒，417ms / 410ms 只是原调用返回耗时。
3. **事务 SQL**：不能照搬 BEGIN TRANSACTION；正式方言需验证 Oracle 起事务策略。现有 `release_savepoint_sql -> Option<String>` 已能表达不发 RELEASE，需返回 None；`transactional_ddl` 应为 false。当前通用批提交仍要求一条开始语句，正式接入时须核对这条路径，而非仅验证驱动 commit/rollback。
4. **执行模型**：同步驱动只能在数据库运行时的阻塞线程使用；Connection 内部共享 client 的互斥锁，Send + Sync 不代表可在同一连接上并发执行/取消。适配层要继续遵守编辑器自持会话与元数据会话隔离，不占用 GPUI 或 tokio 异步执行线程。
5. **TLS/SSH**：源码 `src/transport.rs` 使用 rustls 和系统外置的 PEM wallet（`ewallet.pem`），默认使用 webpki roots，wallet 可提供证书及私钥。`negotiate_tls` 使用 ADDRESS 的 host 作为 TLS ServerName；未找到公开的“套接字连接本地转发地址、证书仍校验原主机名”的独立配置。DN 选项可解析不等于已证实本地 DN 校验行为。正式接入需验证自定义 CA、客户端证书、证书不匹配拒绝，以及 SSH 转发中的目标名保持；本阶段全部保留未验证。
6. **范围**：只实测这一精确 beta 版本与上述 Linux/amd64 数据库组合，未证明旧版 Oracle、其他字符集、macOS/aarch64 或 Windows 兼容性。驱动还传递依赖 chrono；正式依赖接线时需重新审计并记录，不能套用仅针对 gpui 的历史解释。

## 4. 工程验证与清理

复现命令见 [探针 README](../../tools/oracle-spike/README.md)。本机原始报告通过 `NAVIDUCK_ORACLE_REPORT` 写到 `/tmp`，上述两份 JSON 是成功运行结果的留档，不含密码。

| 检查 | 结果 |
| --- | --- |
| 独立探针 check / fmt / clippy -D warnings | 通过；真正的实库检查由 cargo run 执行，不以空单元测试代替 |
| 工作区 fmt / clippy -D warnings / 四项 scripts/check-* | 通过；四项为 raw-px、i18n、dialect-branches、deps |
| cargo test --workspace --locked | 单元测试与 headless UI 全部通过；未设置 LIVE 环境变量的实库测试不算实跑 |
| 工作区与独立探针 cargo audit | 退出码 0；工作区保留已有 unmaintained / unsound / yanked 警告，含 heapless 0.9.3、rustix 1.1.5；未新增豁免或修改生产 lockfile |
| 工作区与独立探针 cargo deny --all-features check | advisories / bans / licenses / sources 全部通过；保留重复版本、已有 git 源及未命中的允许项警告 |
| Linux snapshot | 六张浅深色主窗口、菜单和偏好设置截图生成并逐张查看；仅留在 target/snapshots |
| 三项 release 性能命令 | 命令可编译运行，但其计时逻辑仅在 macOS + Metal 下编译；Linux 为空 main，不能作为性能验收 |
| 通用 MySQL/MariaDB/PostgreSQL/SSH 实库、live_plans | 启动前置连续两次在 Docker Hub 拉取时网络超时，本轮未跑；与成功从 GHCR 获取的 Oracle 试验分开记录 |

最终运行清理成功后执行独立 Compose 项目的 `down --volumes`，停止并移除本次可丢弃的 Oracle 测试数据库及其网络；通用测试 Compose 也已执行 down。应用依赖及界面没有改动。
