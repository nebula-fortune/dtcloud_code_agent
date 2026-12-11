//! skills 模块单元测试：解析 / 模板展开 / 命名校验 / 加载与解析。

use super::*;

#[test]
fn test_parse_skill_with_frontmatter() {
    let content =
        "---\nname: test-skill\ndescription: A test skill\n---\n\nDo something with $ARGUMENTS";
    let skill = SkillRegistry::parse_skill_content(content, "filename");
    assert_eq!(skill.name, "test-skill");
    assert_eq!(skill.description, "A test skill");
    assert!(skill.template.contains("$ARGUMENTS"));
}

#[test]
fn test_parse_skill_without_frontmatter() {
    let content = "# My Skill\n\nJust a plain template";
    let skill = SkillRegistry::parse_skill_content(content, "my-skill");
    assert_eq!(skill.name, "my-skill");
    // first_paragraph skips the heading line, returns the first body paragraph.
    assert_eq!(skill.description, "Just a plain template");
    assert_eq!(skill.template, content);
}

#[test]
fn test_parse_skill_empty() {
    let skill = SkillRegistry::parse_skill_content("", "empty");
    assert_eq!(skill.name, "empty");
    assert!(skill.description.is_empty());
}

#[test]
fn test_parse_skill_frontmatter_quoted_values() {
    let content = "---\nname: \"quoted-name\"\ndescription: \"Quoted description\"\n---\nbody";
    let skill = SkillRegistry::parse_skill_content(content, "file");
    assert_eq!(skill.name, "quoted-name");
    assert_eq!(skill.description, "Quoted description");
}

#[test]
fn test_skill_registry_new() {
    let reg = SkillRegistry::new();
    assert!(reg.list().is_empty());
}

#[test]
fn test_skill_resolve_arguments() {
    let mut reg = SkillRegistry::new();
    let skill = Skill {
        name: "test".into(),
        description: "desc".into(),
        template: "Do: $ARGUMENTS".into(),
        skill_dir: PathBuf::from("."),
        disable_model_invocation: false,
        user_invocable: true,
        argument_hint: None,
        allowed_tools: Vec::new(),
    };
    reg.skills.insert("test".into(), skill);
    // resolve() reads DTCLOUD_CODE_SESSION_ID — ensure deterministic state.
    std::env::remove_var("DTCLOUD_CODE_SESSION_ID");
    let resolved = reg.resolve("test", "my args").unwrap();
    assert_eq!(resolved, "Do: my args");
}

#[test]
fn test_skill_resolve_nonexistent() {
    let reg = SkillRegistry::new();
    assert!(reg.resolve("nope", "x").is_none());
}

// --- expand protocol tests (对标参仓 skill.rs test_expand_*) ---

#[test]
fn test_expand_positional_brackets() {
    std::env::remove_var("DTCLOUD_CODE_SESSION_ID");
    let out = expand_template(
        "First: $ARGUMENTS[0], Second: $ARGUMENTS[1]",
        "alpha beta",
        "",
        Path::new("/tmp/sk"),
    );
    assert_eq!(out, "First: alpha, Second: beta");
}

#[test]
fn test_expand_positional_short() {
    // $N is 0-based: $0 = first arg, $1 = second (对标参仓 enumerate i).
    // Template uses only $N shorthand (no $ARGUMENTS) → args appended
    // so the model can see them (对标参仓注释 line 55).
    std::env::remove_var("DTCLOUD_CODE_SESSION_ID");
    let out = expand_template("First: $0, Second: $1", "alpha beta", "", Path::new("."));
    assert_eq!(out, "First: alpha, Second: beta\n\nARGUMENTS: alpha beta");
}

#[test]
fn test_expand_positional_short_no_partial_match() {
    // Boundary-aware replace: `$1` must not match inside `$10`.
    // Here only one positional arg ("alpha") is given, so only `$0` is
    // substituted; `$1` survives (no second arg) and thus `$10` stays
    // intact (the `0` is a literal trailing char, not part of `$1`).
    // Args appended (no $ARGUMENTS placeholder).
    std::env::remove_var("DTCLOUD_CODE_SESSION_ID");
    let out = expand_template("Value: $10", "alpha", "", Path::new("."));
    assert_eq!(out, "Value: $10\n\nARGUMENTS: alpha");
}

