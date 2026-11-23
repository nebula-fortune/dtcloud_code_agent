---
name: dtframe-module
description: 在 dt_frame 工作区的 dtadmin crate 内开发业务模块（五处改动流程、handler/路由/页面/SQL 三方言规范、测试写法与踩坑清单）
user-invocable: true
argument-hint: "[模块名] [--label 中文名] [--fields 字段1:类型,字段2:类型]"
---

# dt_frame 业务模块开发

用户给定的入参：$ARGUMENTS
（为空时先向用户确认模块名、显示名和字段，再动手。）

## 权威来源

本技能是操作手册，约定以工作区里的文档为准，两者冲突时听文档的：

- `AGENTS.md` — 命令、代码约定、已踩坑清单
- `docs/dev-guide.md` — 业务模块开发指南
- `README.md` — 模块对照表与各模块速览
- 参考实现：`crates/dtadmin/src/business.rs`（任务管理，最完整）、`business_customer.rs`（字典驱动）

## 0. 先确认你在哪

`crates/dtadmin/src/app.rs` 存在，说明这是 dt_frame 工作区检出，可以新增业务模块。

如果项目只是通过依赖引入 dt_frame、没有 `crates/dtadmin` 源码：dtadmin 没有插件或扩展机制，
业务模块写不进去。告诉用户需要在 dt_frame 工作区检出内开发（`dtcode new dtframe <name>` 新建一份）。

动手前先查重、查可复用的东西：

- `dtframe_modules(action="list")` — 已有哪些业务模块
- `dtframe_modules(action="crates")` — 每个 crate 对应的 GoFrame 原包与说明

## 1. 项目速览

dt_frame 是独立的全栈 Rust 企业级开发框架：35 个 `dt*` 前缀的 crate，外加管理后台
`dtadmin`（设计思想受 GoFrame 与 RuoYi 启发，0.2.2 起品牌独立化，文案以该仓库 README 为准）。
crate 名一律 `dt` 前缀；部分 crate 的 `Cargo.toml` 描述仍带 `gf: 原包路径` 标注，正逐步去除。

| 要做的事 | crate | 要点 |
|---|---|---|
| HTTP 服务、路由、中间件、静态文件、WebSocket、SSE | `dthttp` | 手写 HTTP/1.1；`Server::get/post/put/delete`；`:id` 路径参数 |
| 数据库 | `dtdb` | 链式 Model；SQLite 内置，MySQL 走 `dtmysql`，PostgreSQL 走 `dtpgsql` |
| 参数校验 | `dtvalid` | 规则串与 `#[derive(Validate)]` 派生宏 |
| 配置 | `dtcfg` | json/yaml/toml，点号路径，热更新 |
| 定时任务 | `dtcron` | 6 段 cron（秒 分 时 日 月 周） |
| 缓存、会话 | `dtcache`、`dtsession` | 可选 Redis 适配器 |
| 模板 | `dtview` | 轻量模板引擎，带过滤器管道 |
| 日志、指标、运行模式 | `dtlog`、`dtmetric`、`dtmode` | |
| 错误 | `dterror` | 框架错误码 50–99，业务码 1000 起 |
| 时间、转换、工具 | `dttime`、`dtconv`、`dtutil` | `dtconv::to_i64/to_f64/to_bool/to_string` 尽力转换 |

发布名与目录名不同的三个：`dt` → `dtframe`，`dtlog` → `dtframe-log`，`dterror` → `dtframe-error`
（crates.io 上原名字是别人的包）。所有内部依赖的版本集中在根 `Cargo.toml` 的 `[workspace.dependencies]`。

## 2. 一个业务模块 = 1 个新文件 + 4 处插入

