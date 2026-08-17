//! 本地图片附件解析（扩展名 → mime + base64）。
//!
//! 原本在 provider-openai / provider-claude 中各有一份相同实现（mime 映射
//! 表、读文件、base64），下沉到 core 供各 provider 复用；URL 语义差异
//! （OpenAI 透传 / Claude 拒绝）留在各 provider 的调用侧。

/// 本地图片附件的解析结果。
pub struct ImageAttachmentData {
    /// 推断出的 mime 类型（如 `image/png`）。
    pub mime: String,
    /// 文件内容的 base64 编码（无 data URL 前缀）。
    pub b64: String,
}

/// 读本地图片文件并按扩展名推断 mime（未知扩展名保守用 png）。
///
/// 文件不存在/读取失败 → None 并 warn（该附件被静默跳过，不阻断请求）。
/// 仅处理本地路径；URL 的取用策略由各 provider 决定（见模块文档）。
pub fn read_image_base64(path: &str) -> Option<ImageAttachmentData> {
    let p = std::path::Path::new(path);
    let bytes = match std::fs::read(p) {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(path = path, error = %e, "读取图片附件失败，跳过");
            return None;
        }
    };
    let mime = p
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| match s.to_ascii_lowercase().as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            _ => "image/png", // 未知扩展名保守用 png
        })
        .unwrap_or("image/png")
        .to_string();
    Some(ImageAttachmentData {
        mime,
        b64: super::base64_encode(&bytes),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::base64_encode;

    #[test]
    fn unknown_extension_defaults_to_png() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = dir.path().join("img.unknownext");
        std::fs::write(&p, b"x").unwrap();
        let data = read_image_base64(p.to_str().unwrap()).unwrap();
        assert_eq!(data.mime, "image/png");
        assert_eq!(data.b64, base64_encode(b"x"));
    }

    #[test]
    fn jpeg_extension_maps_to_jpeg() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = dir.path().join("photo.JPG");
        std::fs::write(&p, b"x").unwrap();
        let data = read_image_base64(p.to_str().unwrap()).unwrap();
        assert_eq!(data.mime, "image/jpeg");
    }

    #[test]
    fn missing_file_returns_none() {
        assert!(read_image_base64("/nonexistent/img.png").is_none());
    }
}