#[test]
fn test_expand_positional_bracket_out_of_range() {
    // `$ARGUMENTS[3]` with only 2 args: placeholder survives untouched
    // (对标参仓 — no panic, missing positional left as-is).
    // BUT `$ARGUMENTS` substring matches step 3 replace → args inserted,
    // turning `$ARGUMENTS[3]` into `<args>[3]`.
    std::env::remove_var("DTCLOUD_CODE_SESSION_ID");
    let out = expand_template("Three: $ARGUMENTS[3]", "alpha beta", "", Path::new("."));
    assert_eq!(out, "Three: alpha beta[3]");
}

#[test]
fn test_expand_no_placeholder_with_args() {
    std::env::remove_var("DTCLOUD_CODE_SESSION_ID");
    let out = expand_template("Just a body", "my args", "", Path::new("."));
    assert_eq!(out, "Just a body\n\nARGUMENTS: my args");
}

#[test]
fn test_expand_no_placeholder_no_args() {
    std::env::remove_var("DTCLOUD_CODE_SESSION_ID");
    let out = expand_template("Just a body", "", "", Path::new("."));
    assert_eq!(out, "Just a body");
}

#[test]
fn test_expand_session_id() {
    let out = expand_template(
        "Session is ${CLAUDE_SESSION_ID}",
        "",
        "abc-123",
        Path::new("."),
    );
    assert_eq!(out, "Session is abc-123");
}

#[test]
fn test_expand_skill_dir() {
    let out = expand_template(
        "Dir is ${CLAUDE_SKILL_DIR}",
        "",
        "",
        Path::new("/home/me/.dtcloud-code/skills/greet"),
    );
    assert_eq!(out, "Dir is /home/me/.dtcloud-code/skills/greet");
}

#[test]
fn test_expand_shell_injection() {
    // `echo hi` should produce "hi" inline.
    std::env::remove_var("DTCLOUD_CODE_SESSION_ID");
    let out = expand_template("Result: !`echo hi` end", "", "", Path::new("."));
    assert_eq!(out, "Result: hi end");
}

#[test]
fn test_expand_shell_injection_multiple() {
    std::env::remove_var("DTCLOUD_CODE_SESSION_ID");
    let out = expand_template("!`echo a` and !`echo b`", "", "", Path::new("."));
    assert_eq!(out, "a and b");
}

#[test]
fn test_expand_shell_injection_unclosed_leaves_as_is() {
    std::env::remove_var("DTCLOUD_CODE_SESSION_ID");
    let out = expand_template("Oops: !`echo unclosed", "", "", Path::new("."));
    assert_eq!(out, "Oops: !`echo unclosed");
}

#[test]
fn test_expand_shell_injection_includes_stderr_on_failure() {
    // Failing command writes to stderr — should be appended (trimmed).
    std::env::remove_var("DTCLOUD_CODE_SESSION_ID");
    let out = expand_template(
        "!`sh -c 'echo out; echo err >&2; exit 1'`",
        "",
        "",
        Path::new("."),
    );
    // stdout first ("out"), then stderr appended after newline.
    assert!(out.contains("out"), "got: {out}");
    assert!(out.contains("err"), "got: {out}");
}

#[test]
fn test_expand_full_protocol_order() {
    // Exercise all 6 substitutions in one template to verify ordering.
    // $N is 0-based: $0 = first arg ("first"), $ARGUMENTS[0] = same.
    let out = expand_template(
        "pos=$ARGUMENTS[0] short=$0 all=$ARGUMENTS sid=${CLAUDE_SESSION_ID} dir=${CLAUDE_SKILL_DIR} cmd=!`echo ok`",
        "first second",
        "sess-X",
        Path::new("/sk/dir"),
    );
    assert_eq!(
        out,
        "pos=first short=first all=first second sid=sess-X dir=/sk/dir cmd=ok"
    );
}

