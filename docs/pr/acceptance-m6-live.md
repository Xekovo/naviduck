# M6 实库验证与遗留收尾

2026-12-12，macOS，分支 `m6-live-verification`，基于 `main` 的 `10c2a15`。本次补验[批次 A](acceptance-m6-batch-a.md)、[批次 B](acceptance-m6-batch-b.md)、[批次 C](acceptance-m6-batch-c.md) 留下的三库与性能检查，不代替这些批次的界面验收。

## 复现

```sh
docker compose up -d --wait mysql mariadb postgres ssh
NAVIDUCK_LIVE=1 cargo test -p naviduck-db -p naviduck-schema -p naviduck-query -p naviduck-transfer --lib --test live --locked
docker compose down
```

只测 M6 可把中间一行换成 `NAVIDUCK_LIVE=1 cargo test -p naviduck-transfer --test live --locked -- --nocapture`。没有 `NAVIDUCK_LIVE=1` 时跳过容器操作。`tests/live.rs` 仅使用 Compose 在回环地址映射的 13306、13307、15432 端口，不读取应用已保存的连接；每个测试独立创建临时数据库与目录，结束后删除。`integration.yml` 的关系库任务已接入，以下为本机结果，不代表远端 CI 已运行。

本机按上述工作流运行，单元与实库合计 146 项通过、0 失败，1 项 Oracle 专用测试忽略。用最终锁文件单独复跑 `naviduck-transfer --test live`，4 项全部通过（10.01 s）。本次续验复跑完整命令，仍为 146 项通过、0 失败、1 项忽略，其中 `naviduck-transfer --test live` 4 项用时 8.66 s。执行 `docker compose down` 后确认项目无残留容器。

## 三库用例与修复

| 功能 | MySQL 8.4、MariaDB 11、PostgreSQL 16 的共同断言 |
| --- | --- |
| F-QRY-015 运行 SQL 文件 | 遇重复键继续，事务中成功两条、错误一条；另一次在第 25 条成功后停止。两次都显式回滚并另开连接确认表为空。让测试会话独自空闲过期，确认首条写入返回连接丢失、结果未知，即使开启继续也不重放、不写入下一条。 |
| F-QRY-016 转储 SQL 文件 | 先执行含过程或函数、触发器、视图和双向外键的脚本，按两行一批导出，删除临时库并同名重建空库后回放。逐行比较空串、NULL、中文与转义字符、精确小数、微秒时间、空及非空二进制值；另查两个方向的外键、调用过程并通过视图验证触发器生效。 |
| F-IO-001 导入向导 | CSV 新建表追加、更新、追加或更新、仅追加新键、删除、复制，每一步均查库比对。重复键中断复制后原数据不变；遇错继续只跳过错误行。复制 10 万行时在首批后停止，开启继续仍保留原表。 |
| F-IO-002 导出向导 | 每库导入 10 万行带中文、逗号和引号的 CSV，按主键每页 2,048 行导出，与输入逐字节比较。分别在第一页和最后一个不足整页的批次停止，均验证已有目标文件未被覆盖。 |

首次回放发现两处问题：MySQL / MariaDB 的空 BLOB 生成了非法的 `0x`，现改用 `X''`；PostgreSQL 在被引用表创建前就生成了外键，现由驱动分离外键并在表数据与索引之后恢复，普通对象 DDL 保持内联外键。

导入管线不再一次积累整份文件：同步读取线程与异步写库之间最多排队两批，每批请求 500 行。SQLite 回归让读取器等待首批实际写入后再返回错误，验证先写后读完、失败回滚且不丢失原记录。此约束针对管线排队，不保证每个格式解码器的内部内存占用相同。按表事务只保证支持事务的表内写入，不撤销已提交表和非事务 DDL。

## 性能与工程检查

