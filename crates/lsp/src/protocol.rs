//! LSP protocol types: the subset of [LSP 3.17](https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/)
//! used by this crate.
//!
//! We deliberately hand-roll minimal types instead of pulling `lsp-types` — the
//! feature surface is small (textDocument/definition, hover, references,
//! documentSymbol, callHierarchy, workspace/symbol), and a self-contained
//! definition keeps the new dependency count to zero (ROADMAP philosophy: avoid
//! transitive weight for narrow use-cases). All fields are JSON-compatible
//! through serde; unknown fields from the server are ignored (`#[serde(default)]`
//! on container types via the `Value`-based accessors in `client.rs`).

use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// JSON-RPC 2.0 envelope
// ---------------------------------------------------------------------------

/// A JSON-RPC 2.0 request. Requests have an `id` and expect a response.
#[derive(Debug, Clone, Serialize)]
pub struct Request {
    pub jsonrpc: &'static str,
    pub id: u64,
    pub method: String,
    pub params: serde_json::Value,
}

impl Request {
    #[must_use]
    pub fn new(id: u64, method: impl Into<String>, params: serde_json::Value) -> Self {
        Self {
            jsonrpc: "2.0",
            id,
            method: method.into(),
            params,
        }
    }
}

/// A JSON-RPC 2.0 notification. Notifications carry no `id` and expect no
/// response (e.g. `initialized`, `textDocument/didOpen`, `exit`).
#[derive(Debug, Clone, Serialize)]
pub struct Notification {
    pub jsonrpc: &'static str,
    pub method: String,
    pub params: serde_json::Value,
}

impl Notification {
    #[must_use]
    pub fn new(method: impl Into<String>, params: serde_json::Value) -> Self {
        Self {
            jsonrpc: "2.0",
            method: method.into(),
            params,
        }
    }
}

/// Discriminated JSON-RPC message received from the server. The transport
/// parses raw bytes into this enum so the client can route responses to
/// in-flight requests and forward notifications/logs to the caller.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Message {
    /// A response to one of our requests (matches the `id` we sent).
    Response {
        id: u64,
        #[serde(default)]
        result: serde_json::Value,
        #[serde(default)]
        error: Option<RpcError>,
    },
    /// A server-initiated notification (no `id`) or request. We only consume
    /// the former; server-initiated requests are rare on the queries we issue
    /// and are treated as notifications if they arrive.
    Notification {
        method: String,
        #[serde(default)]
        params: serde_json::Value,
    },
}

/// JSON-RPC 2.0 error object.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(default)]
    pub data: Option<serde_json::Value>,
}

// ---------------------------------------------------------------------------
// LSP positions / ranges / locations
// ---------------------------------------------------------------------------

/// Zero-based line/character position (the on-the-wire LSP convention).
/// `client.rs` converts to/from the 1-based positions exposed to callers.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct Position {
    pub line: u32,
    pub character: u32,
}

impl Position {
    /// Build from a 1-based (line, column) as exposed to the model / user.
    #[must_use]
    pub fn from_one_based(line: usize, column: usize) -> Self {
        Self {
            line: line.saturating_sub(1) as u32,
            character: column.saturating_sub(1) as u32,
        }
    }