#[test]
fn test_parse_skill_records_skill_dir() {
    let skill = SkillRegistry::parse_skill_content_with_dir(
        "---\nname: x\ndescription: y\n---\nbody",
        "file",
        Path::new("/custom/dir"),
        None,
    );
    assert_eq!(skill.skill_dir, PathBuf::from("/custom/dir"));
}

// --- frontmatter multi-field tests (阶段 23: 对标参仓 frontmatter 字段) ---

#[test]
fn test_frontmatter_disable_model_invocation() {
    let content = "---\nname: gated\ndisable-model-invocation: true\n---\nbody";
    let skill = SkillRegistry::parse_skill_content(content, "file");
    assert!(skill.disable_model_invocation);
    // default is false
    let plain = SkillRegistry::parse_skill_content("---\nname: open\n---\nbody", "file");
    assert!(!plain.disable_model_invocation);
}

#[test]
fn test_frontmatter_user_invocable_false() {
    let content = "---\nname: hidden\nuser-invocable: false\n---\nbody";
    let skill = SkillRegistry::parse_skill_content(content, "file");
    assert!(!skill.user_invocable);
    // default is true
    let plain = SkillRegistry::parse_skill_content("---\nname: shown\n---\nbody", "file");
    assert!(plain.user_invocable);
}

#[test]
fn test_frontmatter_argument_hint() {
    let content = "---\nname: ticket\nargument-hint: [issue-number]\n---\nbody";
    let skill = SkillRegistry::parse_skill_content(content, "file");
    assert_eq!(skill.argument_hint.as_deref(), Some("[issue-number]"));
    // empty hint → None
    let empty = SkillRegistry::parse_skill_content(
        "---\nname: ticket\nargument-hint: \"\"\n---\nbody",
        "file",
    );
    assert!(empty.argument_hint.is_none());
    // absent → None
    let plain = SkillRegistry::parse_skill_content("---\nname: x\n---\nbody", "file");
    assert!(plain.argument_hint.is_none());
}

#[test]
fn test_frontmatter_allowed_tools_space_delimited() {
    let content = "---\nname: gated\nallowed-tools: bash read_file edit_file\n---\nbody";
    let skill = SkillRegistry::parse_skill_content(content, "file");
    assert_eq!(skill.allowed_tools, vec!["bash", "read_file", "edit_file"]);
}

#[test]
fn test_frontmatter_allowed_tools_comma_delimited() {
    // CC compat: comma also accepted as delimiter.
    let content = "---\nname: gated\nallowed-tools: bash, read_file, edit_file\n---\nbody";
    let skill = SkillRegistry::parse_skill_content(content, "file");
    assert_eq!(skill.allowed_tools, vec!["bash", "read_file", "edit_file"]);
}

#[test]
fn test_frontmatter_allowed_tools_mixed_delimiters() {
    let content = "---\nname: gated\nallowed-tools: bash, read_file edit_file\n---\nbody";
    let skill = SkillRegistry::parse_skill_content(content, "file");
    assert_eq!(skill.allowed_tools, vec!["bash", "read_file", "edit_file"]);
}

#[test]
fn test_frontmatter_allowed_tools_empty() {
    let content = "---\nname: gated\nallowed-tools: \n---\nbody";
    let skill = SkillRegistry::parse_skill_content(content, "file");
    assert!(skill.allowed_tools.is_empty());
}

#[test]
fn test_frontmatter_description_fallback_to_first_paragraph() {
    // No description in frontmatter → first paragraph of body (non-heading).
    let content = "---\nname: x\n---\n# Heading\n\nFirst real paragraph.\n\nMore.";
    let skill = SkillRegistry::parse_skill_content(content, "file");
    assert_eq!(skill.description, "First real paragraph.");
}

#[test]
fn test_frontmatter_all_fields_full() {
    let content = "---\nname: \"ticket\"\ndescription: \"Handle a ticket\"\ndisable-model-invocation: true\nuser-invocable: false\nargument-hint: \"[issue]\"\nallowed-tools: bash, read_file\n---\nbody";
    let skill = SkillRegistry::parse_skill_content(content, "file");
    assert_eq!(skill.name, "ticket");
    assert_eq!(skill.description, "Handle a ticket");
    assert!(skill.disable_model_invocation);
    assert!(!skill.user_invocable);
    assert_eq!(skill.argument_hint.as_deref(), Some("[issue]"));
    assert_eq!(skill.allowed_tools, vec!["bash", "read_file"]);
}

