# 飞书对接模块实施方案

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**目标：** 在 DTCloud 18 中创建 `feishu_integration` 模块，实现飞书消息推送、OAuth 登录、通讯录同步、事件订阅四大功能。

**架构：** 4 个核心模型 + 1 个 Controller + 1 个同步向导 + 1 个定时任务。所有 HTTP 端点通过 Controller 暴露，业务逻辑封装在模型方法中。

**技术栈：** DTCloud 18 ORM, Python 3.8+, 飞书开放平台 API (requests 调用)

## 全局约束

- DTCloud 18 框架，导入路径必须用 `from dtcloud import ...`
- XML 根标签必须用 `<odoo>`
- 文件头必须包含 `# -*- coding: utf-8 -*-` + `# Part of DTCloud...`
- 模块位置：`~/.dtcloud-code/dtcloud/addons_ai/feishu_integration/`
- 所有字符串用 `_()` 包裹以支持 i18n
- 遵循 AGENTS.md 中的命名/代码规范

---

## 文件清单

| 文件 | 职责 |
|------|------|
| `__manifest__.py` | 模块声明 |
| `__init__.py` | 模块导入入口 |
| `models/__init__.py` | 模型导入入口 |
| `models/feishu_app.py` | 飞书应用配置模型 |
| `models/feishu_user.py` | 飞书用户映射模型 |
| `models/feishu_message.py` | 消息记录模型 |
| `models/feishu_event.py` | 事件日志模型 |
| `controllers/__init__.py` | 控制器导入入口 |
| `controllers/feishu_controller.py` | HTTP 端点 |
| `wizards/__init__.py` | 向导导入入口 |
| `wizards/feishu_sync_wizard.py` | 通讯录同步向导 |
| `wizards/feishu_sync_wizard.xml` | 向导视图 |
| `data/cron_sync_contacts.xml` | 定时同步任务 |
| `security/ir.model.access.csv` | 权限矩阵 |
| `views/feishu_app_views.xml` | App 配置视图 |
| `views/feishu_menus.xml` | 菜单定义 |
| `tests/__init__.py` | 测试导入 |
| `tests/test_feishu.py` | 单元测试 |

---

### Task 1: 模块骨架 + __manifest__ + __init__

**Files:**
- Create: `feishu_integration/__manifest__.py`
- Create: `feishu_integration/__init__.py`
- Create: `feishu_integration/models/__init__.py`
- Create: `feishu_integration/controllers/__init__.py`
- Create: `feishu_integration/wizards/__init__.py`
- Create: `feishu_integration/tests/__init__.py`

- [ ] **Step 1: 创建 __manifest__.py**

```python
# -*- coding: utf-8 -*-
# Part of DTCloud. See LICENSE file for full copyright and licensing details.

{
    'name': '飞书对接',
    'version': '1.0.0',
    'summary': '飞书开放平台对接模块',
    'description': """
飞书对接模块
==========
- 消息推送（飞书机器人 Webhook + 主动发消息）
- OAuth 登录（飞书 OpenID 登录 DTCloud）
- 通讯录同步（飞书成员/部门 → DTCloud 联系人）
- 事件订阅（飞书消息/审批事件 → DTCloud 业务）
""",
    'author': 'DTCloud',
    'website': 'https://www.dtcloud.com',
    'license': 'LGPL-3',
    'category': 'Uncategorized',
    'depends': ['base'],
    'data': [
        'security/ir.model.access.csv',
        'views/feishu_app_views.xml',
        'views/feishu_menus.xml',
        'wizards/feishu_sync_wizard.xml',
        'data/cron_sync_contacts.xml',
    ],
    'installable': True,
    'application': False,
}
```

- [ ] **Step 2: 创建根 __init__.py**

```python
# -*- coding: utf-8 -*-
# Part of DTCloud. See LICENSE file for full copyright and licensing details.

from . import models
from . import controllers
from . import wizards
```

- [ ] **Step 3: 创建各子目录 __init__.py**

`models/__init__.py`:
```python
from . import feishu_app
from . import feishu_user
from . import feishu_message
from . import feishu_event
```

`controllers/__init__.py`:
```python
from . import feishu_controller
```

`wizards/__init__.py`:
```python
from . import feishu_sync_wizard
```

`tests/__init__.py`:
```python
from . import test_feishu
```

- [ ] **Step 4: 验证**

确认所有文件创建完成，目录结构正确。

- [ ] **Step 5: Commit**

```bash
git add addons_ai/feishu_integration/__manifest__.py addons_ai/feishu_integration/__init__.py addons_ai/feishu_integration/models/__init__.py addons_ai/feishu_integration/controllers/__init__.py addons_ai/feishu_integration/wizards/__init__.py addons_ai/feishu_integration/tests/__init__.py
git commit -m "feat: feishu_integration - module skeleton"
```

---

### Task 2: 模型 — feishu.app (飞书应用配置)

**Files:**
- Create: `feishu_integration/models/feishu_app.py`

**Interfaces:**
- Produces: `feishu.app` 模型，提供 `_get_tenant_access_token()` 方法获取/刷新 token

