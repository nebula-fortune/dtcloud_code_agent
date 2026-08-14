//! 内置离线问答库：高频问题本地直接回复，不走大模型。
//!
//! 设计：
//! - 问答库存 `~/.dtcloud-code/qa-library.json`，用 AES-GCM 加密
//!   （key 由机器标识哈希派生，防止用户直接编辑文件绕过内置问答）
//! - `qa` 字段：已审定的问答对（关键词触发，内置常见问题）
//! - `pending` 字段：useChat 未命中时收集的用户提问，供后续手动审核移入 `qa`
//!
//! 三个 Tauri 命令：
//! - `qa_library_lookup(query)`：本地匹配，返回 Option<(question, answer)>（命中即本地回复）
//! - `qa_library_record_pending(query)`：未命中时记录到 pending
//! - `qa_library_stats()`：返回问答库统计（已审定/待审核数量），供 UI 展示

use aes_gcm::{
    aead::{rand_core::RngCore, Aead, KeyInit, OsRng},
    Aes256Gcm, Nonce,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// 单条问答对
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QaEntry {
    /// 触发关键词（小写，命中任一即匹配）
    pub keywords: Vec<String>,
    /// 原始问题（展示用）
    pub question: String,
    /// 本地回复（支持简单 markdown）
    pub answer: String,
}

/// 问答库整体结构
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QaLibrary {
    /// 已审定的问答对
    pub qa: Vec<QaEntry>,
    /// 未命中收集到的用户提问（待审核）
    #[serde(default)]
    pub pending: Vec<String>,
}

/// 内置初始问答库（编译时从 `resources/qa-library.json` 内嵌）。
/// 该 JSON 是项目资源文件，团队可通过 PR 直接编辑贡献新问答，重新编译即生效。
/// 不在代码里写死数据，便于非开发人员维护问答内容。
const BUILTIN_QA_JSON: &str = include_str!("../../resources/qa-library.json");

impl Default for QaLibrary {
    fn default() -> Self {
        // 从内置 JSON 资源加载；解析失败回退到空库（不崩溃）
        let parsed: serde_json::Value = match serde_json::from_str(BUILTIN_QA_JSON) {
            Ok(v) => v,
            Err(_) => {
                return Self {
                    qa: vec![],
                    pending: vec![],
                }
            }
        };
        let qa = parsed["qa"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| serde_json::from_value::<QaEntry>(item.clone()).ok())
                    .collect()
            })
            .unwrap_or_default();
        Self {
            qa,
            pending: vec![],
        }
    }
}

/// 问答库文件名（存 ~/.dtcloud-code/ 下）
const QA_FILE: &str = "qa-library.bin";

/// 派生 AES-256 key：用机器标识（用户名 + 主目录 + OS）做 SHA-256。
/// 不是密码学强密钥（机器标识可预测），但足以防止用户随手编辑文件、
/// 跨机器拷贝后乱码——已满足"防止窥探/篡改"的产品目的。
fn derive_key() -> [u8; 32] {
    let mut hasher = Sha256::new();
    // 用户名
    if let Ok(user) = std::env::var("USERNAME").or_else(|_| std::env::var("USER")) {
        hasher.update(user.as_bytes());
    }
    // 主目录
    if let Some(home) = dtcloud_code_core::util::home_dir() {
        hasher.update(home.to_string_lossy().as_bytes());
    }
    // OS 固定盐（防止纯 user+home 在不同 OS 上撞 key）
    hasher.update(std::env::consts::OS.as_bytes());
    hasher.update(b"dtcloud-code-qa-library-v1");
    let result = hasher.finalize();
    let mut key = [0u8; 32];
    key.copy_from_slice(&result);
    key
}

/// 问答库文件路径
fn qa_path() -> Option<std::path::PathBuf> {
    let home = dtcloud_code_core::util::home_dir()?;
    Some(home.join(".dtcloud-code").join(QA_FILE))
}

/// 加载问答库：文件不存在或解密失败时回退到内置默认（不报错，保证可用）
fn load_library() -> QaLibrary {
    let path = match qa_path() {
        Some(p) => p,
        None => return QaLibrary::default(),
    };
    if !path.exists() {
        return QaLibrary::default();
    }
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(_) => return QaLibrary::default(),
    };
    // 文件格式：12 字节 nonce || 密文
    if bytes.len() < 13 {
        return QaLibrary::default();
    }
    let (nonce_bytes, ciphertext) = bytes.split_at(12);
    let key = derive_key().into();
    let cipher = Aes256Gcm::new(&key);
    let nonce = Nonce::from_slice(nonce_bytes);
    let plaintext = match cipher.decrypt(nonce, ciphertext) {
        Ok(p) => p,
        // 解密失败（机器换了/文件损坏）：回退默认，不崩溃
        Err(_) => return QaLibrary::default(),
    };
    serde_json::from_slice::<QaLibrary>(&plaintext).unwrap_or_default()
}