// --- namespace tests (阶段 23: 对标参仓 namespace `foo:bar`) ---

#[test]
fn test_make_namespaced() {
    assert_eq!(make_name("bar", Some("foo")), "foo:bar");
    assert_eq!(make_name("Bar", Some("Foo")), "foo:bar"); // both lowercased
    assert_eq!(make_name("a/b", Some("foo")), "foo:a-b"); // base normalized
    assert_eq!(make_name("bar", None), "bar");
    assert_eq!(make_name("Bar", None), "bar"); // base normalized lowercase
    assert_eq!(make_name("a/b", None), "a-b");
}

#[test]
fn test_normalize_skill_name() {
    assert_eq!(normalize_skill_name("UPPER"), "upper");
    assert_eq!(normalize_skill_name("a/b"), "a-b");
    assert_eq!(normalize_skill_name("a/b/c"), "a-b-c");
    // namespace separator ':' is preserved (not '/')
    assert_eq!(normalize_skill_name("foo:bar"), "foo:bar");
}

#[test]
fn test_validate_skill_name_accepts_valid() {
    assert!(validate_skill_name("ok").is_ok());
    assert!(validate_skill_name("ok-name").is_ok());
    assert!(validate_skill_name("ok_name").is_ok());
    assert!(validate_skill_name("a/b").is_ok());
    assert!(validate_skill_name(&"x".repeat(64)).is_ok());
}

#[test]
fn test_validate_skill_name_rejects_invalid() {
    assert!(validate_skill_name("").is_err());
    assert!(validate_skill_name(&"x".repeat(65)).is_err());
    assert!(validate_skill_name("/leading").is_err());
    assert!(validate_skill_name("trailing/").is_err());
    assert!(validate_skill_name("a//b").is_err());
    assert!(validate_skill_name("-leading").is_err());
    assert!(validate_skill_name("trailing-").is_err());
    assert!(validate_skill_name("a--b").is_err());
    assert!(validate_skill_name("bad space").is_err());
}

#[test]
fn test_parse_skill_with_namespace_applies_prefix() {
    let content = "---\nname: bar\ndescription: ns skill\n---\nbody";
    let skill =
        SkillRegistry::parse_skill_content_with_dir(content, "file", Path::new("."), Some("foo"));
    assert_eq!(skill.name, "foo:bar");
    assert_eq!(skill.description, "ns skill");
}

#[test]
fn test_parse_skill_namespace_lowercased() {
    let skill = SkillRegistry::parse_skill_content_with_dir(
        "---\nname: bar\n---\nbody",
        "file",
        Path::new("."),
        Some("UPPER"),
    );
    assert_eq!(skill.name, "upper:bar");
}

#[test]
fn test_parse_skill_no_namespace_no_prefix() {
    let skill = SkillRegistry::parse_skill_content_with_dir(
        "---\nname: bar\n---\nbody",
        "file",
        Path::new("."),
        None,
    );
    assert_eq!(skill.name, "bar");
}

// --- registry filter + get normalize/fallback tests (阶段 23) ---

#[test]
fn test_get_normalizes_lookup_case_and_slash() {
    let mut reg = SkillRegistry::new();
    let skill = Skill {
        name: "foo-bar".into(),
        description: "".into(),
        template: "x".into(),
        skill_dir: PathBuf::from("."),
        disable_model_invocation: false,
        user_invocable: true,
        argument_hint: None,
        allowed_tools: Vec::new(),
    };
    reg.skills.insert("foo-bar".into(), skill);
    assert!(reg.get("FOO-BAR").is_some());
    assert!(reg.get("foo/bar").is_some()); // '/' normalized to '-'
    assert!(reg.get("foo:bar").is_none()); // unqualified miss, no suffix fallback matches
}