- [ ] **Step 1: 创建 feishu_app.py**

```python
# -*- coding: utf-8 -*-
# Part of DTCloud. See LICENSE file for full copyright and licensing details.

import json
import logging
import requests
from datetime import datetime, timedelta
from dtcloud import models, fields, api, _
from dtcloud.exceptions import UserError

_logger = logging.getLogger(__name__)


class FeishuApp(models.Model):
    _name = 'feishu.app'
    _description = '飞书应用配置'
    _order = 'name'

    name = fields.Char(string='应用名称', required=True, index=True)
    app_id = fields.Char(string='App ID', required=True, help='飞书开放平台创建应用后获取的 App ID')
    app_secret = fields.Char(string='App Secret', required=True, readonly=True,
                             help='飞书开放平台创建应用后获取的 App Secret')
    encrypt_key = fields.Char(string='Encrypt Key', readonly=True,
                              help='事件订阅加密密钥')
    verification_token = fields.Char(string='Verification Token', readonly=True,
                                     help='事件订阅验证 Token')
    active = fields.Boolean(string='启用', default=True)

    # Token 缓存字段
    tenant_access_token = fields.Char(string='Tenant Access Token', readonly=True, default='')
    token_expires_at = fields.Datetime(string='Token 过期时间', readonly=True)

    @api.model
    def get_active_app(self):
        """获取当前启用的应用配置"""
        app = self.search([('active', '=', True)], limit=1)
        if not app:
            raise UserError(_('未找到启用的飞书应用配置，请先在设置中配置'))
        return app

    def _get_tenant_access_token(self):
        """获取或刷新 tenant_access_token"""
        self.ensure_one()
        now = datetime.now()

        # 检查缓存是否有效（提前 5 分钟刷新）
        if self.tenant_access_token and self.token_expires_at:
            expires = fields.Datetime.from_string(self.token_expires_at)
            if now < expires - timedelta(minutes=5):
                return self.tenant_access_token

        # 刷新 token
        url = 'https://open.feishu.cn/open-apis/auth/v3/tenant_access_token/internal'
        headers = {'Content-Type': 'application/json'}
        body = {
            'app_id': self.app_id,
            'app_secret': self.app_secret,
        }
        try:
            resp = requests.post(url, headers=headers, json=body, timeout=10)
            data = resp.json()
            if data.get('code') != 0:
                raise UserError(_('获取飞书 Token 失败: %s', data.get('msg', '未知错误')))

            new_token = data['tenant_access_token']
            expires_in = data.get('expire', 7200)
            expires_at = now + timedelta(seconds=expires_in)

            self.write({
                'tenant_access_token': new_token,
                'token_expires_at': fields.Datetime.to_string(expires_at),
            })

            _logger.info('飞书 Token 刷新成功，过期时间: %s', expires_at)
            return new_token

        except requests.RequestException as e:
            raise UserError(_('请求飞书 API 失败: %s', str(e)))

    def action_refresh_token(self):
        """手动刷新 Token"""
        self.ensure_one()
        self._get_tenant_access_token()
        return {'type': 'ir.actions.act_window_close'}
```

- [ ] **Step 2: 验证模型字段完整性**

确认所有字段类型正确，`_get_tenant_access_token()` 逻辑完整。

- [ ] **Step 3: Commit**

```bash
git add addons_ai/feishu_integration/models/feishu_app.py
git commit -m "feat: feishu_integration - feishu.app model with token management"
```

---

### Task 3: 模型 — feishu.user + feishu.message + feishu.event

**Files:**
- Create: `feishu_integration/models/feishu_user.py`
- Create: `feishu_integration/models/feishu_message.py`
- Create: `feishu_integration/models/feishu_event.py`

**Interfaces:**
- Produces: `feishu.user`（OpenID 唯一索引）、`feishu.message`、`feishu.event` 三个模型

- [ ] **Step 1: 创建 feishu_user.py**

```python
# -*- coding: utf-8 -*-
# Part of DTCloud. See LICENSE file for full copyright and licensing details.

import logging
from dtcloud import models, fields, api, _

_logger = logging.getLogger(__name__)


class FeishuUser(models.Model):
    _name = 'feishu.user'
    _description = '飞书用户'
    _order = 'name, open_id'

    open_id = fields.Char(string='飞书 OpenID', required=True, index=True, unique=True)
    user_id = fields.Char(string='飞书 UserID', index=True)
    name = fields.Char(string='姓名')
    email = fields.Char(string='邮箱')
    mobile = fields.Char(string='手机号')
    avatar_url = fields.Char(string='头像 URL')
    department_ids = fields.Text(string='部门 ID 列表', help='JSON 格式的部门 ID 列表')
    partner_id = fields.Many2one('res.partner', string='关联联系人', ondelete='restrict')
    last_sync_date = fields.Datetime(string='最后同步时间')
    active = fields.Boolean(string='启用', default=True)

    def _sync_from_feishu(self, user_data):
        """从飞书 API 返回的数据同步到本地"""
        self.ensure_one()
        vals = {
            'name': user_data.get('name'),
            'email': user_data.get('email'),
            'mobile': user_data.get('mobile'),
            'avatar_url': user_data.get('avatar_url'),
            'department_ids': user_data.get('department_ids'),
            'last_sync_date': fields.Datetime.now(),
        }
        # 清理空值
        vals = {k: v for k, v in vals.items() if v}
        self.write(vals)

    def _ensure_partner(self):
        """确保关联的 res.partner 存在，不存在则创建"""
        self.ensure_one()
        if self.partner_id:
            return self.partner_id

        partner = self.env['res.partner'].search([
            ('email', '=', self.email),
            ('type', '=', 'contact'),
        ], limit=1)

        if partner:
            self.write({'partner_id': partner.id})
            return partner

        # 创建新联系人
        partner = self.env['res.partner'].create({
            'name': self.name,
            'email': self.email,
            'type': 'contact',
        })
        self.write({'partner_id': partner.id})
        _logger.info('为飞书用户 %s 创建联系人 (partner_id=%s)', self.name, partner.id)
        return partner
```

