//! `read_image` tool: read an image file and return base64-encoded content
//! plus metadata (dimensions, format, size). Intended for vision-capable
//! models that accept inline images.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;
use std::path::Path;

pub struct ReadImage;

#[derive(Deserialize)]
struct Args {
    /// Path to the image file.
    path: String,
    /// If true, return only metadata (no base64 payload). Default: false.
    #[serde(default)]
    metadata_only: bool,
}

#[async_trait]
impl Tool for ReadImage {
    fn name(&self) -> &'static str {
        "read_image"
    }

    fn description(&self) -> &'static str {
        "Read an image file and return base64-encoded content plus metadata (dimensions, format, size). For vision-capable models. Set metadata_only=true to skip the base64 payload."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Path to the image file" },
                "metadata_only": { "type": "boolean", "description": "Return only metadata, no base64 payload (default: false)", "default": false }
            },
            "required": ["path"]
        })
    }

    fn read_only(&self) -> bool {
        true
    }

    fn parallel_safe(&self) -> bool {
        true
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        let path = Path::new(&args.path);
        if !tokio::fs::try_exists(path).await.unwrap_or(false) {
            return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                "file not found: {}",
                args.path
            )));
        }

        let metadata = tokio::fs::metadata(path).await.map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!(
                "cannot stat {}: {}",
                args.path, e
            ))
        })?;

        let file_size = metadata.len();
        let format = guess_format(path);

        // Read a bounded prefix (64 KiB) for dimension guessing via async IO,
        // then parse the headers in memory — never reads the whole file, so a
        // multi-GB image cannot OOM here.
        let prefix = read_prefix_async(path, 64 * 1024).await.unwrap_or_default();
        let (width, height) = guess_dimensions_from_bytes(&prefix);

        let mut result = format!(
            "path: {}\nformat: {}\nsize: {} bytes\ndimensions: {}x{}",
            args.path, format, file_size, width, height
        );

        if !args.metadata_only {
            // Cap at 20 MB to avoid blowing up context. Check before reading
            // the file into memory (a multi-GB image would OOM otherwise).
            if file_size > 20 * 1024 * 1024 {
                return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                    "image too large ({file_size} bytes, max 20 MB)"
                )));
            }

            // Read and base64-encode.
            let data = tokio::fs::read(path).await.map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!(
                    "cannot read {}: {}",
                    args.path, e
                ))
            })?;

            use base64::Engine;
            let b64 = base64::engine::general_purpose::STANDARD.encode(&data);
            let mime = format_to_mime(&format);
            result.push_str(&format!(
                "\nmime: {}\nbase64_length: {}\nbase64:\ndata:{};base64,{}",
                mime,
                b64.len(),
                mime,
                b64
            ));
        }

        Ok(result)
    }
}

/// Guess image format from extension.
fn guess_format(path: &Path) -> String {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "png" => "png".to_string(),
        "jpg" | "jpeg" => "jpeg".to_string(),
        "gif" => "gif".to_string(),
        "webp" => "webp".to_string(),
        "bmp" => "bmp".to_string(),
        "svg" => "svg".to_string(),
        "ico" => "ico".to_string(),
        "tiff" | "tif" => "tiff".to_string(),
        "avif" => "avif".to_string(),
        _ => "unknown".to_string(),
    }
}

/// Map format to MIME type.
fn format_to_mime(format: &str) -> String {
    match format {
        "png" => "image/png".to_string(),
        "jpeg" => "image/jpeg".to_string(),
        "gif" => "image/gif".to_string(),
        "webp" => "image/webp".to_string(),
        "bmp" => "image/bmp".to_string(),
        "svg" => "image/svg+xml".to_string(),
        "tiff" => "image/tiff".to_string(),
        "avif" => "image/avif".to_string(),
        _ => "application/octet-stream".to_string(),
    }
}

/// Read at most `max` bytes from the start of `path` (async).
///
/// Memory usage is strictly bounded regardless of file size, so this is safe
/// to call on arbitrarily large files — a multi-GB image, or a giant blob
/// renamed to `.png`, cannot OOM the process here.
async fn read_prefix_async(path: &Path, max: u64) -> Option<Vec<u8>> {
    use tokio::io::AsyncReadExt;
    let file = tokio::fs::File::open(path).await.ok()?;
    let mut buf = Vec::new();
    file.take(max).read_to_end(&mut buf).await.ok()?;
    Some(buf)
}