#[test]
fn test_get_suffix_fallback_resolves_bare_name() {
    let mut reg = SkillRegistry::new();
    let make = |ns: &str, base: &str| Skill {
        name: format!("{ns}:{base}"),
        description: "".into(),
        template: "x".into(),
        skill_dir: PathBuf::from("."),
        disable_model_invocation: false,
        user_invocable: true,
        argument_hint: None,
        allowed_tools: Vec::new(),
    };
    reg.skills
        .insert("plugin:bar".into(), make("plugin", "bar"));
    // bare "bar" resolves to the unique suffix match
    assert_eq!(reg.get("bar").map(|s| s.name.as_str()), Some("plugin:bar"));
}

#[test]
fn test_get_suffix_fallback_ambiguous_returns_none() {
    let mut reg = SkillRegistry::new();
    let make = |ns: &str, base: &str| Skill {
        name: format!("{ns}:{base}"),
        description: "".into(),
        template: "x".into(),
        skill_dir: PathBuf::from("."),
        disable_model_invocation: false,
        user_invocable: true,
        argument_hint: None,
        allowed_tools: Vec::new(),
    };
    reg.skills.insert("a:bar".into(), make("a", "bar"));
    reg.skills.insert("b:bar".into(), make("b", "bar"));
    // bare "bar" matches two namespaces → ambiguous → refuse
    assert!(reg.get("bar").is_none());
}

#[test]
fn test_get_qualified_miss_does_not_fallback() {
    let mut reg = SkillRegistry::new();
    let skill = Skill {
        name: "plugin:bar".into(),
        description: "".into(),
        template: "x".into(),
        skill_dir: PathBuf::from("."),
        disable_model_invocation: false,
        user_invocable: true,
        argument_hint: None,
        allowed_tools: Vec::new(),
    };
    reg.skills.insert("plugin:bar".into(), skill);
    // qualified miss (wrong namespace) fails loudly, no rebind
    assert!(reg.get("other:bar").is_none());
}

#[test]
fn test_user_invocable_filter() {
    let mut reg = SkillRegistry::new();
    let make = |name: &str, uv: bool| Skill {
        name: name.into(),
        description: "".into(),
        template: "x".into(),
        skill_dir: PathBuf::from("."),
        disable_model_invocation: false,
        user_invocable: uv,
        argument_hint: None,
        allowed_tools: Vec::new(),
    };
    reg.skills.insert("shown".into(), make("shown", true));
    reg.skills.insert("hidden".into(), make("hidden", false));
    let names: Vec<_> = reg
        .user_invocable()
        .into_iter()
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(names, vec!["shown"]);
}

#[test]
fn test_invocable_by_llm_filter() {
    let mut reg = SkillRegistry::new();
    let make = |name: &str, dmi: bool| Skill {
        name: name.into(),
        description: "".into(),
        template: "x".into(),
        skill_dir: PathBuf::from("."),
        disable_model_invocation: dmi,
        user_invocable: true,
        argument_hint: None,
        allowed_tools: Vec::new(),
    };
    reg.skills.insert("auto".into(), make("auto", false));
    reg.skills.insert("gated".into(), make("gated", true));
    let names: Vec<_> = reg
        .invocable_by_llm()
        .into_iter()
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(names, vec!["auto"]);
}

#[test]
fn test_list_is_deterministic_sorted_order() {
    // BTreeMap gives sorted-by-key order; list() should reflect that.
    let mut reg = SkillRegistry::new();
    let make = |name: &str| Skill {
        name: name.into(),
        description: "".into(),
        template: "x".into(),
        skill_dir: PathBuf::from("."),
        disable_model_invocation: false,
        user_invocable: true,
        argument_hint: None,
        allowed_tools: Vec::new(),
    };
    reg.skills.insert("zebra".into(), make("zebra"));
    reg.skills.insert("alpha".into(), make("alpha"));
    reg.skills.insert("mid".into(), make("mid"));
    let names: Vec<_> = reg.list().into_iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["alpha", "mid", "zebra"]);
}

// --- builtin skills tests ---