- [ ] **Step 2: 创建 feishu_message.py**

```python
# -*- coding: utf-8 -*-
# Part of DTCloud. See LICENSE file for full copyright and licensing details.

from dtcloud import models, fields, api, _


class FeishuMessage(models.Model):
    _name = 'feishu.message'
    _description = '飞书消息记录'
    _order = 'created_at desc'

    message_id = fields.Char(string='消息 ID')
    sender_open_id = fields.Char(string='发送者 OpenID')
    content = fields.Text(string='消息内容')
    msg_type = fields.Selection([
        ('text', '文本'),
        ('card', '卡片'),
        ('image', '图片'),
        ('file', '文件'),
        ('audio', '音频'),
        ('media', '视频'),
        ('interactive', '交互式卡片'),
        ('share_chat', '分享群聊'),
        ('share_user', '分享用户'),
        ('post', '富文本'),
    ], string='消息类型', default='text')
    direction = fields.Selection([
        ('in', '接收'),
        ('out', '发送'),
    ], string='方向', required=True)
    state = fields.Selection([
        ('sent', '已发送'),
        ('delivered', '已送达'),
        ('failed', '发送失败'),
    ], string='状态', default='sent')
    created_at = fields.Datetime(string='创建时间', default=fields.Datetime.now)
    error_message = fields.Text(string='错误信息')
```

- [ ] **Step 3: 创建 feishu_event.py**

```python
# -*- coding: utf-8 -*-
# Part of DTCloud. See LICENSE file for full copyright and licensing details.

from dtcloud import models, fields, api, _


class FeishuEvent(models.Model):
    _name = 'feishu.event'
    _description = '飞书事件日志'
    _order = 'created_at desc'

    event_type = fields.Char(string='事件类型', required=True, index=True)
    raw_payload = fields.Text(string='原始事件数据')
    processed = fields.Boolean(string='已处理', default=False)
    error_message = fields.Text(string='处理错误')
    created_at = fields.Datetime(string='接收时间', default=fields.Datetime.now)
```

- [ ] **Step 4: 验证**

确认三个模型字段完整、约束正确（unique index, selection 值等）。

- [ ] **Step 5: Commit**

```bash
git add addons_ai/feishu_integration/models/feishu_user.py addons_ai/feishu_integration/models/feishu_message.py addons_ai/feishu_integration/models/feishu_event.py
git commit -m "feat: feishu_integration - user, message, event models"
```

---

### Task 4: 控制器 — 飞书 Webhook + OAuth

**Files:**
- Create: `feishu_integration/controllers/feishu_controller.py`

**Interfaces:**
- Consumes: `feishu.app._get_tenant_access_token()`, `feishu.user._sync_from_feishu()`, `feishu.user._ensure_partner()`
- Produces: HTTP 端点 `/api/feishu/webhook`, `/api/feishu/oauth/authorize`, `/api/feishu/oauth/callback`

- [ ] **Step 1: 创建 feishu_controller.py**

