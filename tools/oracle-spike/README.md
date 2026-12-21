# Oracle Thin 驱动技术验证

独立的试验 workspace，精确锁定 `oracledb = "=26.0.0-beta.6"`，不链接 GPUI，不改变应用的驱动注册或依赖。规格见 [144-oracle.md](../../docs/design/144-oracle.md)，实测结果与接入条件见 [验收记录](../../docs/pr/acceptance-oracle-spike.md)。

应用的基础接入现由独立的 `crates/naviduck-oracle` 提供，范围与遗留见 [基础接入验收](../../docs/pr/acceptance-oracle-integration.md)。它复用本目录的一次性 Compose 数据库；容器运行期间，可用同一 `NAVIDUCK_ORACLE_PASSWORD` 执行 `cargo test -p naviduck-oracle --test live -- --ignored --nocapture`，以及 `cargo test -p naviduck-query oracle_plan_text -- --ignored --nocapture`。

需要 Rust 1.100 和运行中的 kiri；必要时先在另一个终端运行 `/usr/bin/kiri daemon`。以下命令只使用本试验的独立 Compose 项目；监听地址为 `127.0.0.1:15240`。

```sh
export NAVIDUCK_ORACLE_PASSWORD='local-spike-only-password'
/usr/bin/kiri compose -p naviduck-oracle-spike -f tools/oracle-spike/compose.yml up -d --wait
NAVIDUCK_ORACLE_REPORT=/tmp/naviduck-oracle-spike.json \
  cargo run --manifest-path tools/oracle-spike/Cargo.toml --locked
/usr/bin/kiri compose -p naviduck-oracle-spike -f tools/oracle-spike/compose.yml down --volumes
```

无论探针成功与否，最后都执行 `down --volumes`，移除可丢弃的测试数据库。测试密码只通过环境传入，报告不包含密码。

16 项探针逐项运行，即使某项失败也继续收集其余结果，最后清理本进程创建的对象。失败、panic 或清理失败均返回非零退出码。`PASS` 表示预期断言已被验证；其中普通账号取消、调用超时和 TLS 配置项包含已确认限制或仅配置核对，不能据此宣称产品支持这些能力。

测试用户固定为 `NAVIDUCK_SPIKE`，基础建表权限由镜像创建用户时赋予；初始化脚本补充视图、序列、过程和触发器权限，以及 `DBMS_SESSION` 执行权限，刻意不授予 `ALTER SYSTEM`。`SYSTEM` / `SYS` 仅用于 SID / SYSDBA 连接形式及管理员取消探测；普通目录与读写探针均使用测试用户。TNS 别名固定指向默认端点，修改主机或端口时应同时调整 `tns/tnsnames.ora`。

```sh
cargo fmt --manifest-path tools/oracle-spike/Cargo.toml --check
cargo clippy --manifest-path tools/oracle-spike/Cargo.toml --locked --all-targets -- -D warnings
```
