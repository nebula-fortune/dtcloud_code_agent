# 飞书对接模块设计文档

> 模块名: `feishu_integration`  
> DTCloud 版本: 18  
> 位置: `~/.dtcloud-code/dtcloud/addons_ai/feishu_integration/`

---

## 1. 概述

在 DTCloud 中创建 `feishu_integration` 模块，实现与飞书（Feishu/Lark）的完整对接，包含：
- 消息推送（飞书机器人 Webhook + 主动发消息）
- OAuth 登录（飞书 OpenID 登录 DTCloud）
- 通讯录同步（飞书成员/部门 → DTCloud res.partner）
- 事件订阅（飞书消息/审批事件 → DTCloud 业务）

---

## 2. 架构

```
飞书开放平台
    │
    ├── Webhook 事件推送 ───→ Controller (feishu_webhook)
    ├── OAuth 授权回调 ───→ Controller (feishu_oauth_callback)
    │
DTCloud feishu_integration 模块
    │
    ├── models/feishu_app.py       ← App 配置
    ├── models/feishu_user.py      ← 飞书用户映射
    ├── models/feishu_message.py   ← 消息记录
    ├── models/feishu_event.py     ← 事件日志
    │
    ├── controllers/               ← HTTP 端点
    ├── wizards/                   ← 通讯录同步向导
    ├── data/cron_sync_contacts.xml ← 定时同步任务
```

---

## 3. 模型层

### 3.1 `feishu.app` — 应用配置

| 字段 | 类型 | 说明 |
|------|------|------|
| name | Char | 应用名称 |
| app_id | Char | 飞书 App ID |
| app_secret | Char | 飞书 App Secret（read_only） |
| encrypt_key | Char | 加密密钥（read_only） |
| verification_token | Char | 验证 Token（read_only） |
| active | Boolean | 是否启用 |

### 3.2 `feishu.user` — 飞书用户映射

| 字段 | 类型 | 说明 |
|------|------|------|
| open_id | Char | 飞书 OpenID（唯一索引） |
| user_id | Char | 飞书 UserID |
| name | Char | 姓名 |
| email | Char | 邮箱 |
| avatar_url | Char | 头像URL |
| mobile | Char | 手机号 |
| department_ids | Many2many | 部门ID列表（JSON存储） |
| partner_id | Many2one(res.partner) | 关联 DTCloud 联系人 |
| last_sync_date | Datetime | 最后同步时间 |

### 3.3 `feishu.message` — 消息记录

| 字段 | 类型 | 说明 |
|------|------|------|
| message_id | Char | 飞书消息 ID |
| sender_open_id | Char | 发送者 OpenID |
| content | Text | 消息内容（JSON） |
| msg_type | Selection | text/card/image |
| direction | Selection | in/out |
| state | Selection | sent/delivered/failed |
| created_at | Datetime | 创建时间 |
| error_message | Text | 错误信息 |

### 3.4 `feishu.event` — 事件日志

| 字段 | 类型 | 说明 |
|------|------|------|
| event_type | Char | 事件类型 |
| raw_payload | Text | 原始事件JSON |
| processed | Boolean | 是否已处理 |
| error_message | Text | 处理错误 |
| created_at | Datetime | 接收时间 |

---

## 4. 控制器层

### 4.1 `/api/feishu/webhook` (http, auth=none)

接收飞书事件推送。处理流程：
1. 验证签名（Encrypt Key + HMAC-SHA256）
2. 解析事件 JSON
3. 写入 `feishu.event` 日志
4. 根据 event_type 分发处理
5. 返回空 200

支持事件类型：
- `im.message.receive_v1` — 接收消息
- `approval.approval.updated_v3` — 审批更新
- 可扩展其他事件

### 4.2 `/api/feishu/oauth/authorize` (http, auth=public)

发起 OAuth 授权，重定向到飞书授权页面。

### 4.3 `/api/feishu/oauth/callback` (http, auth=public)

OAuth 回调处理：
1. 获取授权码 code
2. 调用飞书 API 换取 access_token
3. 获取用户信息（open_id, user_id）
4. 查找/创建 feishu.user
5. 关联/创建 res.partner
6. 登录 DTCloud

### 4.4 `/api/feishu/token` (json, auth=user)

获取/刷新 tenant_access_token（缓存2小时）。

---

## 5. 业务功能

### 5.1 通讯录同步

**Wizard** `feishu.sync.wizard`：
- 选择部门（可选）
- 执行同步：拉取飞书成员 → 匹配/创建 res.partner
- 显示同步结果

**Cron** 定时增量同步：
- 每30分钟执行
- 按 update_time 过滤增量数据
- 更新已有关联用户

### 5.2 消息推送

模型方法 `_send_feishu_message(open_id, content)`：
- 支持 text / card / image 类型
- 调用飞书 API 发送
- 记录到 `feishu.message`
- 失败时记录错误

### 5.3 接收消息

Webhook 处理 `im.message.receive_v1`：
- 解析消息内容
- 写入 `feishu.message`
- 可扩展：触发业务逻辑（如创建工单）

---

## 6. 安全

- `security/ir.model.access.csv` — 四模型权限控制
- 凭证字段 read_only，通过配置向导录入
- Webhook 签名验证防止伪造
- OAuth 回调验证 state 参数

---

## 7. 文件结构

```
feishu_integration/
├── __init__.py
├── __manifest__.py
├── controllers/
│   ├── __init__.py
│   └── feishu_controller.py
├── models/
│   ├── __init__.py
│   ├── feishu_app.py
│   ├── feishu_user.py
│   ├── feishu_message.py
│   └── feishu_event.py
├── wizards/
│   ├── __init__.py
│   ├── feishu_sync_wizard.py
│   └── feishu_sync_wizard.xml
├── data/
│   └── cron_sync_contacts.xml
├── security/
│   └── ir.model.access.csv
├── views/
│   ├── feishu_app_views.xml
│   └── feishu_menus.xml
├── tests/
│   ├── __init__.py
│   └── test_feishu.py
└── i18n/
    └── feishu_integration.pot
```

---

## 8. 分步实施

1. **P0** — 基础框架：models, __manifest__, security, menus
2. **P1** — App 配置管理 + Token 管理
3. **P2** — Webhook 接收 + 事件日志
4. **P3** — OAuth 登录
5. **P4** — 通讯录同步（Wizard + Cron）
6. **P5** — 消息推送 API
7. **P6** — 测试 + i18n