```python
# -*- coding: utf-8 -*-
# Part of DTCloud. See LICENSE file for full copyright and licensing details.

import hashlib
import hmac
import json
import logging
import requests
from urllib.parse import urlencode, urljoin

from dtcloud import http, _
from dtcloud.http import request, Response
from dtcloud.exceptions import UserError, AccessError

_logger = logging.getLogger(__name__)


class FeishuController(http.Controller):

    # === Webhook 事件接收 ===
    @http.route('/api/feishu/webhook', type='http', auth='none', methods=['POST'])
    def feishu_webhook(self, **kwargs):
        """接收飞书事件推送"""
        # 验证签名
        try:
            raw_data = request.httprequest.get_data()
            if not raw_data:
                return Response('Empty body', status=400)

            # 获取配置
            app = request.env['feishu.app'].sudo().get_active_app()
            encrypt_key = app.encrypt_key
            verification_token = app.verification_token

            # 简单验证（生产环境应实现完整签名验证）
            if not encrypt_key and not verification_token:
                _logger.warning('飞书 Webhook 未配置加密密钥和验证 Token，跳过验证')

            data = json.loads(raw_data.decode('utf-8'))

            # 验证验证 Token
            if verification_token:
                token = data.get('header', {}).get('token', '')
                if token != verification_token:
                    _logger.warning('飞书 Webhook Token 验证失败')
                    return Response('Token verification failed', status=403)

            # 存储原始事件
            event_type = data.get('header', {}).get('event_type', 'unknown')
            request.env['feishu.event'].sudo().create({
                'event_type': event_type,
                'raw_payload': raw_data.decode('utf-8'),
            })

            # 根据事件类型分发处理
            if event_type == 'im.message.receive_v1':
                self._handle_message_receive(data)

            return Response('', status=200)

        except Exception as e:
            _logger.error('飞书 Webhook 处理异常: %s', str(e))
            return Response('Internal server error', status=500)

    def _handle_message_receive(self, data):
        """处理接收消息事件"""
        try:
            message = data.get('message', {})
            msg_id = message.get('message_id')
            sender = message.get('sender', {}).get('sender_type', '')
            sender_id = ''

            if sender == 'user':
                sender_id = message.get('sender', {}).get('sender_id', {}).get('open_id', '')
            elif sender == 'app':
                sender_id = message.get('sender', {}).get('sender_id', {}).get('app_id', '')

            content_json = json.dumps(message.get('content', {}), ensure_ascii=False)

            request.env['feishu.message'].sudo().create({
                'message_id': msg_id,
                'sender_open_id': sender_id,
                'content': content_json,
                'msg_type': message.get('msg_type', 'text'),
                'direction': 'in',
                'state': 'delivered',
            })

            # 标记事件已处理
            last_event = request.env['feishu.event'].sudo().search(
                [('event_type', '=', 'im.message.receive_v1'), ('processed', '=', False)],
                limit=1, order='created_at desc'
            )
            if last_event:
                last_event.write({'processed': True})

            _logger.info('飞书消息接收成功: message_id=%s', msg_id)

        except Exception as e:
            _logger.error('处理飞书消息事件失败: %s', str(e))
            # 标记处理错误
            last_event = request.env['feishu.event'].sudo().search(
                [('processed', '=', False)],
                limit=1, order='created_at desc'
            )
            if last_event:
                last_event.write({'error_message': str(e)})

    # === OAuth 登录 ===
    @http.route('/api/feishu/oauth/authorize', type='http', auth='public')
    def feishu_oauth_authorize(self, **kwargs):
        """发起飞书 OAuth 授权"""
        try:
            app = request.env['feishu.app'].sudo().get_active_app()

            # 生成 state 用于防止 CSRF
            import secrets
            state = secrets.token_hex(16)

            # 存储 state（简单方案：写入临时表或缓存）
            # 生产环境应使用 Redis 或临时模型
            redirect_uri = request.httprequest.url_root + 'api/feishu/oauth/callback'
            scope = 'contact:user.id:readonly contact:user.email:readonly contact:user.base:readonly'

            auth_url = f'https://open.feishu.cn/open-apis/authen/v1/authorize'
            params = {
                'app_id': app.app_id,
                'redirect_uri': redirect_uri,
                'state': state,
                'scope': scope,
            }
            auth_url = f'{auth_url}?{urlencode(params)}'

            return http.redirect_to(auth_url)

        except Exception as e:
            _logger.error('飞书 OAuth 授权失败: %s', str(e))
            return Response('OAuth authorization failed', status=500)

    @http.route('/api/feishu/oauth/callback', type='http', auth='public')
    def feishu_oauth_callback(self, **kwargs):
        """飞书 OAuth 回调处理"""
        try:
            app = request.env['feishu.app'].sudo().get_active_app()
            token = self._get_app_access_token(app)

            code = request.httprequest.args.get('code')
            if not code:
                return Response('缺少授权码', status=400)

            # 换取 user_access_token
            url = 'https://open.feishu.cn/open-apis/authen/v1/oidc/access_token'
            headers = {
                'Authorization': f'Bearer {token}',
                'Content-Type': 'application/json',
            }
            body = {
                'grant_type': 'authorization_code',
                'code': code,
            }
            resp = requests.post(url, headers=headers, json=body, timeout=10)
            data = resp.json()

            if data.get('code') != 0:
                return Response(f'获取用户 Token 失败: {data.get("msg")}', status=400)

            user_token = data['data']['access_token']
            user_data = data['data'].get('open_id', '')

            # 获取用户信息
            user_info = self._get_feishu_user_info(user_token)

            # 查找或创建飞书用户
            fs_user = request.env['feishu.user'].sudo().search([('open_id', '=', user_data)], limit=1)
            if not fs_user:
                fs_user = request.env['feishu.user'].sudo().create({
                    'open_id': user_data,
                    'name': user_info.get('name'),
                    'email': user_info.get('email'),
                    'mobile': user_info.get('mobile'),
                    'avatar_url': user_info.get('avatar_url'),
                })
            else:
                fs_user._sync_from_feishu(user_info)

            # 确保关联联系人
            partner = fs_user._ensure_partner()

            # 查找或创建 DTCloud 用户
            dt_user = request.env['res.users'].sudo().search([
                ('partner_id', '=', partner.id),
            ], limit=1)

            if not dt_user:
                dt_user = request.env['res.users'].sudo().create({
                    'name': partner.name,
                    'login': f'feishu_{fs_user.open_id}',
                    'email': partner.email,
                    'partner_id': partner.id,
                })

            # 登录 DTCloud
            return request.session.login(
                request.httprequest,
                dt_user.login,
                ''  # 飞书 OAuth 用户无需密码
            )

        except Exception as e:
            _logger.error('飞书 OAuth 回调处理失败: %s', str(e))
            return Response(f'登录失败: {str(e)}', status=500)

    def _get_app_access_token(self, app):
        """获取 app_access_token"""
        url = 'https://open.feishu.cn/open-apis/auth/v3/app_access_token/internal'
        headers = {'Content-Type': 'application/json'}
        body = {
            'app_id': app.app_id,
            'app_secret': app.app_secret,
        }
        resp = requests.post(url, headers=headers, json=body, timeout=10)
        data = resp.json()
        if data.get('code') != 0:
            raise UserError(_('获取飞书 App Access Token 失败: %s', data.get('msg')))
        return data['app_access_token']

    def _get_feishu_user_info(self, user_token):
        """获取飞书用户信息"""
        url = 'https://open.feishu.cn/open-apis/contact/v3/users/me'
        headers = {
            'Authorization': f'Bearer {user_token}',
            'Content-Type': 'application/json',
        }
        resp = requests.get(url, headers=headers, timeout=10)
        data = resp.json()
        if data.get('code') != 0:
            raise UserError(_('获取飞书用户信息失败: %s', data.get('msg')))
        user = data['data']['user']
        return {
            'name': user.get('name'),
            'email': user.get('email'),
            'mobile': user.get('mobile'),
            'avatar_url': user.get('avatar_url'),
        }

    # === 消息推送 API ===
    @http.route('/api/feishu/send_message', type='json', auth='user')
    def send_message(self, **kwargs):
        """主动发送飞书消息

        :param kwargs: open_id, content, msg_type
        :return: {"success": bool, "message_id": str}
        """
        try:
            open_id = kwargs.get('open_id')
            content = kwargs.get('content', '')
            msg_type = kwargs.get('msg_type', 'text')

            if not open_id:
                raise UserError('缺少 open_id 参数')
            if not content:
                raise UserError('缺少 content 参数')

            app = request.env['feishu.app'].sudo().get_active_app()
            token = app._get_tenant_access_token()

            url = 'https://open.feishu.cn/open-apis/im/v1/messages?receive_id_type=open_id'
            headers = {
                'Authorization': f'Bearer {token}',
                'Content-Type': 'application/json',
            }
            body = {
                'receive_id': open_id,
                'msg_type': msg_type,
                'content': json.dumps({'text': content}) if msg_type == 'text' else content,
            }

            resp = requests.post(url, headers=headers, json=body, timeout=10)
            data = resp.json()

            # 记录消息
            request.env['feishu.message'].sudo().create({
                'sender_open_id': request.env.user.partner_id.email,
                'content': content,
                'msg_type': msg_type,
                'direction': 'out',
                'state': 'sent' if data.get('code') == 0 else 'failed',
                'error_message': data.get('msg') if data.get('code') != 0 else '',
            })

            if data.get('code') != 0:
                raise UserError(f'发送消息失败: {data.get("msg")}')

            return {'success': True, 'message_id': data.get('data', {}).get('message_id', '')}

        except Exception as e:
            _logger.error('发送飞书消息失败: %s', str(e))
            raise UserError(str(e))
```