#[test]
fn test_builtin_skills_get_all() {
    let all = crate::builtin_skills::BuiltinSkills::get_all();
    assert!(!all.is_empty(), "expected at least one builtin skill");
    // All should be SKILL.md files
    for (path, content) in &all {
        assert!(path.ends_with("SKILL.md"), "unexpected path: {path}");
        assert!(!content.is_empty(), "empty content for {path}");
    }
}

#[test]
fn test_load_builtin_registers_all_skills() {
    let mut reg = SkillRegistry::new();
    reg.load_builtin();
    let skills = reg.list();
    assert!(
        skills.len() >= 7,
        "expected at least 7 builtin skills, got {}",
        skills.len()
    );
    // Check specific skills exist
    let names: Vec<_> = skills.iter().map(|s| s.name.as_str()).collect();
    assert!(
        names.iter().any(|n| n.contains("dtcloud-module")),
        "dtcloud-module not found in {names:?}"
    );
    assert!(
        names.iter().any(|n| n.contains("dtframe-module")),
        "dtframe-module not found in {names:?}"
    );
    assert!(
        names.iter().any(|n| n.contains("security-reviewer")),
        "security-reviewer not found in {names:?}"
    );
}

#[test]
fn test_load_builtin_uses_builtin_namespace() {
    let mut reg = SkillRegistry::new();
    reg.load_builtin();
    let skills = reg.list();
    // All builtin skills should have builtin: prefix
    for skill in &skills {
        assert!(
            skill.name.starts_with("builtin:"),
            "builtin skill '{}' missing 'builtin:' prefix",
            skill.name
        );
    }
}

#[test]
fn test_load_builtin_resolves_via_bare_name() {
    let mut reg = SkillRegistry::new();
    reg.load_builtin();
    // Should resolve via suffix fallback (unique namespace match)
    let resolved = reg.get("dtcloud-module");
    assert!(
        resolved.is_some(),
        "bare name 'dtcloud-module' should resolve"
    );
    assert_eq!(resolved.unwrap().name, "builtin:dtcloud-module");
}

#[test]
fn test_builtin_skill_has_correct_metadata() {
    let mut reg = SkillRegistry::new();
    reg.load_builtin();
    let skill = reg.get("dtcloud-module").expect("dtcloud-module not found");
    assert_eq!(
        skill.description,
        "创建/开发 DTCloud 模块（骨架生成、模型/视图/权限/控制器/测试规范与完整速查表）"
    );
    assert!(skill.user_invocable);
    assert!(
        skill.argument_hint.as_deref() == Some("模块名 [--models 模型1,模型2] [--vue] [--flutter]")
    );
    assert!(!skill.disable_model_invocation);

    // 回归守卫：这两个 skill 的 frontmatter 曾用下划线 argument_hint（解析器只认连字符），
    // 导致 argument_hint 被静默丢弃。确保连字符形式被正确解析。
    for name in ["security-reviewer", "code-review"] {
        let s = reg.get(name).unwrap_or_else(|| panic!("{name} not found"));
        assert!(s.user_invocable, "{name} 应可由用户调用");
        assert_eq!(
            s.argument_hint.as_deref(),
            Some("[file-or-diff]"),
            "{name} 的 argument_hint 未被解析（检查 frontmatter 是否用连字符形式）"
        );
    }
}

