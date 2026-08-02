//! Message types for the agent loop.

use serde::{Deserialize, Serialize};

/// Role of a message participant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

/// A tool call requested by the model.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    /// Unique id for this tool call (from the API response).
    pub id: String,
    /// The function name to invoke.
    pub name: String,
    /// JSON-encoded arguments.
    pub arguments: String,
}

/// A tool result to feed back to the model.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolResult {
    /// The tool call id this result corresponds to.
    pub tool_call_id: String,
    /// The output text (or error message).
    pub content: String,
    /// Whether the tool execution failed.
    pub is_error: bool,
}

/// 多模态附件。挂在 `Message.attachments` 上，供能力漏斗的"硬性能力门控"
/// 推断任务要求——例如"用户发了图片"→ 必须 vision=true 的模型。
///
/// **设计取舍**：当前 `Message.content` 是纯 `String`，无法承载图片/音频的
/// 二进制或 URL。全面改造 Message 为 content-parts 数组（OpenAI/Anthropic
/// 风格）会破坏 session 序列化、provider build_body、truncate 等多处，工程
/// 量过大且偏离本轮目标。这里用独立的 `attachments` 字段旁路承载附件
/// 元信息，能力路由只读它的"类型标志"（有没有图/音频/文件），不需要真正
/// 把二进制塞进消息体——具体的多模态 wire format 仍由 provider 在 build_body
/// 时按需处理。向前兼容：字段 `#[serde(default)]`，旧 session 反序列化得空 Vec。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Attachment {
    /// 图片附件。`path` 是本地文件路径或 URL；`mime` 可选（image/png 等）。
    /// 能力漏斗据此设 `hard.vision = true` 的门控要求。
    Image {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mime: Option<String>,
    },
    /// 音频附件（预留）。能力漏斗据此设 `hard.audio = true`。
    Audio {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mime: Option<String>,
    },
    /// 普通文件附件（PDF、代码、文档等）。当前不触发能力门控，但能力漏斗
    /// 可用它计数（文件数多 → 任务可能更复杂）。
    File {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mime: Option<String>,
    },
}

impl Attachment {
    /// 是否为图片附件。
    #[must_use]
    pub fn is_image(&self) -> bool {
        matches!(self, Self::Image { .. })
    }

    /// 是否为音频附件。
    #[must_use]
    pub fn is_audio(&self) -> bool {
        matches!(self, Self::Audio { .. })
    }

    /// 附件路径（所有变体都有）。
    #[must_use]
    pub fn path(&self) -> &str {
        match self {
            Self::Image { path, .. }
            | Self::Audio { path, .. }
            | Self::File { path, .. } => path,
        }
    }
}

/// A single message in the conversation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: String,
    /// Tool calls requested by the assistant (only when role == Assistant).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    /// Tool call id (only when role == Tool).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// Whether the tool execution failed (only when role == Tool).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_error: Option<bool>,
    /// 多模态附件（仅 role == User 时有意义）。向前兼容：`#[serde(default)]`
    /// 让旧 session 反序列化得空 Vec。能力漏斗据此推断任务对模型的硬性
    /// 能力要求（如"有图片→必须 vision"）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
}

impl Message {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: Role::System,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            is_error: None,
            attachments: Vec::new(),
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            is_error: None,
            attachments: Vec::new(),
        }
    }

    /// 带附件的用户消息。能力漏斗据此推断"用户发了图片→必须 vision 模型"。
    pub fn user_with_attachments(
        content: impl Into<String>,
        attachments: Vec<Attachment>,
    ) -> Self {
        Self {
            role: Role::User,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            is_error: None,
            attachments,
        }
    }

    /// 阶段 32：带单张图片的用户消息便捷构造器（包装 user_with_attachments）。
    /// `path` 是本地文件路径或 URL；`mime` 可选（None 时由 provider 按扩展名推断）。
    /// 供 REPL/serve 等上层命令在用户粘贴图片路径时构造带 vision 附件的消息。
    #[must_use]
    pub fn user_with_image(
        content: impl Into<String>,
        path: impl Into<String>,
        mime: Option<String>,
    ) -> Self {
        Self::user_with_attachments(
            content,
            vec![Attachment::Image {
                path: path.into(),
                mime,
            }],
        )
    }

    /// 阶段 32：带多张图片的用户消息便捷构造器。
    /// `paths` 是图片路径列表（本地文件或 URL）。
    #[must_use]
    pub fn user_with_images(
        content: impl Into<String>,
        paths: Vec<String>,
    ) -> Self {
        let attachments: Vec<Attachment> = paths
            .into_iter()
            .map(|p| Attachment::Image {
                path: p,
                mime: None,
            })
            .collect();
        Self::user_with_attachments(content, attachments)
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: Role::Assistant,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            is_error: None,
            attachments: Vec::new(),
        }
    }

    pub fn assistant_with_tool_calls(
        content: impl Into<String>,
        tool_calls: Vec<ToolCall>,
    ) -> Self {
        Self {
            role: Role::Assistant,
            content: content.into(),
            tool_calls,
            tool_call_id: None,
            is_error: None,
            attachments: Vec::new(),
        }
    }

    pub fn tool_result(
        tool_call_id: impl Into<String>,
        content: impl Into<String>,
        is_error: bool,
    ) -> Self {
        Self {
            role: Role::Tool,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: Some(tool_call_id.into()),
            is_error: Some(is_error),
            attachments: Vec::new(),
        }
    }

    /// 该消息是否包含图片附件（能力漏斗的便捷查询）。
    #[must_use]
    pub fn has_image_attachment(&self) -> bool {
        self.attachments.iter().any(Attachment::is_image)
    }

    /// 该消息是否包含音频附件。
    #[must_use]
    pub fn has_audio_attachment(&self) -> bool {
        self.attachments.iter().any(Attachment::is_audio)
    }
}