| # | 改动 | 位置 |
|---|---|---|
| 1 | handler | `crates/dtadmin/src/{group}_{name}.rs`（新文件） |
| 2 | 模块声明 | `crates/dtadmin/src/lib.rs`：`pub mod {group}_{name};` |
| 3 | 路由注册 | `crates/dtadmin/src/app.rs` 的 `AdminApp::server()` |
| 4 | 页面配置 | `crates/dtadmin/static/app.js`：`PAGES['{group}/{name}/index'] = makeCrud({...})` |
| 5 | 建表与菜单种子 | `crates/dtadmin/sql/` 下 `init.sql`、`init.mysql.sql`、`init.postgres.sql` 三套 |

命名与内置的 `business_task` 一致：

| 项 | 规则 | 例（group=business，name=purchase_order） |
|---|---|---|
| 模块、文件、表 | `{group}_{name}` | `business_purchase_order` |
| 路由前缀 | `/{group}/{name}` | `/business/purchase_order` |
| 权限标识 | `{group}:{name}:{action}` | `business:purchase_order:list` |
| 页面组件 | `{group}/{name}/index` | `business/purchase_order/index` |

### 标准流程

1. **查重**：`dtframe_modules(action="list")`
2. **生成骨架**：

   ```
   dtframe_scaffold(
     name="purchase_order", label="采购订单",
     fields=[
       {"name": "code", "label": "订单编号", "type": "string", "required": true, "max_length": 64, "unique": true},
       {"name": "amount", "label": "金额", "type": "decimal"},
       {"name": "done", "label": "是否完成", "type": "bool"},
       {"name": "due_date", "label": "截止日期", "type": "date"}
     ])
   ```

   字段类型：`string` / `text` / `integer` / `decimal` / `bool` / `date` / `datetime`。
   `id` 与四个审计列（`create_by`、`create_time`、`update_by`、`update_time`）自动生成，不要声明。
   工具只写 handler 这个新文件；其余四处以“待应用片段”放进一个目录，并在结果里列出每个片段贴到哪。
3. **应用片段**：先读片段目录里的 `STEPS.md`，再逐个 `read_file` 片段、用 `edit_file` 插入。

   - `lib.rs`：`pub mod business_purchase_order;` 加进 `pub mod` 声明区。
   - `app.rs`：路由块整块贴进 `AdminApp::server()`，放在现有业务路由之后。块内已经按
     “具体路径在前、`:id` 在后”排好，不要拆开重排。
   - `app.js`：追加到其他 `PAGES[...] = makeCrud({...})` 之后。
   - 三套 SQL：建表段贴在 `-- ====== 种子数据 ======` 标记**之前**（紧挨标记上方）；
     菜单种子贴在文件末尾。三套必须同步。
4. **格式化与校验**：`cargo fmt -p dtadmin`，然后 `dtframe_validate(action="check")`。
5. **联调**：`dtframe_server(action="start")`；服务已在运行则用 `restart`。
6. **测试**：按第 7 节补集成测试，`dtframe_validate(action="test")`。
7. **提交前**：`cargo test --workspace` 跑两遍都通过；`node --check crates/dtadmin/static/app.js`。

## 3. handler 规范

handler 是普通函数：`pub fn list(db: &Arc<Database>, req: &Request) -> Response`。
响应工具都在 `crate::web`，业务代码统一 `use crate::web::*;`。

| 函数 | 用途 |
|---|---|
| `ok()` / `ok_msg(msg)` / `ok_data(value)` | 成功：`{"code":200,"msg":...}` |
| `table_data(total, rows)` | 分页列表：`{"code":200,"msg":"查询成功","total":n,"rows":[...]}` |
| `fail(msg)` / `fail_code(code, msg)` | 失败：`{"code":500,...}` |
| `m(db, "表名")` | 带 `camel_cols(true)` 的 Model，handler 写库一律走它 |
| `page_of(req)` | 读 `pageNum`、`pageSize`，默认 1 与 10 |
| `order_of(req, &["列", ...])` | 表头排序白名单；非法列或方向返回 `None` |
| `q(req, "k")` / `qi(req, "k")` | 取参数（路由、query、表单都算）字符串 / 整数 |
| `ids_of(req, "id")` | 逗号分隔的 id 列表 |
| `body_json(req)` | 请求体 JSON，解析失败得到 `Null` |
| `rows_json(&rows, &[])` / `row_json(&rec, &[])` | 记录转 JSON：键转 camelCase，第二个参数是要剔除的字段 |
| `now_str()` | 当前时间，格式 `Y-m-d H:i:s` |
| `csv_response(...)` / `xlsx_response(...)` | 导出 |

