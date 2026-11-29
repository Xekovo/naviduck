# 144 Oracle 驱动技术验证

对应 M14 阶段 0。专属功能编号见 [db/oracle/features.md](db/oracle/features.md)，实际结果与复现命令写入 [验收记录](../pr/acceptance-oracle-spike.md)。本阶段只确定驱动路线与接入条件，不注册应用驱动，不改变连接表单或其他界面。

## 1. 候选与环境

- 主候选：Oracle 官方纯 Rust Thin 驱动 `oracledb = "=26.0.0-beta.6"`，UPL-1.0 OR Apache-2.0；以 crates.io 发布源码为准，不使用尚未发布的 main。无需 OCI / Instant Client。
- 官方目前将其标为预发布，API 和功能可能变化。验证通过只代表本次精确版本与实库组合，不代表所有 Oracle 版本。
- 基线服务器：Oracle Free 23，`gvenzl/oracle-free:23-slim-faststart`，使用 kiri 的 Docker 兼容接口；优先 GHCR 镜像源。记录实际镜像摘要、数据库版本、架构和字符集。容器只绑定 `127.0.0.1:15240`，测试使用独立普通用户，管理员连接只用于明确标记的权限与取消探测。
- 探针放 `tools/oracle-spike/`，独立 Cargo workspace、独立 lockfile，不把候选依赖加入应用。所有创建的对象仅在可丢弃的验证数据库中操作；结束后关闭验证容器。
- 备选为依赖 OCI 的社区 `oracle` 驱动，仅在主候选出现阻塞缺陷时进一步验证，本阶段不提前引入。

## 2. 必测项与判据

| 项 | 对应功能 | 判据 |
| --- | --- | --- |
| 连接与诊断 | F-ORA-001、F-CONN-010 | Easy Connect 服务名、完整描述符、TNS 别名、SID 管理员连接；错误密码保留 ORA-01017，错误服务明确失败；版本、服务名、SID/serial 可读取 |
| 目录与 DDL | F-ORA-002–006、F-NAV-002、F-INFO-002 | 普通账号可读取可见模式、对象、列、主外键、索引、触发器、注释和源码；`DBMS_METADATA.GET_DDL` 的 CLOB 能完整取得 |
| 中文与值映射 | F-DATA-003、F-QRY-007 | 引用中文标识符、中文/补充平面字符、绑定参数、NULL/空串、38 位 NUMBER、日期时间、RAW、列元数据与受影响行数均可核对 |
| LOB | F-DATA-011 | 超过 64 KB 的 CLOB、NCLOB、BLOB 写入读回逐字节一致；默认物化读取及 locator 分块读取分别验证，不能以只核对长度代替内容 |
| 事务 | F-DATA-004 | 双连接可见性验证提交与回滚；SAVEPOINT/ROLLBACK TO 可用；验证 DDL 隐式提交及 RELEASE SAVEPOINT 是否支持，记录现有通用提交路径的接入缺口 |
| 分页与增量读取 | F-DATA-008、F-QRY-007 | 有确定排序的 OFFSET/FETCH 与 ROWNUM 包装得到同一页；小 fetch/prefetch 读取 5000 行不漏不重；提前丢弃 cursor 后连接可复用 |
| 解释与上下文 | F-QRY-006、F-QRY-008 | EXPLAIN PLAN + DBMS_XPLAN 可读；ALTER SESSION SET CURRENT_SCHEMA 切换后能回读实际模式 |
| 取消、超时与恢复 | F-QRY-006 | 记录公开取消 API 是否存在；分别验证普通账号与管理员的 ALTER SYSTEM CANCEL SQL，核对取消延迟、原会话复用与未提交事务；调用超时后显式检查可复用性，不将超时等同于用户取消 |
| 执行模型与 TLS | F-CONN-005、F-CONN-006 | 编译检查 Connection 可移到阻塞线程，实测调用在阻塞线程运行；核对 TCPS、证书、SSH 目标名的公开配置能力。没有配置 TLS 实库时只标源码核对，不能宣称 TLS 通过 |

前六项中的连接、目录、常用类型、LOB、事务和分页是继续 Thin 路线的必要条件；失败必须定位到可复现用例，不能静默跳过。取消若只能依赖额外管理权限，结论必须标为「有条件继续」，并明确普通账号的停止功能缺口；不得把管理员成功等同于普通账号具备取消能力。TLS、旧版服务器与其他平台未经实测时保留为后续条件。

## 3. 接入边界

验证结论确定后，正式接入另立任务：新增不依赖 GPUI 的 `naviduck-oracle`，按 `Driver` / `Session` / `Relational` / `Dialect` 契约接线；差异经方言能力表达，不按产品 ID 分支。需要补连接参数、事务 SQL、词法或取消能力时，先补完整接入规格。PL/SQL 调试器、数据泵、包设计器、表空间与权限设计器不在本阶段范围。

## 4. 验收清单

- [x] 精确依赖版本、许可、镜像摘要与实库版本已记录。
- [x] 必测项均有可复跑探针及真实结果，失败和未验证项明确列出。
- [x] 取消的普通权限与管理权限结果分开记录。
- [x] 给出 Thin 路线继续、有条件继续或改用备选的结论。
- [x] progress.md 与 Oracle 功能清单同步，不把技术验证标为产品功能已完成。
- [x] 测试容器已停止；未改应用驱动注册与生产依赖。

2026-11-29 阶段 0 结论为「有条件继续」，原始探针结果及普通账号停止查询、超时恢复、时间映射、TLS/SSH 接入条件见 [验收记录](../pr/acceptance-oracle-spike.md)。
