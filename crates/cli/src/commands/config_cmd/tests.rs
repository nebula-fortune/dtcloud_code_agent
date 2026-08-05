use super::*;

    /// 纯函数测试：`remove_toml_section` 删除指定段 + 段内所有行，
    /// 保留前后内容。这是 toggle 开关写回 config.toml 的核心步骤。
    #[test]
    fn remove_toml_section_removes_target_block() {
        let input = "[router]\nenabled = true\n\n[fallback]\nenabled = true\n";
        let out = remove_toml_section(input, "fallback");
        assert!(out.contains("[router]"), "前一段必须保留");
        // [router] 段的 enabled = true 必须保留；[fallback] 段同名行必须删除。
        // 统计 out 中「enabled = true」出现次数：1（前段保留）+ 0（后段删除）= 1。
        let count = out.matches("enabled = true").count();
        assert_eq!(
            count, 1,
            "应只保留前段 [router] 的 enabled = true，实际 output:\n{out:?}"
        );
        assert!(!out.contains("[fallback]"), "被删段标题行也应删除");
    }

    #[test]
    fn remove_toml_section_keeps_unrelated_sections() {
        let input = "[a]\nx = 1\n[b]\ny = 2\n[c]\nz = 3\n";
        let out = remove_toml_section(input, "b");
        assert!(out.contains("[a]"));
        assert!(out.contains("x = 1"));
        assert!(!out.contains("y = 2"), "b 段内行必须删除");
        assert!(out.contains("[c]"));
        assert!(out.contains("z = 3"));
    }

    #[test]
    fn remove_toml_section_noop_when_section_absent() {
        let input = "[a]\nx = 1\n[b]\ny = 2\n";
        let out = remove_toml_section(input, "nonexistent");
        assert_eq!(out, input, "不存在的段应保持原样");
    }

    #[test]
    fn remove_toml_section_handles_empty_input() {
        let out = remove_toml_section("", "router");
        assert_eq!(out, "");
    }

    #[test]
    fn remove_toml_section_handles_empty_section() {
        // 段存在但无内容（紧跟另一个段）。
        let input = "[router]\n[other]\nx = 1\n";
        let out = remove_toml_section(input, "router");
        assert!(out.contains("[other]"), "下一段必须保留");
        assert!(!out.contains("[router]"), "空段标题应被删除");
    }