要点：

- **写库的键用 camelCase**（`"dueDate"`、`"createBy"`），`m()` 已开 `camel_cols`，会映射到 snake_case 列。
- **`where_eq`、`where_like` 的列名用 snake_case**：`camel_cols` 只对 `data()` 与 `where_map` 生效。
- `update` / `delete` 不带 WHERE 会被拒绝执行（返回 `INVALID_OPERATION`），别依赖“全表更新”。
- Model 的链式方法吃掉 `self`，所以要写成 `let mut m = ...; m = m.where_eq(...);`。
- 写操作入参用 `#[derive(Validate)]`，不要手写一串 if：

  ```rust
  use dtvalid::Validate as _; // 方法调用需要引入 trait

  #[derive(serde::Serialize, dtvalid::Validate)]
  struct FormReq {
      #[validate(field = "required|max-length:100", alias = "订单编号")]
      code: String,
      #[validate(field = "float", alias = "金额")]
      amount: String,
  }

  if let Some(e) = form.validate().err() {
      return fail(&e.to_string());
  }
  ```

  结构体字段都用 `String`，数值用 `dtconv::to_string(&body["amount"])` 取。空值会自动跳过除 `required` 外的规则。
  规则名：`required`、`min`、`max`、`between`、`length`、`min-length`、`max-length`、`in`、`not-in`、
  `regex`、`email`、`phone`、`date`、`integer`、`float`、`json`、`ip`。
- 行级权限用记录规则：`crate::system::record_rule::apply_rules(db, req, "表名", "read")` 返回一段 WHERE，
  读、写、删各查一遍（`"read"` / `"write"` / `"delete"`）。改操作要同时满足读规则和写规则。
- 前端表单的隐藏域把 `id` 当字符串回传：取 id 用 `dtconv::to_i64(&body["id"])`，别用 `as_i64()`。
- 别靠 `rows_affected` 判断记录存在：MySQL 在值没变化时报 0。
- 可选：`crate::chatter::append(db, "表名", id, &user, "动态文案")` 记业务动态；
  `crate::ws::broadcast_notice("文案")` 全员实时推送。

## 4. 路由、权限与守卫

一个标准模块的六个接口：

| 方法 | 路径 | 权限 | handler |
|---|---|---|---|
| GET | `/business/task/list` | `business:task:list` | `list` |
| POST | `/business/task/export` | `business:task:export` | `export` |
| GET | `/business/task/:id` | `business:task:query` | `get_one` |
| POST | `/business/task` | `business:task:add` | `add` |
| PUT | `/business/task` | `business:task:edit` | `edit` |
| DELETE | `/business/task/:id` | `business:task:remove` | `delete`（支持 `1,2,3` 批量） |

注册写法（`app.rs` 的 `AdminApp::server()` 内）：

```rust
let db0 = db.clone();
server.get("/business/task/list", guard("business:task:list", move |req, _n| {
    let db = db0.clone();
    async move { crate::business::list(&db, &req) }
}));
```

- **具体路径必须注册在 `:id` 参数路由之前**，否则 `/business/task/export` 会被 `/business/task/:id` 吃掉。
- `guard("权限", handler)`：会话权限里有 `*:*:*`（超管）或这一条才放行，否则返回 `{"code":403}`。
- 认证中间件会给请求注入 `user_id`、`user_name`、`dept_id`、`roles`、`permissions`，handler 用 `req.param("user_name")` 取。
- 免登录路径是 `app.rs` 认证中间件里的 `PUBLIC` 白名单；业务接口不要往里加。
- 定时任务扩展：`jobs::TaskRegistry::register("my.task", ...)`，之后在界面里配置 `my.task(参数)` 调度。