- [ ] **Step 2: 验证**

确认所有路由路径正确，认证模式合适（webhook=none, oauth=public, send_message=user）。

- [ ] **Step 3: Commit**

```bash
git add addons_ai/feishu_integration/controllers/feishu_controller.py
git commit -m "feat: feishu_integration - controller with webhook, oauth, send_message"
```

---

### Task 5: 同步向导 + 定时任务

**Files:**
- Create: `feishu_integration/wizards/feishu_sync_wizard.py`
- Create: `feishu_integration/wizards/feishu_sync_wizard.xml`
- Create: `feishu_integration/data/cron_sync_contacts.xml`

**Interfaces:**
- Consumes: `feishu.app._get_tenant_access_token()`, `feishu.user._sync_from_feishu()`, `feishu.user._ensure_partner()`
- Produces: 同步向导 + Cron 定时任务

- [ ] **Step 1: 创建 feishu_sync_wizard.py**

```python
# -*- coding: utf-8 -*-
# Part of DTCloud. See LICENSE file for full copyright and licensing details.

import logging
import requests
from dtcloud import models, fields, api, _

_logger = logging.getLogger(__name__)


class FeishuSyncWizard(models.TransientModel):
    _name = 'feishu.sync.wizard'
    _description = '飞书通讯录同步向导'

    department_id = fields.Char(string='部门 ID', help='留空则同步全部成员')
    sync_result = fields.Text(string='同步结果', readonly=True)

    def action_sync(self):
        """执行同步"""
        self.ensure_one()
        app = self.env['feishu.app'].get_active_app()
        token = app._get_tenant_access_token()

        results = []
        synced = 0
        errors = 0

        try:
            # 获取成员列表
            url = 'https://open.feishu.cn/open-apis/contact/v3/users'
            headers = {
                'Authorization': f'Bearer {token}',
                'Content-Type': 'application/json',
            }
            params = {
                'department_id': self.department_id,
                'page_size': 100,
                'page_token': '',
            }

            while True:
                query_params = {k: v for k, v in params.items() if v}
                resp = requests.get(
                    url,
                    headers=headers,
                    params=query_params,
                    timeout=15
                )
                data = resp.json()

                if data.get('code') != 0:
                    errors += 1
                    results.append(f'获取成员列表失败: {data.get("msg")}')
                    break

                users = data.get('data', {}).get('items', [])
                for user in users:
                    user_open_id = user.get('user_id')
                    if not user_open_id:
                        continue

                    try:
                        fs_user = self.env['feishu.user'].search([('user_id', '=', user_open_id)], limit=1)
                        if not fs_user:
                            fs_user = self.env['feishu.user'].create({
                                'open_id': user.get('open_id', ''),
                                'user_id': user_open_id,
                                'name': user.get('name'),
                                'email': user.get('email'),
                                'mobile': user.get('mobile'),
                                'avatar_url': user.get('avatar_url'),
                            })
                        else:
                            fs_user._sync_from_feishu(user)

                        fs_user._ensure_partner()
                        synced += 1

                    except Exception as e:
                        errors += 1
                        results.append(f'同步用户 {user.get("name")} 失败: {str(e)}')

                # 翻页
                page_token = data.get('data', {}).get('page_token')
                if not page_token:
                    break
                params['page_token'] = page_token

        except requests.RequestException as e:
            results.append(f'请求飞书 API 失败: {str(e)}')

        # 汇总结果
        summary = f'同步完成：成功 {synced} 人，失败 {errors} 人\n\n'
        summary += '\n'.join(results[:50])  # 只显示前 50 条

        self.write({'sync_result': summary})

        return {
            'type': 'ir.actions.act_window',
            'name': _('同步结果'),
            'res_model': 'feishu.sync.wizard',
            'view_mode': 'form',
            'target': 'new',
            'res_id': self.id,
        }
```

