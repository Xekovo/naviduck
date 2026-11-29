# Oracle 基础接入验收

2026-11-29，分支 `m14-oracle-spike`，对应 [145-oracle-integration.md](../design/145-oracle-integration.md)。按用户确认的范围接入基础能力；暂缓特性不再阻塞首版，也不标记为完成。

## 可用范围

应用通过无 GPUI 的 `naviduck-oracle` 注册第九个内置驱动，精确锁定官方 `oracledb = "=26.0.0-beta.6"`，选择 Apache-2.0 许可，无需 OCI / Instant Client。session/headless 负责组合，功能 crate 通过能力选择行为。

| 路径 | 本批行为与证据 |
| --- | --- |
| 连接 | TCP 主机、端口、普通用户名/密码、必填服务名；服务名沿用 `general.database` 保存。默认 localhost:1521。SSL/SSH 页隐藏，后端拒绝这些配置。`form::tests`、headless 驱动注册/默认值检查及实库 ORA-01017 诊断覆盖 |
| 导航与 DDL | 当前服务 → 模式 → 表、视图、函数/过程、序列、索引、触发器；ALL_* 普通账号目录，列/注释/主外键/表子项/补全和 GET_DDL。正式实库调用全部八项目录方法，并核对各类 DDL |
| 表数据 | 筛选/排序、OFFSET/FETCH、计数、主键定位的基本增改删；公共 `commit::apply` 验证成功提交、整批失败回滚及已有事务内保存点。日期/时间/RAW 写回按列类型转换，隐藏主键也保留类型 |
| 查询 | 既有编辑器、结果与日志；共用扫描器支持 q/nq 字符串及以独立 `/` 行结束的 PL/SQL。ORA 错误保留诊断，不支持的复杂类型明确报错 |
| 解释 | EXPLAIN PLAN + DBMS_XPLAN 文本；只删除本次 statement_id 的计划行，不提交用户事务。专项实库证明解释 INSERT 不插入数据，随后 ROLLBACK 仍可撤销用户先前的 INSERT |
| 资源与会话 | 同步调用、ping、close 均走数据库运行时的阻塞线程；异步等待丢弃后底层调用仍登记，close 等其结束。超时恢复失败映射为会话失效/写入结果未知，不重放 SQL、不自动重连 |
| 界面边界 | 无取消句柄时停止按钮禁用，停止动作不伪造已取消状态；设计/新建入口按能力禁用，非表对象打开只读 DDL。headless `tabs` 同时验证 Oracle 禁用和已有 SQLite 草稿行为 |

查询编辑器内的普通 DML 沿用 Oracle 手动事务语义：执行后需显式 `COMMIT` 或 `ROLLBACK`。表查看器使用已有事务控件和提交流程。Oracle DDL 会隐式提交，不能保证回滚 DDL。

NUMBER 按十进制文本读取，实测 38 位整数无精度损失；DATE 与 TIMESTAMP(9) 保留相应精度；带时区值显示 UTC 时刻，原 offset 不保留。实库完整核对中文/补充平面字符、RAW、CLOB/NCLOB 各 432000 UTF-8 字节、BLOB 200000 字节。LOB 大值读取未截断；本批不承诺超过字符串字面量限制的大值写回。

## 验证环境与命令

Linux x86_64 / Rust 1.99.0，`/usr/bin/kiri` 运行固定摘要的 `ghcr.io/gvenzl/oracle-free:23-slim-faststart@sha256:cebd977833411a42170777d8e9ccf616a028a2bb137ae96498354ab6c7510268`；实际版本 `23.26.4.0.0`，服务 FREEPDB1，AL32UTF8 / AL16UTF16。所有目录和读写使用普通测试账号 NAVIDUCK_SPIKE，不授予 ALTER SYSTEM。

复现时设置一次性 `NAVIDUCK_ORACLE_PASSWORD`，不要将真实凭据写入仓库：

```sh
/usr/bin/kiri compose -p naviduck-oracle-spike -f tools/oracle-spike/compose.yml up -d --wait
env -u CARGO_TARGET_DIR cargo test -p naviduck-oracle --locked --test live -- --ignored --nocapture
env -u CARGO_TARGET_DIR cargo test -p naviduck-query oracle_plan_text --locked -- --ignored --nocapture
/usr/bin/kiri compose -p naviduck-oracle-spike -f tools/oracle-spike/compose.yml down --volumes
```

正式驱动实库测试两轮通过，新增任务退役检查后的完整运行耗时 36.32 秒；解释专项一项通过（1.24 秒）。两者失败时也会尝试清理测试对象，并显式关闭会话。阶段 0 的独立探针证据保留在 [原验收记录](acceptance-oracle-spike.md)。

| 工程检查 | 结果 |
| --- | --- |
| 全工作区单元与 headless | `cargo test --workspace --locked -j 2` 退出码 0；86 个测试目标（含 doctest）、498 passed、0 failed、2 ignored。两项 ignored 均为 Oracle 显式实库项，已按上述命令另行跑过。修正了 SQLite 未连接草稿能力判断、rustls 双实现冲突及新增图标后的资源数量断言 |
| fmt、clippy -D warnings、四项 check 脚本 | 全部通过；clippy 为 workspace/all-targets，四项为 raw-px、i18n、dialect-branches、deps |
| cargo audit / deny --all-features check | 退出码 0；保留已有 unmaintained/unsound/yanked、重复版本及 git 源警告，未新增豁免。chrono 除 GPUI 外也由 Oracle 传递引入，已修正原有忽略项注释 |
| Linux WGPU 截图 | 8 张全部生成并逐张查看：主窗口、菜单、偏好设置、Oracle 连接表单各浅/深色；服务名/1521 显示正常，无 SSL/SSH 页，布局未裁切。截图仅留在 `target/snapshots/` |
| 通用 MySQL/MariaDB/PostgreSQL/SSH 实库与 live_plans | Kiri 拉取 Docker Hub 镜像连接超时，未实跑；已清理独立对照 Compose 项目 |
| 三项 release 性能场景 | 本轮不作为性能验收：计时分支只在 macOS/Metal 下编译，Linux 入口为空；未虚报性能数字 |
| 测试容器 | 专项通过后已执行独立 Oracle 项目 down --volumes，删除一次性容器、测试数据和网络；保留 Kiri 全局守护进程 |

Oracle 依赖同时启用 aws-lc-rs，与原有 ring 共存。MySQL/Redis 在构造其默认 TLS 配置前经 `naviduck_db::runtime::init_tls_provider` 明确选择 ring，尊重宿主已安装的实现；原有 Redis SSL 配置测试覆盖该回归。Oracle、MongoDB、HTTP 客户端的配置使用各自显式选择的实现。

## 暂缓与后续

- 普通账号即时取消；关闭/重开可能等待当前调用结束。调用超时不等于取消，失败后可能丢失原事务。
- Oracle TLS/SSH、wallet、TNS/SID、SYSDBA/SYSOPER 表单和目标名校验。
- 表/对象专属设计器、实体化视图、包、同义词、类型、安全、维护、表空间、回收站、数据泵、调试器及 SQL*Plus 命令。
- OUT/游标结果、复杂原生 JSON/object/vector 映射、大值绑定写回、原始时区偏移编辑；任意查询缺少来源信息，结果保持只读。
- 旧 Oracle 版本、其他字符集和 macOS/Windows 原生验证；本次通过不推广为这些组合已支持。

本机无 Navicat `reference/` 导出资料，按 GPUI Kit 的 Coding/Design Guides 复用现有通用表单、命名 token 和能力入口；未新增尺寸，也未声称 Oracle 专属表单已像素对齐。
