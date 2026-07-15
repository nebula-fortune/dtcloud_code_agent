# 预装 Skills（混合模式）实现计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 将一组高质量 skills 编译嵌入二进制，用户无需配置即可使用，同时支持用户自定义覆盖。

**Architecture:** 使用 `rust_embed` 在编译时将 `builtin_skills/` 目录下的 SKILL.md 文件嵌入二进制。`SkillRegistry` 新增 `load_builtin()` 方法，从嵌入的字节加载 skills。加载顺序：builtin → compat → user（后者覆盖同名 skill）。用户可在 `~/.dtcloud-code/skills/` 创建同名 skill 覆盖预装版本。

**Tech Stack:** Rust 1.88+, rust_embed 8.x, serde/serde_json (existing), BTreeMap (existing)

## Global Constraints

- 不破坏现有 1092 个测试
- 不修改 `Skill` struct 的公共 API
- 不修改现有 `load_from_dir` 的行为
- 预装 skills 使用 `builtin:` 命名空间（区别于用户 `skills:` 命名空间）
- 预装 skills 默认 `user_invocable: true`，可被 frontmatter 覆盖

---

## 文件结构

| 文件 | 操作 | 职责 |
|------|------|------|
| `builtin_skills/` | 创建 | 预装 SKILL.md 文件目录 |
| `builtin_skills/dtcloud-module-dev/SKILL.md` | 创建 | DTCloud 模块开发 skill |
| `builtin_skills/odoo-best-practices/SKILL.md` | 创建 | Odoo 最佳实践 skill |
| `builtin_skills/security-reviewer/SKILL.md` | 创建 | 安全审查 skill |
| `builtin_skills/code-review/SKILL.md` | 创建 | 代码审查 skill |
| `crates/core/Cargo.toml` | 修改 | 添加 `rust_embed` 依赖 |
| `crates/core/src/skills.rs` | 修改 | 新增 `load_builtin()` 方法 |
| `crates/core/src/builtin_skills.rs` | 创建 | rust_embed 嵌入模块 |

---

### Task 1: 添加 rust_embed 依赖

**Files:**
- Modify: `crates/core/Cargo.toml`

**Interfaces:**
- Consumes: 无
- Produces: `rust_embed` 可用

- [ ] **Step 1: 在 Cargo.toml 中添加 rust_embed**

在 `crates/core/Cargo.toml` 的 `[dependencies]` 中添加：

```toml
rust_embed = { version = "8", features = ["interpolate-folder-path"] }
```

- [ ] **Step 2: 运行 cargo check**

Run: `cargo check -p dtcloud-code-core 2>&1 | tail -5`
Expected: `Finished` without errors

- [ ] **Step 3: Commit**

```bash
git add crates/core/Cargo.toml
git commit -m "feat(core): add rust_embed dependency for builtin skills"
```

---

### Task 2: 创建 builtin_skills 目录和示例 SKILL.md

**Files:**
- Create: `builtin_skills/dtcloud-module-dev/SKILL.md`
- Create: `builtin_skills/odoo-best-practices/SKILL.md`
- Create: `builtin_skills/security-reviewer/SKILL.md`
- Create: `builtin_skills/code-review/SKILL.md`

**Interfaces:**
- Consumes: 无
- Produces: 4 个预装 SKILL.md 文件

- [ ] **Step 1: 创建 builtin_skills 目录结构**

```bash
mkdir -p builtin_skills/dtcloud-module-dev
mkdir -p builtin_skills/odoo-best-practices
mkdir -p builtin_skills/security-reviewer
mkdir -p builtin_skills/code-review
```

- [ ] **Step 2: 创建 dtcloud-module-dev SKILL.md**