- [ ] **Step 2: 创建 feishu_sync_wizard.xml**

```xml
<?xml version="1.0" encoding="utf-8"?>
<odoo>
    <record id="view_feishu_sync_wizard_form" model="ir.ui.view">
        <field name="name">feishu.sync.wizard.form</field>
        <field name="model">feishu.sync.wizard</field>
        <field name="arch" type="xml">
            <form string="飞书通讯录同步">
                <group>
                    <field name="department_id" placeholder="留空则同步全部成员"/>
                </group>
                <footer>
                    <button name="action_sync" string="开始同步" type="object" class="oe_highlight"/>
                    <button string="取消" special="cancel"/>
                </footer>
            </form>
        </field>
    </record>

    <record id="view_feishu_sync_wizard_result_form" model="ir.ui.view">
        <field name="name">feishu.sync.wizard.result.form</field>
        <field name="model">feishu.sync.wizard</field>
        <field name="arch" type="xml">
            <form string="同步结果">
                <field name="sync_result" readonly="1"/>
                <footer>
                    <button string="关闭" special="cancel"/>
                </footer>
            </form>
        </field>
    </record>

    <record id="action_feishu_sync_wizard" model="ir.actions.act_window">
        <field name="name">飞书通讯录同步</field>
        <field name="res_model">feishu.sync.wizard</field>
        <field name="view_mode">form</field>
        <field name="target">new</field>
    </record>
</odoo>
```

- [ ] **Step 3: 创建 cron_sync_contacts.xml**

```xml
<?xml version="1.0" encoding="utf-8"?>
<odoo>
    <record id="cron_sync_feishu_contacts" model="ir.cron">
        <field name="name">同步飞书通讯录</field>
        <field name="model_id" ref="model_feishu_user"/>
        <field name="state">code</field>
        <field name="code">model._cron_sync_contacts()</field>
        <field name="interval_number">30</field>
        <field name="interval_type">minutes</field>
        <field name="numbercall">-1</field>
        <field name="doall" eval="False"/>
        <field name="active" eval="False"/>
    </record>
</odoo>
```

- [ ] **Step 4: 在 feishu_user.py 中添加 _cron_sync_contacts 方法**

在 `FeishuUser` 类中添加：