/// Best-effort dimension guess from PNG/JPEG headers (no image dep needed).
/// Returns (0, 0) if the format is unknown or the header can't be parsed.
///
/// Only examines a small, bounded prefix of the file — never the whole
/// file — so this never triggers an OOM on huge inputs.
fn guess_dimensions_from_bytes(data: &[u8]) -> (u32, u32) {
    // PNG dimensions live in the first 24 bytes; JPEG dimensions live in a SOF
    // marker that may follow APPn/EXIF segments. 64 KiB comfortably covers
    // normal headers while keeping memory usage strictly bounded.

    // PNG: bytes 16-23 are width + height (big-endian u32 each).
    if data.len() >= 24 && &data[0..8] == b"\x89PNG\r\n\x1a\n" {
        let w = u32::from_be_bytes([data[16], data[17], data[18], data[19]]);
        let h = u32::from_be_bytes([data[20], data[21], data[22], data[23]]);
        return (w, h);
    }

    // JPEG: scan for SOF0 marker (0xFF 0xC0) and read dimensions.
    if data.len() >= 4 && &data[0..2] == b"\xff\xd8" {
        let mut i = 2;
        while i + 9 <= data.len() {
            if data[i] != 0xFF {
                break;
            }
            let marker = data[i + 1];
            // SOF0, SOF1, SOF2 markers carry dimensions.
            if matches!(marker, 0xC0..=0xC2) {
                let h = u32::from_be_bytes([0, 0, data[i + 5], data[i + 6]]);
                let w = u32::from_be_bytes([0, 0, data[i + 7], data[i + 8]]);
                return (w, h);
            }
            // Skip to next marker.
            if i + 3 < data.len() {
                let seg_len = u16::from_be_bytes([data[i + 2], data[i + 3]]) as usize;
                i += 2 + seg_len;
            } else {
                break;
            }
        }
    }

    (0, 0)
}

/// Save clipboard image data to ~/.dtcloud-code/images/ and return the path.
/// The caller is responsible for obtaining the raw image bytes from the
/// system clipboard (xclip, wl-paste, etc.).
pub fn save_clipboard_image(data: &[u8]) -> Result<String> {
    let home = std::env::var("HOME")
        .map_err(|_| dtcloud_code_core::error::CoreError::ToolError("$HOME not set".to_string()))?;
    save_clipboard_image_to(std::path::Path::new(&home), data)
}

/// 写入指定目录下的 .dtcloud-code/images/。与 env 解耦便于测试，
/// 避免并行测试通过修改 HOME 全局变量互相干扰。
fn save_clipboard_image_to(base: &std::path::Path, data: &[u8]) -> Result<String> {
    let dir = base.join(".dtcloud-code").join("images");
    std::fs::create_dir_all(&dir).map_err(|e| {
        dtcloud_code_core::error::CoreError::ToolError(format!(
            "create {} failed: {e}",
            dir.display()
        ))
    })?;

    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());

    // Guess format from magic bytes.
    let ext = if data.starts_with(b"\x89PNG") {
        "png"
    } else if data.starts_with(b"\xff\xd8") {
        "jpg"
    } else if data.starts_with(b"GIF8") {
        "gif"
    } else if data.starts_with(b"RIFF") && data.len() >= 12 && &data[8..12] == b"WEBP" {
        "webp"
    } else {
        "bin"
    };

    let filename = format!("clipboard_{timestamp}.{ext}");
    let path = dir.join(&filename);
    std::fs::write(&path, data).map_err(|e| {
        dtcloud_code_core::error::CoreError::ToolError(format!(
            "write {} failed: {e}",
            path.display()
        ))
    })?;

    Ok(path.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guess_format_works() {
        assert_eq!(guess_format(Path::new("photo.png")), "png");
        assert_eq!(guess_format(Path::new("photo.jpg")), "jpeg");
        assert_eq!(guess_format(Path::new("photo.jpeg")), "jpeg");
        assert_eq!(guess_format(Path::new("photo.webp")), "webp");
        assert_eq!(guess_format(Path::new("photo.xyz")), "unknown");
    }

    #[test]
    fn format_to_mime_works() {
        assert_eq!(format_to_mime("png"), "image/png");
        assert_eq!(format_to_mime("jpeg"), "image/jpeg");
        assert_eq!(format_to_mime("unknown"), "application/octet-stream");
    }

    #[test]
    fn guess_dimensions_png() {
        // Minimal valid PNG header with 1x1 dimensions.
        let mut png = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
        png.extend_from_slice(&[0; 8]); // IHDR chunk length + type placeholder
        png.extend_from_slice(&1u32.to_be_bytes()); // width = 1
        png.extend_from_slice(&1u32.to_be_bytes()); // height = 1
        png.extend_from_slice(&[0; 100]); // padding
        let (w, h) = guess_dimensions_from_bytes(&png);
        assert_eq!((w, h), (1, 1));
    }

    #[test]
    fn save_clipboard_image_writes_file() {
        // 1x1 red pixel PNG.
        let png_1x1: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08,
            0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00, 0x00, 0x00, 0x02, 0x00, 0x01, 0xE2, 0x21, 0xBC,
            0x33, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        // 写入临时目录而非真实 $HOME：并行测试会全局修改 HOME，
        // 直接调 save_clipboard_image 会与其他用例竞争 env 并污染用户目录。
        let temp_root = std::env::temp_dir().join(format!(
            "dtcloud-read-image-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let path = save_clipboard_image_to(&temp_root, png_1x1).unwrap();
        assert!(path.ends_with(".png"));
        assert!(std::path::Path::new(&path).exists());
        let _ = std::fs::remove_dir_all(&temp_root);
    }
}
