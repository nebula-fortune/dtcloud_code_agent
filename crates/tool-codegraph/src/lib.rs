//! Code graph tools: `list_symbols`, `read_symbol`, `find_references`, `trace_callers`,
//! `trace_callees`, `trace_chain`, `file_deps`, `blast_radius`, `web_search`, `web_fetch`,
//! `lsp_query`, `repo_map`, `ast_search`, `ast_find`, `ast_edit`.
//!
//! Note on the AST split: `repo_map`/`ast_search`/`ast_find`/`ast_edit` are built on
//! real tree-sitter grammars (repo_map/ast_search via each grammar's bundled `TAGS_QUERY` /
//! S-expression queries; ast_find/ast_edit via the ast-grep-core bridge in `ast_grep_lang`).
//! The symbol/call-graph tools (`list_symbols`, `trace_callers`, `trace_callees`,
//! `blast_radius`) remain regex-based — they are not migrated (see batch10 S3 实施记录).

pub mod ast;
pub mod ast_edit;
pub mod ast_find;
pub mod ast_grep_lang;
pub mod ast_search;
pub mod blast_radius;
pub mod file_deps;
pub mod find_references;
pub mod list_symbols;
pub mod lsp_query;
pub mod parse_cache;
pub mod read_symbol;
pub mod repo_map;
pub mod trace_callees;
pub mod trace_callers;
pub mod trace_chain;
pub mod web_fetch;
pub mod web_http;
pub mod web_search;

use dtcloud_code_core::tool::Tool;
use std::sync::Arc;

/// Return all codegraph tools as an explicit array.
#[must_use]
pub fn all_codegraph_tools() -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(list_symbols::ListSymbols),
        Arc::new(read_symbol::ReadSymbol),
        Arc::new(find_references::FindReferences),
        Arc::new(trace_callers::TraceCallers),
        Arc::new(trace_callees::TraceCallees),
        Arc::new(trace_chain::TraceChain),
        Arc::new(file_deps::FileDeps),
        Arc::new(blast_radius::BlastRadius),
        Arc::new(web_search::WebSearch),
        Arc::new(web_fetch::WebFetch),
        Arc::new(lsp_query::LspQuery),
        Arc::new(repo_map::RepoMap),
        Arc::new(ast_search::AstSearch),
        Arc::new(ast_find::AstFind),
        Arc::new(ast_edit::AstEdit),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_all_codegraph_tools_count() {
        let tools = all_codegraph_tools();
        assert_eq!(tools.len(), 15);
    }

    #[test]
    fn test_all_codegraph_tools_names() {
        let tools = all_codegraph_tools();
        let names: Vec<&str> = tools.iter().map(|t| t.name()).collect();
        assert!(names.contains(&"list_symbols"));
        assert!(names.contains(&"read_symbol"));
        assert!(names.contains(&"find_references"));
        assert!(names.contains(&"trace_callers"));
        assert!(names.contains(&"trace_callees"));
        assert!(names.contains(&"trace_chain"));
        assert!(names.contains(&"file_deps"));
        assert!(names.contains(&"blast_radius"));
        assert!(names.contains(&"web_search"));
        assert!(names.contains(&"web_fetch"));
        assert!(names.contains(&"lsp_query"));
        assert!(names.contains(&"repo_map"));
    }

    #[test]
    fn test_all_codegraph_tools_unique() {
        let tools = all_codegraph_tools();
        let mut names: Vec<&str> = tools.iter().map(|t| t.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), tools.len());
    }
}