```python
    @api.model
    def _cron_sync_contacts(self):
        """定时增量同步飞书通讯录"""
        _logger.info('开始定时同步飞书通讯录')
        app = self.env['feishu.app'].sudo().get_active_app()
        if not app:
            return

        token = app._get_tenant_access_token()

        url = 'https://open.feishu.cn/open-apis/contact/v3/users'
        headers = {
            'Authorization': f'Bearer {token}',
            'Content-Type': 'application/json',
        }

        synced = 0
        try:
            resp = requests.get(url, headers=headers, params={'page_size': 100}, timeout=15)
            data = resp.json()
            if data.get('code') != 0:
                _logger.error('定时同步飞书通讯录失败: %s', data.get('msg'))
                return

            users = data.get('data', {}).get('items', [])
            for user in users:
                user_open_id = user.get('user_id')
                if not user_open_id:
                    continue

                fs_user = self.env['feishu.user'].sudo().search([('user_id', '=', user_open_id)], limit=1)
                if not fs_user:
                    fs_user = self.env['feishu.user'].sudo().create({
                        'open_id': user.get('open_id', ''),
                        'user_id': user_open_id,
                        'name': user.get('name'),
                        'email': user.get('email'),
                        'mobile': user.get('mobile'),
                    })
                else:
                    fs_user._sync_from_feishu(user)

                fs_user._ensure_partner()
                synced += 1

            _logger.info('定时同步飞书通讯录完成，同步了 %d 个用户', synced)

        except Exception as e:
            _logger.error('定时同步飞书通讯录异常: %s', str(e))
```

- [ ] **Step 5: Commit**

```bash
git add addons_ai/feishu_integration/wizards/ addons_ai/feishu_integration/data/ addons_ai/feishu_integration/models/feishu_user.py
git commit -m "feat: feishu_integration - sync wizard + cron task"
```

---

### Task 6: 安全 + 视图 + 菜单

**Files:**
- Create: `feishu_integration/security/ir.model.access.csv`
- Create: `feishu_integration/views/feishu_app_views.xml`
- Create: `feishu_integration/views/feishu_menus.xml`

- [ ] **Step 1: 创建 ir.model.access.csv**

```csv
id,name,model_id:id,group_id:id,perm_read,perm_write,perm_create,perm_unlink
access_feishu_app_user,feishu.app user,model_feishu_app,base.group_user,1,0,0,0
access_feishu_app_manager,feishu.app manager,model_feishu_app,base.group_system,1,1,1,1
access_feishu_user_user,feishu.user user,model_feishu_user,base.group_user,1,0,0,0
access_feishu_user_manager,feishu.user manager,model_feishu_user,base.group_system,1,1,1,1
access_feishu_message_user,feishu.message user,model_feishu_message,base.group_user,1,0,0,0
access_feishu_message_manager,feishu.message manager,model_feishu_message,base.group_system,1,1,1,1
access_feishu_event_user,feishu.event user,model_feishu_event,base.group_user,1,0,0,0
access_feishu_event_manager,feishu.event manager,model_feishu_event,base.group_system,1,1,1,1
```

- [ ] **Step 2: 创建 feishu_app_views.xml**

```xml
<?xml version="1.0" encoding="utf-8"?>
<odoo>
    <!-- 列表视图 -->
    <record id="view_feishu_app_tree" model="ir.ui.view">
        <field name="name">feishu.app.tree</field>
        <field name="model">feishu.app</field>
        <field name="arch" type="xml">
            <tree>
                <field name="name"/>
                <field name="app_id"/>
                <field name="active"/>
            </tree>
        </field>
    </record>

    <!-- 表单视图 -->
    <record id="view_feishu_app_form" model="ir.ui.view">
        <field name="name">feishu.app.form</field>
        <field name="model">feishu.app</field>
        <field name="arch" type="xml">
            <form>
                <header>
                    <button name="action_refresh_token" string="刷新 Token" type="object" class="oe_highlight"/>
                </header>
                <sheet>
                    <group>
                        <field name="name"/>
                        <field name="app_id"/>
                        <field name="app_secret"/>
                        <field name="encrypt_key"/>
                        <field name="verification_token"/>
                        <field name="active"/>
                        <field name="tenant_access_token"/>
                        <field name="token_expires_at"/>
                    </group>
                </sheet>
            </form>
        </field>
    </record>

    <!-- 动作 -->
    <record id="action_feishu_app" model="ir.actions.act_window">
        <field name="name">飞书应用配置</field>
        <field name="res_model">feishu.app</field>
        <field name="view_mode">tree,form</field>
    </record>
</odoo>
```

- [ ] **Step 3: 创建 feishu_menus.xml**

```xml
<?xml version="1.0" encoding="utf-8"?>
<odoo>
    <!-- 根菜单 -->
    <menuitem id="menu_feishu_root" name="飞书对接" sequence="100"/>

    <!-- 应用配置 -->
    <menuitem id="menu_feishu_app" name="应用配置" parent="menu_feishu_root" action="action_feishu_app" sequence="10"/>

    <!-- 通讯录同步 -->
    <menuitem id="menu_feishu_sync" name="通讯录同步" parent="menu_feishu_root" action="action_feishu_sync_wizard" sequence="20"/>

    <!-- 飞书用户 -->
    <menuitem id="menu_feishu_user" name="飞书用户" parent="menu_feishu_root" sequence="30"/>
    <record id="action_feishu_user" model="ir.actions.act_window">
        <field name="name">飞书用户</field>
        <field name="res_model">feishu.user</field>
        <field name="view_mode">tree,form</field>
    </record>
    <menuitem id="menu_feishu_user_action" name="用户列表" parent="menu_feishu_user" action="action_feishu_user" sequence="10"/>
</odoo>
```

