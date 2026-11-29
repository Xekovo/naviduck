# Oracle 专属功能

M14 阶段 0 的驱动选型与技术验证见 [144-oracle.md](../../144-oracle.md)，基础接入边界见 [145-oracle-integration.md](../../145-oracle-integration.md)。以下保留完整目标清单，未实现的特性后续补齐。

2026-11-29：应用已接入 TCP + 服务名普通认证、模式导航、常用对象目录与只读 DDL，以及共享表查看器/读写事务/分页/SQL 编辑/文本解释能力，见 [基础接入验收](../../../pr/acceptance-oracle-integration.md)。F-ORA-001/002/004/005/006 为部分完成：TNS/SID/管理员认证、完整对象分类和各类设计器暂缓。F-ORA-003、007～013 未开始；普通账号取消、TLS/SSH、复杂类型与原始时区编辑同样暂缓，均不再阻塞基础接入。

| 编号 | 功能 | 摘要与验收要点 | 帮助页 |
| --- | --- | --- | --- |
| F-ORA-001 | 连接常规设置 | 连接类型（Basic、TNS），主机、端口、服务名或 SID，角色（Default、SYSDBA、SYSOPER）。 | con_gen_settings_oracle |
| F-ORA-002 | 模式 | 以模式为中心的导航；模式下的对象分类。 | oracle_schema |
| F-ORA-003 | 表设计器差异 | 存储参数、外部表属性、访问参数、检查与唯一约束。 | oracle_table |
| F-ORA-004 | 视图与实体化视图 | 视图、实体化视图（刷新方式、计划）。 | oracle_view, oracle_mview |
| F-ORA-005 | 过程、函数与包 | 过程、函数；包规范与包体编辑。 | oracle_function, oracle_package |
| F-ORA-006 | 其他对象 | 序列、同义词、类型、数据库链接、目录、Java 等。 | oracle_others |
| F-ORA-007 | 回收站 | 查看、还原、清除回收站中的对象。 | oracle_recycle_bin |
| F-ORA-008 | 维护 | 分析、验证结构、收集统计信息、重建索引。 | oracle_maintain |
| F-ORA-009 | 表空间 | 表空间常规、高级、存储设置。 | mysql_tablespace（同类页） |
| F-ORA-010 | 安全性 | 用户、角色设计器；维护用户（锁定、解锁、过期密码）。 | security_oracle_user, security_oracle_role, security_oracle_user_maintain |
| F-ORA-011 | PL/SQL 调试器 | 断点、单步、调用栈、变量；调试 Oracle 查询。 | debugger_oracle, query_debug |
| F-ORA-012 | 数据泵 | 数据泵导出与导入向导。 | oracle_data_pump, oracle_data_pump_export, oracle_data_pump_import |
| F-ORA-013 | 命令列界面差异 | SQL*Plus 风格命令。 | console |
