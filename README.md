# Nanobug SQL 插件

支持 14 种 SQL 方言的统一插件，0.2.0 需要支持语言配置声明和按模块启动语言服务器的 Nanobug 构建。插件使用同级 `nanobug` 项目中的 `plugins/sdk`。

## 构建与安装

在插件目录生成 WASM。

```powershell
cargo build --release --locked --offline --target wasm32-unknown-unknown
```

在同级 `nanobug` 仓库根目录打包并验证多语言插件说明。

```powershell
cargo run --locked --offline --example package_plugins -- sql
```

安装包位于本目录的 `dist/nanobug-sql-plugin.zip`，同时汇总到主仓库的 `dist/language-plugins/`。也可从主仓库运行 `./Build.ps1 -Plugin sql` 生成汇总目录中的 ZIP。在 Nanobug 的插件管理面板选择「本地 ZIP 安装」。

## 补全

补全使用当前方言的关键字和函数，也从当前缓冲区（包括未保存的内容）读取 `CREATE TABLE`、CTE 和查询输出列。例如 `SELECT o.tot FROM (SELECT 8 AS total) AS o;` 中的 `o.tot` 可补为 `o.total`。注释和字符串内暂停建议。

## 源码

- `nanobug-plugin.toml` 声明方言 ID、专用后缀、共享模块、命令、状态栏文案、SQLFluff 和 H2 的启动参数及所需权限。
- `detect.js` 提出项目预启动和 dbt 目录排除规则。
- `sql.scm` 提供共享的语法捕获，包括表、列、别名、绑定参数和数值。
- `src/guest.rs` 对接文档语法、补全和格式化事件。
- `src/format.rs` 在 WASM 内执行 `sqlformat`，检查格式化前后的词法单元并拒绝不安全的脚本改写。
- `src/completion/` 负责词法分析、查询作用域和对象补全，`src/keywords.rs` 保存方言词表。

配置目录规则和切换方言的方式见主仓库的[使用指南](../nanobug/docs/使用指南.md#语言插件)。

## 旧版高亮适配

主仓库的 `plugins/languages/queries/sql/` 保存兼容旧包所需的两份查询。`original.scm` 对应本仓库提交 `7a4577a09ce4f5b90ca127a19cb16ff98ff83b32` 中的 `sql.scm`，`replacement.scm` 来自 0.2.0 的 `sql.scm`。仅在旧包兼容行为需要修正时更新替代查询，常规发布只修改插件内的 `sql.scm`。

## 旧版格式化适配

旧包发出 `FormatLanguage` 请求时，隔离运行时使用由本仓库构建的独立 WASM 模块。它与当前插件共用 `src/format.rs`。常规打包无需此步骤。需要更新兼容模块时，从插件根目录执行以下命令，并用旧 ZIP 回归验证。

```powershell
cargo build --locked --offline --target wasm32-unknown-unknown --target-dir target --profile compatibility --features legacy-format
Copy-Item -LiteralPath target/wasm32-unknown-unknown/compatibility/nanobug_sql_plugin.wasm -Destination ../nanobug/plugins/languages/formatters/sqlformat.wasm
```