- [ ] **Step 4: 在 __manifest__.py 中添加菜单和视图文件引用**（已在 Task 1 的 data 列表中预置）

- [ ] **Step 5: Commit**

```bash
git add addons_ai/feishu_integration/security/ addons_ai/feishu_integration/views/
git commit -m "feat: feishu_integration - security, views, menus"
```

---

### Task 7: 单元测试

**Files:**
- Create: `feishu_integration/tests/test_feishu.py`

- [ ] **Step 1: 创建 test_feishu.py**

```python
# -*- coding: utf-8 -*-
# Part of DTCloud. See LICENSE file for full copyright and licensing details.

from dtcloud.tests.common import TransactionCase


class TestFeishuIntegration(TransactionCase):
    """飞书对接模块测试"""

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls.App = cls.env['feishu.app']
        cls.User = cls.env['feishu.user']
        cls.Message = cls.env['feishu.message']
        cls.Event = cls.env['feishu.event']

        # 创建测试应用
        cls.test_app = cls.App.create({
            'name': '测试应用',
            'app_id': 'cli_test123',
            'app_secret': 'test_secret_123',
        })

    def test_01_create_app(self):
        """测试创建飞书应用配置"""
        self.assertEqual(self.test_app.name, '测试应用')
        self.assertEqual(self.test_app.app_id, 'cli_test123')
        self.assertTrue(self.test_app.active)

    def test_02_get_active_app(self):
        """测试获取启用应用"""
        app = self.App.get_active_app()
        self.assertIsNotNone(app)
        self.assertEqual(app.name, '测试应用')

    def test_03_create_user(self):
        """测试创建飞书用户"""
        user = self.User.create({
            'open_id': 'ou_test123',
            'user_id': 'uid_test123',
            'name': '测试用户',
            'email': 'test@example.com',
        })
        self.assertEqual(user.name, '测试用户')
        self.assertEqual(user.email, 'test@example.com')

    def test_04_user_open_id_unique(self):
        """测试 OpenID 唯一约束"""
        with self.assertRaises(Exception):
            self.User.create({
                'open_id': 'ou_test123',
                'user_id': 'uid_other',
                'name': '重复用户',
            })

    def test_05_create_message(self):
        """测试创建消息记录"""
        msg = self.Message.create({
            'sender_open_id': 'ou_test123',
            'content': '{"text": "Hello"}',
            'msg_type': 'text',
            'direction': 'in',
        })
        self.assertEqual(msg.msg_type, 'text')
        self.assertEqual(msg.direction, 'in')

    def test_06_create_event(self):
        """测试创建事件日志"""
        event = self.Event.create({
            'event_type': 'im.message.receive_v1',
            'raw_payload': '{"test": "data"}',
        })
        self.assertEqual(event.event_type, 'im.message.receive_v1')
        self.assertFalse(event.processed)

    def test_07_sync_user_from_feishu(self):
        """测试从飞书数据同步用户"""
        user = self.User.create({
            'open_id': 'ou_sync_test',
            'user_id': 'uid_sync_test',
            'name': '同步前姓名',
        })
        user_data = {
            'name': '同步后姓名',
            'email': 'sync@example.com',
        }
        user._sync_from_feishu(user_data)
        self.assertEqual(user.name, '同步后姓名')
        self.assertEqual(user.email, 'sync@example.com')

    def test_08_ensure_partner(self):
        """测试确保关联联系人存在"""
        user = self.User.create({
            'open_id': 'ou_partner_test',
            'user_id': 'uid_partner_test',
            'name': '联系人用户',
            'email': 'partner@example.com',
        })
        partner = user._ensure_partner()
        self.assertIsNotNone(partner)
        self.assertEqual(partner.email, 'partner@example.com')
        self.assertEqual(user.partner_id, partner)
```

- [ ] **Step 2: 运行测试**

```bash
~/.dtcloud-code/dtcloud/.venv/bin/python dtcloud.py -d dtcloud_dev -u feishu_integration --test-enable --addons-path=addons,addons_ai --stop-after-init
```

- [ ] **Step 3: 验证测试通过**

确认所有测试用例 PASS。

- [ ] **Step 4: Commit**

```bash
git add addons_ai/feishu_integration/tests/test_feishu.py
git commit -m "test: feishu_integration - unit tests"
```

---

### Task 8: 最终验证 + 安装测试

**Files:** 整个 `feishu_integration/` 模块

- [ ] **Step 1: 安装模块**

```bash
~/.dtcloud-code/dtcloud/.venv/bin/python dtcloud.py -d dtcloud_dev -i feishu_integration --addons-path=addons,addons_ai --stop-after-init
```

- [ ] **Step 2: 验证模块安装成功**

确认无报错，模块状态为已安装。

- [ ] **Step 3: 验证菜单可见**

登录 DTCloud 管理后台，确认"飞书对接"菜单组可见，包含：应用配置、通讯录同步、飞书用户。

- [ ] **Step 4: 最终 Commit**

```bash
git add -A
git commit -m "feat: feishu_integration - complete module ready for use"
```