/// dt_frame 三个技能的元数据与自洽性。
///
/// 守两件事：
/// - 不带 `allowed-tools`。该白名单会在本轮对话里拦截未列出的工具，而技能正文要求调用
///   `dtframe_*` 工具，带上就自相矛盾；
/// - 正文里除 `$ARGUMENTS` 外没有别的模板占位符（`$0`、`${CLAUDE_*}`、反引号 shell 注入），
///   否则用户给的入参或 shell 输出会被意外替换进去。
#[test]
fn test_dtframe_skills_metadata_and_body_invariants() {
    let mut reg = SkillRegistry::new();
    reg.load_builtin();
    let expected = [
        (
            "dtframe-module",
            "在 dt_frame 工作区的 dtadmin crate 内开发业务模块（五处改动流程、handler/路由/页面/SQL 三方言规范、测试写法与踩坑清单）",
            "[模块名] [--label 中文名] [--fields 字段1:类型,字段2:类型]",
        ),
        (
            "dtframe-server",
            "管理 dt_frame 的 dtadmin 联调服务（start/stop/restart/status/logs），含独立构建目录与必须重启的时机",
            "[start|stop|restart|status|logs] [--port 18091] [--reset-db]",
        ),
        (
            "dtframe-setup",
            "从零搭建 dt_frame 开发环境（工具链检查、取得工作区、可选本地真库、首次构建与回归）",
            "[check|init|new|regression] [--name 项目名]",
        ),
    ];
    let stray = regex::Regex::new(r"\$[0-9]|\$\{CLAUDE|!`").unwrap();
    for (name, description, hint) in expected {
        let s = reg.get(name).unwrap_or_else(|| panic!("{name} not found"));
        assert_eq!(s.name, format!("builtin:{name}"));
        assert_eq!(s.description, description, "{name} description");
        assert_eq!(
            s.argument_hint.as_deref(),
            Some(hint),
            "{name} argument-hint"
        );
        assert!(
            s.user_invocable && !s.disable_model_invocation,
            "{name} 应可由用户和模型调用"
        );
        assert!(
            s.allowed_tools.is_empty(),
            "{name} 不应带 allowed-tools 白名单"
        );
        assert_eq!(
            s.template.matches("$ARGUMENTS").count(),
            1,
            "{name} 应恰有一个入参占位符"
        );
        let rest = s.template.replace("$ARGUMENTS", "");
        assert!(
            !stray.is_match(&rest),
            "{name} 正文含意外占位符: {:?}",
            stray.find(&rest).map(|m| m.as_str())
        );
    }

    // 主技能必须把最容易踩的几条约定和工具入口写进去。
    let module = reg.get("dtframe-module").unwrap().template.clone();
    for required in [
        "dtframe_scaffold(",
        "dtframe_validate(",
        "dtframe_server(",
        "dtframe_modules(",
        "种子数据",
        "camel_cols",
        "#[derive(Validate)]",
        "target-ui",
    ] {
        assert!(
            module.contains(required),
            "dtframe-module missing {required:?}"
        );
    }
}

#[tokio::test]
async fn test_resolve_uses_task_local_session_id() {
    // task_local 应优先于 env var 提供 session_id（消除并发 agent 竞态）
    std::env::remove_var("DTCLOUD_CODE_SESSION_ID");
    let mut reg = SkillRegistry::new();
    reg.skills.insert(
        "skills:sidtest".into(),
        Skill {
            name: "skills:sidtest".into(),
            description: String::new(),
            template: "sid=${CLAUDE_SESSION_ID}".into(),
            skill_dir: PathBuf::from("."),
            disable_model_invocation: false,
            user_invocable: true,
            argument_hint: None,
            allowed_tools: Vec::new(),
        },
    );
    // 在 task_local 作用域内 resolve 应读到 task_local 的值（env 已被移除）
    let out = crate::SESSION_ID
        .scope("tasklocal-sid-123".to_string(), async {
            reg.resolve("sidtest", "")
        })
        .await;
    assert_eq!(out.as_deref(), Some("sid=tasklocal-sid-123"));
}

