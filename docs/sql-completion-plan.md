# SQL 补全改进方案

以统一 SQL 插件的 `Complete` 请求和编辑器实际安装 ZIP 后的行为为验收入口。原先已有 14 种方言的代表词条测试，新增用例覆盖本轮实测的缺口。

| 顺序 | 交付 | 验收 |
| --- | --- | --- |
| 1 | 扩充通用词表及 PostgreSQL、SQLite、T-SQL 的常用项 | `COALESCE`、`DATE_TRUNC`、`JSONB_BUILD_OBJECT`、`STRFTIME`、`TRY_CAST` 可补出，14 种方言的已有候选继续通过 |
| 2 | 按 SQL 词法识别光标位置 | 注释和字符串内关闭补全，退出后恢复。UTF-8 光标和词中接受候选时能准确替换整个词 |
| 3 | 从当前 SQL 文档解析对象和查询作用域 | 在表位置补当前文档定义的表及本语句内的 CTE，在 `o.` 后只给别名可解析的列。支持带引号的名字、CTE 列别名和子查询输出列 |
| 4 | 发布及自动验收 | 运行插件测试，重建 ZIP，验证真实安装与升级、方言切换和已有诊断，运行宿主全量测试 |

本轮对象候选使用当前缓冲区的未保存文本。表定义从缓冲区读取，CTE 和查询别名按语句和查询作用域解析。SQLFluff 继续提供诊断。

注释、字符串与带引号的标识符按方言区分。 [PostgreSQL 词法规则](https://www.postgresql.org/docs/current/sql-syntax-lexical.html) · [SQLite 内置函数](https://www.sqlite.org/lang_corefunc.html)

## 0.1.1 验收结果

- 插件的 8 项单元测试通过，Rust 格式检查和原生及 WASM Clippy 检查通过。[插件检查日志](../../nanobug/test-output/sql-completion-improvement/plugin-checks.log)
- 12 项真实 ZIP 集成测试通过。覆盖 14 种方言、0.1.0 升级、SQLFluff 运行期间的列补全，以及接近 120 KiB 传输上限的迁移脚本。安装和升级使用临时插件配置。[集成测试日志](../../nanobug/test-output/sql-completion-improvement/release-sql.log)
- 宿主工作区默认套件通过 718 项，另行运行的 2 项 SQLFluff 语言服务器测试也通过。[宿主测试日志](../../nanobug/test-output/sql-completion-improvement/workspace.log) · [SQLFluff 日志](../../nanobug/test-output/sql-completion-improvement/sqlfluff.log)
- 主仓库和语言插件工作区的打包脚本均成功。源码目录和宿主汇总目录里的 ZIP 哈希一致。[安装包](../dist/nanobug-sql-plugin.zip)