    /// Convert back to 1-based (line, column).
    #[must_use]
    pub fn to_one_based(self) -> (usize, usize) {
        (self.line as usize + 1, self.character as usize + 1)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Location {
    pub uri: String,
    pub range: Range,
}

impl Location {
    /// Format as `file:<path>:<line>:<col>` for compact human-readable output.
    /// Strips a `file://` prefix from the URI when present.
    #[must_use]
    pub fn display(&self) -> String {
        let path = self.uri.strip_prefix("file://").unwrap_or(&self.uri);
        let (l, c) = self.range.start.to_one_based();
        format!("{path}:{l}:{c}")
    }
}

/// One item in a `textDocument/documentSymbol` response.
#[derive(Debug, Clone, Deserialize)]
pub struct DocumentSymbol {
    pub name: String,
    #[serde(default)]
    pub kind: u32,
    #[serde(default)]
    pub range: Option<Range>,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub children: Vec<DocumentSymbol>,
}

/// One item in a `workspace/symbol` response.
#[derive(Debug, Clone, Deserialize)]
pub struct SymbolInformation {
    pub name: String,
    #[serde(default)]
    pub kind: u32,
    #[serde(default)]
    pub location: Option<Location>,
    #[serde(default)]
    #[serde(rename = "containerName")]
    pub container_name: Option<String>,
}

/// Call hierarchy item (input to / output from prepare/incoming/outgoing).
#[derive(Debug, Clone, Deserialize)]
pub struct CallHierarchyItem {
    pub name: String,
    #[serde(default)]
    pub kind: u32,
    #[serde(default)]
    pub uri: Option<String>,
    #[serde(default)]
    pub range: Option<Range>,
    #[serde(default)]
    pub detail: Option<String>,
}

impl CallHierarchyItem {
    /// Compact human-readable form (`path:line:col  name`).
    #[must_use]
    pub fn display(&self) -> String {
        let path = self
            .uri
            .as_deref()
            .and_then(|u| u.strip_prefix("file://"))
            .unwrap_or_else(|| self.uri.as_deref().unwrap_or("<unknown>"));
        let pos = self
            .range
            .map(|r| {
                let (l, c) = r.start.to_one_based();
                format!(":{l}:{c}")
            })
            .unwrap_or_default();
        format!("{path}{pos}  {}", self.name)
    }
}

/// One entry of an `incomingCalls` / `outgoingCalls` response.
#[derive(Debug, Clone, Deserialize)]
pub struct CallHierarchyIncomingCall {
    pub from: CallHierarchyItem,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CallHierarchyOutgoingCall {
    pub to: CallHierarchyItem,
}

/// Numeric symbol kind → short tag (function/class/struct/...). The LSP
/// `SymbolKind` enum is 1-based and stable across versions.
#[must_use]
pub fn symbol_kind_name(kind: u32) -> &'static str {
    match kind {
        1 => "File",
        2 => "Module",
        3 => "Namespace",
        4 => "Package",
        5 => "Class",
        6 => "Method",
        7 => "Property",
        8 => "Field",
        9 => "Constructor",
        10 => "Enum",
        11 => "Interface",
        12 => "Function",
        13 => "Variable",
        14 => "Constant",
        15 => "String",
        16 => "Number",
        17 => "Boolean",
        18 => "Array",
        19 => "Object",
        20 => "Key",
        21 => "Null",
        22 => "EnumMember",
        23 => "Struct",
        24 => "Event",
        25 => "Operator",
        26 => "TypeParameter",
        _ => "Symbol",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_roundtrip() {
        let p = Position::from_one_based(5, 9);
        assert_eq!(p.line, 4);
        assert_eq!(p.character, 8);
        assert_eq!(p.to_one_based(), (5, 9));
    }

    #[test]
    fn position_one_clamps_to_zero() {
        let p = Position::from_one_based(0, 0);
        assert_eq!(p.line, 0);
        assert_eq!(p.character, 0);
    }

    #[test]
    fn location_display_strips_file_prefix() {
        let loc = Location {
            uri: "file:///a/b/c.rs".into(),
            range: Range {
                start: Position {
                    line: 3,
                    character: 7,
                },
                end: Position {
                    line: 3,
                    character: 8,
                },
            },
        };
        assert_eq!(loc.display(), "/a/b/c.rs:4:8");
    }

    #[test]
    fn location_display_keeps_non_file_uri() {
        let loc = Location {
            uri: "git://x".into(),
            range: Range {
                start: Position {
                    line: 0,
                    character: 0,
                },
                end: Position {
                    line: 0,
                    character: 0,
                },
            },
        };
        assert_eq!(loc.display(), "git://x:1:1");
    }

    #[test]
    fn symbol_kind_table() {
        assert_eq!(symbol_kind_name(12), "Function");
        assert_eq!(symbol_kind_name(5), "Class");
        assert_eq!(symbol_kind_name(23), "Struct");
        assert_eq!(symbol_kind_name(999), "Symbol");
    }

    #[test]
    fn request_serializes_jsonrpc_2() {
        let r = Request::new(7, "textDocument/definition", serde_json::json!({}));
        let v: serde_json::Value = serde_json::to_value(&r).unwrap();
        assert_eq!(v["jsonrpc"], "2.0");
        assert_eq!(v["id"], 7);
        assert_eq!(v["method"], "textDocument/definition");
    }

    #[test]
    fn message_response_parses() {
        let m: Message =
            serde_json::from_str(r#"{"id":1,"result":{"x":1}}"#).expect("parse response");
        match m {
            Message::Response { id, result, error } => {
                assert_eq!(id, 1);
                assert_eq!(result["x"], 1);
                assert!(error.is_none());
            }
            _ => panic!("expected Response"),
        }
    }

    #[test]
    fn message_notification_parses() {
        let m: Message =
            serde_json::from_str(r#"{"method":"window/logMessage","params":{"msg":"hi"}}"#)
                .expect("parse notification");
        match m {
            Message::Notification { method, params } => {
                assert_eq!(method, "window/logMessage");
                assert_eq!(params["msg"], "hi");
            }
            _ => panic!("expected Notification"),
        }
    }
}
