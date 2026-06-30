//! Code graph tools: list_symbols, read_symbol, find_references, trace_callers,
//! trace_callees, trace_chain, file_deps, blast_radius, web_search, web_fetch,
//! lsp_query.

pub mod list_symbols;
pub mod read_symbol;
pub mod find_references;
pub mod trace_callers;
pub mod trace_callees;
pub mod trace_chain;
pub mod file_deps;
pub mod blast_radius;
pub mod web_search;
pub mod web_fetch;
pub mod lsp_query;

use dtcloud_code_core::tool::Tool;
use std::sync::Arc;

/// Return all codegraph tools as an explicit array.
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
    ]
}