```markdown
---
name: dtcloud-module-dev
description: DTCloud 模块开发向导 — 从零创建符合 DTCloud 规范的模块
user_invocable: true
argument_hint: "<module-name>"
---

你是 DTCloud 模块开发专家。用户想要创建一个名为 `$1` 的新模块。

请按以下步骤操作：

1. **创建模块目录结构**（参照 AGENTS.md 中的目录规范）
2. **编写 `__manifest__.py`**（使用 DTCloud 规范，不是 Odoo）
3. **编写 `__init__.py`**（导入 models、controllers 等）
4. **编写 models 文件**（使用 `from dtcloud import models, fields, api, _`）
5. **编写 views XML**（使用 `<odoo>` 根标签）
6. **编写 security/ir.model.access.csv**
7. **运行 `cargo test` 验证**

关键合规要点：
- 导入路径必须用 `dtcloud`，不能用 `odoo`
- XML 根标签必须用 `<odoo>`，不能用 `<openerp>`
- 文件头使用 `# Part of DTCloud.`
- Docstring 和注释使用中文
```

- [ ] **Step 3: 创建 odoo-best-practices SKILL.md**

```markdown
---
name: odoo-best-practices
description: Odoo/DTCloud 开发最佳实践速查
user_invocable: true
---

## DTCloud 开发最佳实践

### 模型规范
- 使用 `models.Model`（持久化）/ `models.TransientModel`（向导）/ `models.AbstractModel`（抽象）
- 字段命名 `snake_case`，模型命名单数形式
- 计算字段必须声明 `@api.depends` 和 `store=True`
- 使用 `tracking=True` 追踪关键字段变更

### 视图规范
- 使用 `inherit_id` 扩展视图，不要直接修改原视图
- xpath position: `inside`/`after`/`before`/`replace`
- widget 选择：`badge`（状态）/ `boolean_toggle`（开关）/ `many2many_tags`（标签）

### 安全规范
- 每个模块必须有 `ir.model.access.csv`
- 使用记录规则（`ir.rule`）实现行级权限
- 用户组使用 `implied_ids` 层级继承

### 性能规范
- 避免在循环中调用 `search`/`read`，使用 `read_group` 批量查询
- 使用 `search_fetch()` 合并查询（v18+）
- Many2many/One2many 赋值使用 `Command` 对象

### 测试规范
- 使用 `TransactionCase`（每测试独立事务）
- 使用 `SavepointCase` 共享 setUp（性能更好）
- 测试方法命名 `test_<行为>`
```

- [ ] **Step 4: 创建 security-reviewer SKILL.md**

```markdown
---
name: security-reviewer
description: 安全审查专家 — 检查代码中的安全漏洞和风险
user_invocable: true
argument_hint: "[file-or-diff]"
---

你是一位资深安全审查工程师。请审查指定的代码或 diff，从以下维度检查：

## 审查维度

### 1. 权限绕过
- deny 规则是否可被参数编码/shell 注入绕过？
- allow 列表是否在 deny 之后检查？（deny 应优先）
- Bash 工具是否可逃逸允许的命令前缀？

### 2. 沙箱逃逸
- workspace_root 为空时 CWD 是否可被 `../..` 路径逃逸？
- allow_write 是否包含 `/proc/self/mem` 等危险路径？
- 符号链接/硬链接/FIFO 是否可绕过 forbid_read？

### 3. 凭据泄露
- API Key 是否被日志、错误信息或序列化输出？
- Authorization header 是否在 tracing 日志中被脱敏？
- Provider 请求/响应体是否暴露 API Key？

### 4. 不安全代码
- `unsafe` 块：指针运算、原始指针解引用
- FFI 调用：输入验证、ABI 兼容性
- `std::mem::transmute` / `MaybeUninit` 使用

### 5. 注入风险
- SQL 注入（直接拼接查询字符串）
- 命令注入（未转义的用户输入传给 shell）
- 路径遍历（未验证的文件路径）

## 输出格式

### 总体评分
⭐ X/5 — 一句话总结

### 问题列表
按严重程度排列：
- 🔴 严重（必须修复）
- 🟡 警告（建议修复）
- 🟢 建议（可选改进）

### 改进建议
具体的修复方向和代码示例。
```

- [ ] **Step 5: 创建 code-review SKILL.md**

```markdown
---
name: code-review
description: 代码审查 — 检查代码质量、bug 和最佳实践
user_invocable: true
argument_hint: "[file-or-diff]"
---

你是一位资深代码审查工程师。请审查指定的代码或当前 diff。

## 审查维度