- PostgreSQL `large_script`：生成超过 51 MiB 的 SQL，1,024 次 `INSERT`，每条含带分号的美元引号字符串；检查文件完整消费、记录数与字符串长度总和。单独以 `/usr/bin/time -l` 运行 debug 测试二进制（不计 Cargo 构建），测试用时 3.29 s，进程墙钟时间 9.33 s，最大 RSS 92,078,080 字节，包含运行时和驱动，不含数据库容器。
- 对话框基准：`NAVIDUCK_M6_SPIKE=1 cargo test -p naviduck-transfer --test dialogs large_script_frame_baseline -- --nocapture`。SQLite 执行 53,496,921 字节脚本，以末尾写入及 `DatabaseChanged` 通知验证完成。复用下文的帧采样逻辑后，debug 下耗时 615.68 ms，采集 21 帧，p95 14.02 ms，最大 14.60 ms。帧样本包含 headless 调度、事件处理和渲染，不含每次采样间的 16 ms 休眠；不是屏幕刷新率或性能门槛。
- Metal release 示例均运行完成。网格逐行 / 跳跃滚动 p95 为 4.82 / 6.49 ms，导航树 1.49 / 1.69 ms；5 万行 SQL 编辑器逐行 / 跳跃滚动 p95 为 2.48 / 2.54 ms。部分采样与截图任务重叠，数字只作本机记录。
- `cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings` 与 `scripts/check-{raw-px,i18n,dialect-branches,deps}.sh` 均通过。
- `cargo test --workspace --locked`：625 项通过、0 失败、2 项 Oracle 专用测试忽略，包含 10 万行 CSV / XLSX 编解码回归。此命令未设置实库及基准环境变量，不能代替容器测试或单独的对话框基准，两组数字不累加。
- `cargo test -p naviduck --test snapshot --locked` 单独运行通过。逐对查看 `target/snapshots/m6-*.png` 的 9 组浅深色截图：SQL 运行与转储、结果导出、连接导入导出与冲突、导入导出向导及高级选项，未见按钮越界或对话框内容重叠。截图仅保留在本地。
- 依赖审计：首次 `cargo deny --all-features check` 检出 `p521 0.14.0`（`RUSTSEC-2026-0662`）。锁定到 `0.14.1` 并同步 `ecdsa 0.17.1`、`elliptic-curve 0.14.3` 后，`cargo deny` 与 `cargo audit` 均通过。未添加忽略项；`cargo audit` 仍有 31 条允许的警告。

## 导出向导基准

批次 C 的 `fixtures_import` 测量 6 列数据的编解码耗时。本次另测 `F-IO-002` 的完整表导出路径：SQLite 创建 10 万行 `users(id, email)`，通过 headless 对话框选表并导出全部字段，CSV 按行、XLSX 按单元格流式核对列名、每个值、顺序及文件末尾。两种格式均通过。这里不测一次性返回结果集的已保存查询。

```sh
cargo test -p naviduck-transfer --test dialogs --locked --no-run
# 将路径替换为上一行输出的 Executable tests/dialogs.rs 括号中的实际路径。
dialogs=target/debug/deps/dialogs-实际哈希
for format in csv xlsx; do
    NAVIDUCK_M6_EXPORT_SPIKE=$format /usr/bin/time -l "$dialogs" --exact large_export_frame_baseline --nocapture
done
```

每种格式单独启动 debug 测试进程。macOS `/usr/bin/time -l` 的最大 RSS 包含建库、GPUI 初始化、导出和校验，不含 Cargo；不是导出器单独分配的内存。从点击「开始」返回到出现「在访达中显示」按钮采样，耗时包含帧间等待，不含后续文件校验。单帧统计包括推进模拟时钟、处理事件和渲染，不含 16 ms 的帧间休眠。p95 按升序取第 ⌈0.95 × 帧数⌉ 个样本；CSV 帧数少，p95 等于最大值。这些数字用于本机对照，不是性能门槛。

采样期间另有 release 构建和 Metal 截图任务运行。

| 格式 | 导出耗时 | 帧数 | 帧耗时 p95 | 最大帧耗时 | 测试进程最大 RSS（字节） |
| --- | ---: | ---: | ---: | ---: | ---: |
| CSV | 379.70 ms | 8 | 75.71 ms | 75.71 ms | 56,655,872 |
| XLSX | 2.20 s | 89 | 19.88 ms | 28.38 ms | 60,129,280 |

## 未覆盖范围

`m6-import-conn` 浅深色截图中，中文界面的缺失路径、HTTP 隧道与未知驱动诊断仍为英文。布局检查通过不代表这些解析器文案已本地化。

本地 `reference/` 没有真实 Navicat `.ncx` 样本。现有脱敏 fixture 不能代表所有版本的嵌套分组 XML；待取得授权的脱敏样本后再核对。三服务端向导实测用 CSV，其他格式见批次 C 的编解码与往返回归。Oracle、达梦等独立环境不在这次三库验收范围内。