## 5. 页面配置（makeCrud）

`static/app.js` 里一条配置生成完整的增删改查页面，表格排序、分页、搜索、按钮权限判断都自带：

```js
PAGES['business/customer/index'] = makeCrud({
  title: '客户', api: '/business/customer', idKey: 'id', perms: 'business:customer',
  export: '/business/customer/export',
  search: [
    { k: 'name', t: '客户名称' },
    { k: 'level', t: '客户等级', dict: 'customer_level' },
  ],
  columns: [
    { k: 'id', t: '编号' },
    { k: 'name', t: '客户名称' },
    { k: 'level', t: '客户等级', dict: 'customer_level' },
    { k: 'createTime', t: '创建时间' },
  ],
  form: [
    { k: 'id', type: 'hidden' },
    { k: 'name', t: '客户名称', required: true },
    { k: 'level', t: '客户等级', type: 'radio', dict: 'customer_level', def: '0' },
    { k: 'remark', t: '备注', type: 'textarea', full: true },
  ],
});
```

- `perms: 'business:customer'` 自动推导按钮级 `:add`、`:remove`、`:edit`、`:list`、`:export`、`:import`，与后端 `guard` 一一对应。
- `columns`、`form` 的键用 camelCase（`createTime`），因为接口返回的行已经是 camelCase；`search` 的键就是传给后端的 query 参数名。
- 表单控件 `type`：缺省是文本框；`textarea`、`number`、`date`、`hidden`；`radio` 与 `select` 配 `dict`（字典类型）或 `options`。
- 其他开关：`canAdd`、`canEdit`、`canDelete`、`importUrl`、`rowActions`。
- 列表页的 `api + '/list'`、新增 `POST api`、修改 `PUT api`、删除 `DELETE api/{ids}`，后端路由要与此对齐。
- `static/style.css` 的颜色一律用 `var(--xxx)` 主题变量，支持亮暗双主题。
- **改完 `static/*` 必须重启联调服务**：三件前端文件是编译期嵌入二进制的。

## 6. 建表与菜单种子（三方言）

启动时 `AdminApp::init_with_db` 按数据库方言选一套 SQL，并按含“种子数据”的那行注释把文件切成两段：

- 标记**之前**是 DDL，每次启动都执行，所以建表要写成 `CREATE TABLE IF NOT EXISTS`；
- 标记**之后**是种子，只在库是空的时候执行。

因此：

- **新表的 DDL 必须放在标记之前。** 放到后面只会在空库执行，存量库永远没有这张表。
  （上游 0.2.1 曾把 9 张后加的表放到标记之后，存量库升级缺表——已在 dt_frame 修复，
  并由 `crates/dtadmin/tests/init_sql.rs` 守护不变量；仍一律放标记之前。）
- **标记词“种子数据”全文件只能出现一次。** 切分按首次出现定位：标记行之前的注释里
  出现这四个字会把切分点拉到那里，真正的 DDL 段会被挤进“仅空库执行”段。
  `dtframe_scaffold` 生成的片段注释已避开这个词；自己写注释时同样注意。
- 种子必须幂等：SQLite `INSERT OR IGNORE`，MySQL `INSERT IGNORE`，PostgreSQL `ON CONFLICT DO NOTHING`。
  PostgreSQL 文件里有少数历史行写的是 `INSERT IGNORE`，不要照抄，PostgreSQL 不认这个语法。
- 三套文件改同一处内容，列类型对照：

  | 含义 | SQLite | MySQL | PostgreSQL |
  |---|---|---|---|
  | 自增主键 | `INTEGER PRIMARY KEY AUTOINCREMENT` | `INT AUTO_INCREMENT PRIMARY KEY` | `SERIAL PRIMARY KEY` |
  | 短文本 | `TEXT` | `VARCHAR(n)` | `VARCHAR(n)` |
  | 长文本 | `TEXT` | `TEXT` | `TEXT` |
  | 整数 | `INTEGER` | `INT` | `INT` |
  | 金额 | `REAL` | `DECIMAL(18,2)` | `NUMERIC(18,2)` |
  | 布尔 | `INTEGER` | `TINYINT` | `SMALLINT` |
  | 日期时间 | `TEXT` | `VARCHAR(32)` | `VARCHAR(32)` |