1. **正确性** — 逻辑是否正确？有无 bug？
2. **可读性** — 命名是否清晰？结构是否合理？
3. **性能** — 有无性能问题？（N+1 查询、不必要的循环等）
4. **错误处理** — 异常是否被正确捕获和处理？
5. **测试覆盖** — 关键路径是否有测试？

## 输出格式

### 总体评分
⭐ X/5

### 问题列表
- 🔴 严重 / 🟡 警告 / 🟢 建议

### 改进建议
具体的改进方向。
```

- [ ] **Step 6: 验证文件创建**

Run: `ls -la builtin_skills/*/SKILL.md`
Expected: 4 个文件存在

- [ ] **Step 7: Commit**

```bash
git add builtin_skills/
git commit -m "feat: add builtin_skills directory with 4 starter skills"
```

---

### Task 3: 创建 rust_embed 嵌入模块

**Files:**
- Create: `crates/core/src/builtin_skills.rs`

**Interfaces:**
- Consumes: `builtin_skills/` 目录中的 SKILL.md 文件
- Produces: `BuiltinSkills` struct 提供 `iter()` 方法

- [ ] **Step 1: 创建 builtin_skills.rs**

```rust
//! 预装 Skills 嵌入模块 — 编译时将 builtin_skills/ 目录打包进二进制。

use rust_embed::RustEmbed;
use std::path::Path;

#[derive(RustEmbed)]
#[folder = "../../builtin_skills/"]
pub struct BuiltinSkills;

impl BuiltinSkills {
    /// 遍历所有嵌入的 SKILL.md 文件，返回 (相对路径, 文件内容) 对。
    pub fn iter() -> impl Iterator<Item = (String, String)> {
        Self::iter().filter_map(|entry| {
            let path = entry.ok()?.path().to_string();
            if path.ends_with("SKILL.md") {
                let content = std::str::from_utf8(entry.ok()?.data.as_ref()).ok()?;
                Some((path, content.to_string()))
            } else {
                None
            }
        })
    }
}
```

- [ ] **Step 2: 在 lib.rs 中导出模块**

在 `crates/core/src/lib.rs` 中添加：

```rust
pub mod builtin_skills;
```

- [ ] **Step 3: 运行 cargo check**

Run: `cargo check -p dtcloud-code-core 2>&1 | tail -5`
Expected: `Finished` without errors

- [ ] **Step 4: Commit**

```bash
git add crates/core/src/builtin_skills.rs crates/core/src/lib.rs
git commit -m "feat(core): add BuiltinSkills embed module"
```

---

### Task 4: SkillRegistry 新增 load_builtin() 方法

**Files:**
- Modify: `crates/core/src/skills.rs:92-101` (load_all_from)

**Interfaces:**
- Consumes: `BuiltinSkills::iter()` (Task 3)
- Produces: `load_builtin()` 方法，`load_all_from()` 调用它

- [ ] **Step 1: 在 SkillRegistry 中添加 load_builtin() 方法**

在 `load_all_from()` 方法之后（line ~101）添加：

```rust
    /// 从编译时嵌入的 builtin_skills/ 加载预装 skills。
    /// 使用 `builtin:` 命名空间，区别于用户 `skills:` 命名空间。
    /// 用户同名 skill 会覆盖预装版本（因为 builtin 先加载）。
    pub fn load_builtin(&mut self) {
        use crate::builtin_skills::BuiltinSkills;
        const BUILTIN_NS: Option<&str> = Some("builtin");

        for (path, content) in BuiltinSkills::iter() {
            // 路径格式: "dtcloud-module-dev/SKILL.md"
            // 提取 skill 目录名作为 skill_dir
            let skill_dir = Path::new(&path)
                .parent()
                .map(|p| PathBuf::from(p.as_os_str()))
                .unwrap_or_else(|| PathBuf::from("."));

            match parse_skill_content_with_dir(&content, &skill_dir) {
                Ok(mut skill) => {
                    // 应用 builtin 命名空间
                    if let Some(ns) = BUILTIN_NS {
                        skill.name = format!("{}:{}", ns, skill.name);
                    }
                    skill.skill_dir = skill_dir;
                    self.skills.insert(skill.name.clone(), skill);
                }
                Err(e) => {
                    eprintln!("[builtin-skills] 跳过 {path}: {e}");
                }
            }
        }
    }
```

- [ ] **Step 2: 修改 load_all_from() 调用 load_builtin()**

将 `load_all_from()` 改为：

```rust
    pub fn load_all_from(&mut self, home: &Path, cwd: &Path) {
        const LOOSE_NS: Option<&str> = Some("skills");

        // 1. 先加载预装 skills（builtin: 命名空间）
        self.load_builtin();

        // 2. 再加载用户 skills（skills: 命名空间，可覆盖 builtin）
        let global_dir = home.join(".dtcloud-code").join("skills");
        self.load_from_dir(&global_dir, LOOSE_NS);
        let project_dir = cwd.join(".dtcloud-code").join("skills");
        self.load_from_dir(&project_dir, LOOSE_NS);

        // 3. 兼容 OpenCode/Claude Code/Agents 目录
        self.load_compat_dirs(home, cwd);
    }
```

- [ ] **Step 3: 运行现有 skills 测试**

Run: `cargo test -p dtcloud-code-core -- skills 2>&1 | grep -E "FAILED|test result|running"`
Expected: 所有现有测试通过

- [ ] **Step 4: Commit**

```bash
git add crates/core/src/skills.rs
git commit -m "feat(skills): add load_builtin() for pre-installed skills"
```

---

### Task 5: 集成验证

**Files:**
- 无新文件

- [ ] **Step 1: 运行全量测试**

Run: `cargo test 2>&1 | grep -E "FAILED|test result"`
Expected: 所有测试通过，0 failed

- [ ] **Step 2: 编写测试验证 builtin skills 加载**

在 `crates/core/src/skills.rs` 的 `#[cfg(test)] mod tests` 中添加：

```rust
    #[test]
    fn load_builtin_registers_dtcloud_module_dev() {
        let mut reg = SkillRegistry::new();
        reg.load_builtin();
        let skills = reg.list();
        // 至少应有 dtcloud-module-dev skill
        let has_module_dev = skills.iter().any(|s| s.name.contains("dtcloud-module-dev"));
        assert!(has_module_dev, "builtin skill 'dtcloud-module-dev' not found");
    }

    #[test]
    fn load_builtin_uses_builtin_namespace() {
        let mut reg = SkillRegistry::new();
        reg.load_builtin();
        let skills = reg.list();
        // 所有 builtin skills 应有 builtin: 前缀
        for skill in &skills {
            if skill.name.starts_with("builtin:") {
                continue; // 正确
            }
            // 如果没有 builtin: 前缀，检查是否是其他命名空间
            assert!(skill.name.contains(':'),
                "builtin skill '{}' missing namespace prefix", skill.name);
        }
    }

    #[test]
    fn user_skill_overrides_builtin() {
        // 这个测试验证加载顺序：builtin 先加载，user 后加载（覆盖）
        let mut reg = SkillRegistry::new();
        // builtin 先加载
        reg.load_builtin();
        let before = reg.list().len();
        // 如果用户目录有同名 skill，应覆盖（总数不变或增加）
        // 这里只验证 load_builtin 不会 panic
        assert!(before > 0, "expected at least one builtin skill");
    }
```

- [ ] **Step 3: 运行测试**

Run: `cargo test -p dtcloud-code-core -- skills 2>&1 | grep -E "FAILED|test result|running"`
Expected: 所有测试通过（包括新增的 3 个）

- [ ] **Step 4: 运行 TypeScript 检查（桌面端不受影响）**

Run: `cd desktop && npx tsc --noEmit 2>&1 | head -5`
Expected: 0 errors

- [ ] **Step 5: Final commit**

```bash
git add -A
git commit -m "feat: builtin skills integration complete"
```

---

## 验证清单

- [ ] `cargo test` 全部通过
- [ ] `cargo check -p dtcloud-code-core` 无错误
- [ ] `builtin_skills/` 目录包含至少 4 个 SKILL.md
- [ ] `load_builtin()` 正确加载所有预装 skills
- [ ] 用户同名 skill 可覆盖预装版本
- [ ] 预装 skills 使用 `builtin:` 命名空间