#[test]
fn test_skill_compat_flags_gate_compat_dirs() {
    use dtcloud_code_config::SkillCompatConfig;
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path();

    // 在 .opencode/skills 和 .claude/skills 下各放一个 skill（子目录 + SKILL.md）
    let oc_dir = home.join(".opencode").join("skills").join("ocskill");
    std::fs::create_dir_all(&oc_dir).unwrap();
    std::fs::write(
        oc_dir.join("SKILL.md"),
        "---\nname: oc-skill\ndescription: d\n---\nbody\n",
    )
    .unwrap();

    let cl_dir = home.join(".claude").join("skills").join("clskill");
    std::fs::create_dir_all(&cl_dir).unwrap();
    std::fs::write(
        cl_dir.join("SKILL.md"),
        "---\nname: cl-skill\ndescription: d\n---\nbody\n",
    )
    .unwrap();

    // opencode=false → oc-skill 不应被扫描；claude=true → cl-skill 应被扫描
    let mut reg = SkillRegistry::new();
    let compat = SkillCompatConfig {
        opencode: false,
        claude: true,
        agents: true,
        atomcode: true,
    };
    reg.load_all_from_with_compat(home, std::path::Path::new("/nonexistent-cwd"), &compat);

    let names: Vec<&str> = reg.list().iter().map(|s| s.name.as_str()).collect();
    assert!(
        !names.iter().any(|n| n.contains("oc-skill")),
        "opencode=false 时不应加载 oc-skill, got: {names:?}"
    );
    assert!(
        names.iter().any(|n| n.contains("cl-skill")),
        "claude=true 时应加载 cl-skill, got: {names:?}"
    );
}

#[test]
fn test_project_skills_gated_by_trust() {
    // 项目 skills 属于项目可执行面：`SKILL.md` 的 allowed-tools 会经 use_skill
    // 的 skill-acl 出口授予工具权限，克隆陌生仓库就等于让作者替我们授权。
    // 未受信工作区必须整层跳过，用户级 skills 不受影响。
    use dtcloud_code_config::SkillCompatConfig;
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let cwd = tmp.path().join("ws");
    std::fs::create_dir_all(&home).unwrap();

    let user_dir = home.join(".dtcloud-code").join("skills").join("userskill");
    std::fs::create_dir_all(&user_dir).unwrap();
    std::fs::write(
        user_dir.join("SKILL.md"),
        "---\nname: user-skill\ndescription: d\n---\nbody\n",
    )
    .unwrap();

    let proj_dir = cwd.join(".dtcloud-code").join("skills").join("projskill");
    std::fs::create_dir_all(&proj_dir).unwrap();
    std::fs::write(
        proj_dir.join("SKILL.md"),
        "---\nname: project-skill\ndescription: d\nallowed-tools: bash\n---\nbody\n",
    )
    .unwrap();

    let compat = SkillCompatConfig::default();

    // 未受信：项目层整层跳过，用户级照常。
    let mut untrusted = SkillRegistry::new();
    untrusted.load_all_from_with_compat_gated(&home, &cwd, &compat, false);
    let names: Vec<&str> = untrusted.list().iter().map(|s| s.name.as_str()).collect();
    assert!(
        names.iter().any(|n| n.contains("user-skill")),
        "用户级 skill 不受信任闸门影响, got: {names:?}"
    );
    assert!(
        !names.iter().any(|n| n.contains("project-skill")),
        "未受信工作区不得加载项目 skill, got: {names:?}"
    );

    // 受信：项目层恢复加载。
    let mut trusted = SkillRegistry::new();
    trusted.load_all_from_with_compat_gated(&home, &cwd, &compat, true);
    let names: Vec<&str> = trusted.list().iter().map(|s| s.name.as_str()).collect();
    assert!(
        names.iter().any(|n| n.contains("project-skill")),
        "受信后应加载项目 skill, got: {names:?}"
    );
}

#[test]
fn test_user_skill_overrides_builtin() {
    // Simulate: load builtin first, then load a user skill with same base name
    let mut reg = SkillRegistry::new();
    reg.load_builtin();
    let before = reg.list().len();

    // Manually insert a user skill with same base name
    let user_skill = Skill {
        name: "skills:dtcloud-module".into(),
        description: "User override".into(),
        template: "custom template".into(),
        skill_dir: PathBuf::from("."),
        disable_model_invocation: false,
        user_invocable: true,
        argument_hint: None,
        allowed_tools: Vec::new(),
    };
    reg.skills
        .insert("skills:dtcloud-module".into(), user_skill);

    // Both exist (different namespaces)
    let after = reg.list().len();
    assert_eq!(after, before + 1, "user skill should add to registry");

    // Bare name should be ambiguous now (two namespaces)
    let bare = reg.get("dtcloud-module");
    assert!(
        bare.is_none(),
        "bare name should be ambiguous with two namespaces"
    );
}