- 菜单是 `sys_menu` 的一行（类型 `C`），按钮权限是挂在它下面的 `F` 行。字段顺序：
  `menu_id, menu_name, parent_id, order_num, path, component, query, route_name, is_frame, is_cache,
  menu_type, visible, status, perms, icon, create_by, create_time, update_by, update_time, remark`。
  菜单 id 在三套文件里要一致且不冲突；内置业务菜单挂在父目录 4（“业务演示”）下。
- 没有迁移框架。给旧库补列照 `init_with_db` 里 `totp_secret` 的做法：查一次列，失败再 `ALTER TABLE`。
- 仓库根目录有一份已提交的 `dtadmin.db`。不要用默认配置在根目录启动服务，那会改写它；
  联调用 `dtframe_server` 或 `scripts/start-ui.ps1`，它们把库放在别处。

## 7. 测试写法

接口层测试起一个真实的后台服务，用 HTTP 客户端走全链路（参考 `crates/dtadmin/tests/admin.rs`）：

```rust
let (base, db) = spawn_admin().await;                 // 临时 SQLite，验证码已关
let client = Client::new();
let token = login(&client, &base, "admin", "Tiger1974").await.unwrap();
let r = authed(&token).get(&format!("{}/business/task/list", base)).await.unwrap();
assert_eq!(r.json_value()["code"], 200);
```

- `spawn_admin()` 返回 `(地址, db)`；`login()` 返回 token；`authed(&token)` 得到带 `Authorization` 头的客户端。
- 登录密码随版本变过（历史为 admin123，现为 Tiger1974），照抄本仓库 `tests/admin.rs` 的现值即可。
- 第二个用户 `ry`（与 admin 同一个种子密码）是受限角色（`common`），用来测权限拒绝与记录规则。
- **断言查 JSON 的 `code`，不是 HTTP 状态码**：`fail()` 返回的是 HTTP 200。
- 测试标注 `#[tokio::test(flavor = "multi_thread")]`。
- 改了权限或菜单种子的测试：种子只在空库写入，每个测试的库都是新的，直接断言即可。

写测试时的硬规矩（并行跑，出过事）：

- 进程级全局单例（ws hub、指标计数器）被共享，**不要断言精确数量**，用增量下限：先取 `before`，再断言 `>= before + n`。
- 进程级配置类测试放到独立的 `tests/*.rs` 文件（独立进程）。
- 测试里的监听收集器**禁止无限 `accept()`**：必须 `set_nonblocking(true)` 加轮询加总限时，否则并行时偶发挂死整个测试进程。
- 定时任务相关测试参考 `tests/ext.rs`（含 misfire、活动提醒样例）。
- 依赖真库（MySQL 3307 / PostgreSQL 5433 / Redis 6379）的测试在服务不可达时自动跳过，不会失败。

## 8. 联调服务

用 `dtframe_server` 工具，细节见技能 `dtframe-server`。三条必须记住：

- 联调服务用独立的构建目录 `target-ui`，不锁工作区的 `cargo test`。**别手工 `cargo run` 起服务**，那会锁住构建产物。
- 改了 Rust 代码、`static/*`、`sql/init*.sql` 都要 `dtframe_server(action="restart")`。
- 改了种子数据要重新灌库：`dtframe_server(action="restart", reset_db=true)`。
- “页面表现陈旧”先确认服务真的重启了，再排查代码。

## 9. 踩坑清单

每一条都真实浪费过轮次：