/// `Default` 让全仓 `Message { role, content, ..Default::default() }` 构造
/// 能补齐新字段（attachments 等），加字段时不破坏现有构造点。
/// `role` 默认 `User`、`content` 默认空——但这只是为了让 Default 成立，
/// 实际构造点都应显式设置 role 和 content。
impl Default for Message {
    fn default() -> Self {
        Self {
            role: Role::User,
            content: String::new(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            is_error: None,
            attachments: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_system_message() {
        let msg = Message::system("hello");
        assert_eq!(msg.role, Role::System);
        assert_eq!(msg.content, "hello");
        assert!(msg.tool_calls.is_empty());
        assert!(msg.tool_call_id.is_none());
    }

    #[test]
    fn test_user_message() {
        let msg = Message::user("user input");
        assert_eq!(msg.role, Role::User);
        assert_eq!(msg.content, "user input");
    }

    #[test]
    fn test_assistant_message() {
        let msg = Message::assistant("response");
        assert_eq!(msg.role, Role::Assistant);
        assert_eq!(msg.content, "response");
        assert!(msg.tool_calls.is_empty());
    }

    #[test]
    fn test_assistant_with_tool_calls() {
        let calls = vec![ToolCall {
            id: "call_1".into(),
            name: "read_file".into(),
            arguments: r#"{"path": "x"}"#.into(),
        }];
        let msg = Message::assistant_with_tool_calls("thinking", calls);
        assert_eq!(msg.role, Role::Assistant);
        assert_eq!(msg.tool_calls.len(), 1);
        assert_eq!(msg.tool_calls[0].name, "read_file");
    }

    #[test]
    fn test_tool_result_ok() {
        let msg = Message::tool_result("call_1", "file content", false);
        assert_eq!(msg.role, Role::Tool);
        assert_eq!(msg.tool_call_id.as_deref(), Some("call_1"));
        assert_eq!(msg.is_error, Some(false));
    }

    #[test]
    fn test_tool_result_error() {
        let msg = Message::tool_result("call_2", "error msg", true);
        assert_eq!(msg.role, Role::Tool);
        assert_eq!(msg.is_error, Some(true));
    }

    #[test]
    fn test_message_serialization_roundtrip() {
        let original = Message::user("hello");
        let json = serde_json::to_string(&original).unwrap();
        let deserialized: Message = serde_json::from_str(&json).unwrap();
        assert_eq!(original.role, deserialized.role);
        assert_eq!(original.content, deserialized.content);
    }

    #[test]
    fn test_tool_call_serde() {
        let tc = ToolCall {
            id: "1".into(),
            name: "bash".into(),
            arguments: "{}".into(),
        };
        let json = serde_json::to_string(&tc).unwrap();
        assert!(json.contains("bash"));
        let back: ToolCall = serde_json::from_str(&json).unwrap();
        assert_eq!(back.name, "bash");
    }

    // ── attachments 多模态字段测试 ──

    #[test]
    fn user_with_image_attachment_flags_vision_need() {
        let msg = Message::user_with_attachments(
            "描述这张图",
            vec![Attachment::Image {
                path: "/tmp/x.png".into(),
                mime: Some("image/png".into()),
            }],
        );
        assert!(msg.has_image_attachment());
        assert!(!msg.has_audio_attachment());
    }

    #[test]
    fn user_without_attachments_has_no_image_flag() {
        let msg = Message::user("普通文本");
        assert!(!msg.has_image_attachment());
        assert!(msg.attachments.is_empty());
    }

    #[test]
    fn old_session_without_attachments_deserializes_to_empty() {
        // 向前兼容：旧 session JSON 没有 attachments 字段，反序列化得空 Vec。
        let old_json = r#"{"role":"user","content":"hi","tool_calls":[],"tool_call_id":null,"is_error":null}"#;
        let msg: Message = serde_json::from_str(old_json).expect("old session deserializes");
        assert_eq!(msg.content, "hi");
        assert!(msg.attachments.is_empty());
    }

    #[test]
    fn attachment_serde_roundtrip() {
        let a = Attachment::Image {
            path: "/tmp/a.png".into(),
            mime: None,
        };
        let json = serde_json::to_string(&a).unwrap();
        assert!(json.contains("\"kind\":\"image\""));
        let back: Attachment = serde_json::from_str(&json).unwrap();
        assert!(back.is_image());
        assert_eq!(back.path(), "/tmp/a.png");
    }

    #[test]
    fn default_message_has_empty_attachments() {
        let m = Message::default();
        assert!(m.attachments.is_empty());
    }
}