/// 保存问答库（加密后写盘）
fn save_library(lib: &QaLibrary) -> Result<(), String> {
    let path = qa_path().ok_or_else(|| "无法确定用户主目录".to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
    }
    let plaintext = serde_json::to_vec(lib).map_err(|e| format!("序列化失败: {e}"))?;
    let key = derive_key().into();
    let cipher = Aes256Gcm::new(&key);
    // nonce：每次保存用密码学随机 12 字节。AES-GCM 的 (key, nonce) 对绝不可
    // 重用（重用会泄露明文异或并允许伪造），此前从系统时间哈希派生，时钟
    // 回拨/同纳秒并发保存就可能撞 nonce。
    let mut nonce_bytes = [0u8; 12];
    OsRng.fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(nonce, plaintext.as_ref())
        .map_err(|e| format!("加密失败: {e}"))?;
    // 写文件：nonce || ciphertext
    let mut file_bytes = Vec::with_capacity(12 + ciphertext.len());
    file_bytes.extend_from_slice(&nonce_bytes);
    file_bytes.extend_from_slice(&ciphertext);
    std::fs::write(&path, file_bytes).map_err(|e| format!("写入失败: {e}"))?;
    Ok(())
}

/// 本地匹配：query 命中任一 entry 的关键词（小写包含）即返回该问答。
/// 匹配优先级：精确等于 > 包含。返回的 answer 让 useChat 直接作为回复。
#[tauri::command]
pub async fn qa_library_lookup(query: String) -> Result<Option<serde_json::Value>, String> {
    // 文件读 + AES 解密是同步 IO，移出 async worker。
    tokio::task::spawn_blocking(move || lookup_sync(&query))
        .await
        .map_err(|e| format!("问答库查询任务失败: {e}"))?
}

fn lookup_sync(query: &str) -> Result<Option<serde_json::Value>, String> {
    let lib = load_library();
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Ok(None);
    }
    // 先精确等于（最高优先级）
    for entry in &lib.qa {
        if entry.keywords.iter().any(|k| k.to_lowercase() == q) {
            return Ok(Some(serde_json::json!({
                "question": entry.question,
                "answer": entry.answer,
                "matched": "exact",
            })));
        }
    }
    // 再包含匹配（短查询长度阈值：≤6 字符避免长文本误匹配）
    if q.chars().count() <= 6 {
        for entry in &lib.qa {
            if entry.keywords.iter().any(|k| k.to_lowercase().contains(&q)) {
                return Ok(Some(serde_json::json!({
                    "question": entry.question,
                    "answer": entry.answer,
                    "matched": "contains",
                })));
            }
        }
    }
    Ok(None)
}

/// record_pending 的读-改-写锁：并发两条未命中提问时，没有它会互相覆盖丢数据。
static PENDING_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// 记录未命中的提问到 pending（去重 + 最多保留 200 条）
#[tauri::command]
pub async fn qa_library_record_pending(query: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let _guard = PENDING_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let q = query.trim();
        if q.is_empty() || q.starts_with('/') {
            return Ok(()); // 斜杠命令不收集
        }
        let mut lib = load_library();
        // 去重
        if lib.pending.iter().any(|p| p.trim() == q) {
            return Ok(());
        }
        lib.pending.push(q.to_string());
        // 截断保留最近 200 条
        if lib.pending.len() > 200 {
            let drop = lib.pending.len() - 200;
            lib.pending.drain(0..drop);
        }
        save_library(&lib)
    })
    .await
    .map_err(|e| format!("问答库记录任务失败: {e}"))?
}

/// 问答库统计（供 UI 展示）
#[tauri::command]
pub async fn qa_library_stats() -> Result<serde_json::Value, String> {
    tokio::task::spawn_blocking(|| {
        let lib = load_library();
        Ok(serde_json::json!({
            "qa_count": lib.qa.len(),
            "pending_count": lib.pending.len(),
            "pending_preview": lib.pending.iter().take(20).collect::<Vec<_>>(),
        }))
    })
    .await
    .map_err(|e| format!("问答库统计任务失败: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_loads_from_builtin_json() {
        // 内置 JSON 应能正确解析，且至少包含若干问答
        let lib = QaLibrary::default();
        assert!(!lib.qa.is_empty(), "内置问答库不应为空");
        // 第一条应有非空 keywords/question/answer
        let first = &lib.qa[0];
        assert!(!first.keywords.is_empty());
        assert!(!first.question.is_empty());
        assert!(!first.answer.is_empty());
        // pending 初始为空
        assert!(lib.pending.is_empty());
    }

    #[test]
    fn builtin_json_is_valid() {
        // 直接验证 resources/qa-library.json 是合法 JSON 且有 qa 数组
        let parsed: serde_json::Value = serde_json::from_str(BUILTIN_QA_JSON).unwrap();
        assert!(parsed["qa"].is_array());
        assert!(parsed["qa"].as_array().unwrap().len() >= 3);
    }
}