1. **写源码用 `write_file` / `edit_file`**，不要用 python 或 bash heredoc 注入：heredoc 会吃掉回车与部分转义。
2. **从 Git Bash 调 PowerShell** 时管道里的 `$_.Property` 会被 bash 破坏。结束进程用不带管道的命令：`taskkill //F //IM dtadmin-server.exe`。
3. **`.ps1` 脚本必须 UTF-8 BOM**，否则 PowerShell 5 下中文乱码。
4. **联调服务必须用独立的 `CARGO_TARGET_DIR=target-ui`**，否则锁住 workspace 构建产物，`cargo test` 报拒绝访问。
5. **联调“表现陈旧”先查 exe 是否真的重编译了**：结束旧的 `dtadmin-server.exe` 后重启才可信。
6. **`dthttp` 对 GET/HEAD 自动加内容 ETag 与 304**：接口“返回旧数据”时，先 `fetch(url, {cache: 'no-store'})` 或用 curl 对比，浏览器可能拿了 304。
7. **测试监听收集器禁止无限 `accept()`**（见第 7 节）。
8. **并行测试不要对全局单例做精确断言**（见第 7 节）。
9. **dtvalid 剥引号只剥一层**：用 `strip_prefix` / `strip_suffix`，`trim_matches('"')` 会误剥转义结尾的 `\"`。
10. `crates/dtadmin/src/mail.rs` 含字面 NUL 字节（AUTH PLAIN 协议），读取工具会拒绝打开这个文件，非必要不看。
11. 具体路由注册在 `:id` 之前；`fail()` 是 HTTP 200；分页默认值用 `if <= 0` 给，不要 `clamp`
    （`0.clamp(1, 200)` 得到 1，而想要的默认是 10）。
12. 建表 DDL 放在“种子数据”标记之前；PostgreSQL 种子不用 `INSERT IGNORE`（见第 6 节）。

## 10. 改框架本身（`dt*` crate）时

- 新 crate 一律 `dt` 前缀；0.2.2 起品牌独立化，描述与文案以该仓库 README 的现行口径为准。
- `Cargo.toml` 的 `description` 写清用途，README 的模块对照表同步更新。
- 每个 crate 的公开 API 都有测试；保持零警告。
- 版本号集中在根 `Cargo.toml`：`[workspace.package].version` 加上 `[workspace.dependencies]` 里每一行内部依赖的 `version`，升级时全部一起改（30 多处）。
- 提交与推送按该仓库 `AGENTS.md` 的约定：全量 `cargo test --workspace` 连跑两遍都通过后再提交。
- Rust 工具链用 stable（CI 即如此），1.82 起可编译。

## 11. 词汇对照：别把 DTCloud / Odoo 的做法带进来

dt_frame 吸收过若干 Odoo 特性，词汇相近但机制完全不同。这是一个 Rust 项目：没有 Python、没有 venv、
没有 `odoo-bin`、没有 XML 视图、没有 `--addons-path`。

| 说法 | 在 DTCloud / Odoo 里 | 在 dt_frame 里 |
|---|---|---|
| 模块 | `addons` 目录下一个带 `__manifest__.py` 的包 | dtadmin crate 内的一组改动：handler + 路由 + 页面配置 + SQL（第 2 节） |
| 模型 | Python ORM 类，字段即属性 | 只是表名字符串：`m(db, "business_task")` |
| 视图 | XML（list / form / kanban） | `makeCrud({...})` 这段 JS 配置 |
| 权限 | `ir.model.access.csv`、安全组 | `sys_menu.perms` 的 `模块:实体:动作` 加后端 `guard()` |
| 记录规则、域 | `ir.rule`、Python 域表达式 | `sys_record_rule` 表加字符串 DSL `[("列","=","值")]` |
| 升级 | `-u 模块` 同步表结构 | 没有升级步骤：DDL 每次启动幂等执行，补列写 `ALTER TABLE` |
| 控制器 | `http.Controller` 类 | 普通函数 `fn(db, req) -> Response` |
| 测试 | `TransactionCase`，`--test-enable` | 起真实服务的 HTTP 集成测试，`cargo test -p dtadmin` |
