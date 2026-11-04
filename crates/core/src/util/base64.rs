//! 最小 base64 编码（避免引入新依赖；标准字母表，无换行）。
//!
//! 原本在 provider-openai / provider-claude 中各有一份相同实现，下沉到 core
//! 供各 provider 复用。

/// 标准 base64 编码（RFC 4648，无换行，`=` 填充）。
pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// 标准 base64 解码（RFC 4648；接受 `=` 填充，拒绝非法字符/非规范长度）。
/// 供 browser 工具解码 CDP 截图数据等场景使用，与 `base64_encode` 成对。
pub fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
    // 去空白（CDP 返回的 data 偶尔带换行）后校验长度与字符集。
    let compact: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.is_empty() {
        return Ok(Vec::new());
    }
    if !compact.len().is_multiple_of(4) {
        return Err(format!(
            "base64: 长度 {}(不合规（须为 4 的倍数）",
            compact.len()
        ));
    }
    let table = |c: char| -> Option<u32> {
        match c {
            'A'..='Z' => Some(c as u32 - 'A' as u32),
            'a'..='z' => Some(c as u32 - 'a' as u32 + 26),
            '0'..='9' => Some(c as u32 - '0' as u32 + 52),
            '+' => Some(62),
            '/' => Some(63),
            _ => None,
        }
    };
    let mut bytes = Vec::with_capacity(compact.len() / 4 * 3);
    let chars: Vec<char> = compact.chars().collect();
    for chunk in chars.chunks(4) {
        let pad = chunk.iter().filter(|&&c| c == '=').count();
        if pad > 2 || (pad > 0 && !chunk[4 - pad..].iter().all(|&c| c == '=')) {
            return Err("base64: 填充符位置非法".to_string());
        }
        let n0 = table(chunk[0]).ok_or("base64: 非法字符")?;
        let n1 = table(chunk[1]).ok_or("base64: 非法字符")?;
        let n2 = match chunk.get(2) {
            Some(&'=') => None,
            Some(&c) => Some(table(c).ok_or("base64: 非法字符")?),
            None => None,
        };
        let n3 = match chunk.get(3) {
            Some(&'=') => None,
            Some(&c) => Some(table(c).ok_or("base64: 非法字符")?),
            None => None,
        };
        bytes.push(((n0 << 2) | (n1 >> 4)) as u8);
        if let Some(n2) = n2 {
            bytes.push((((n1 & 0x0F) << 4) | (n2 >> 2)) as u8);
        }
        if let Some(n3) = n3 {
            bytes.push((((n2.unwrap() & 0x03) << 6) | n3) as u8);
        }
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::base64_decode;
    use super::base64_encode;

    #[test]
    fn decodes_known_vectors() {
        assert_eq!(base64_decode("").unwrap(), b"");
        assert_eq!(base64_decode("Zg==").unwrap(), b"f");
        assert_eq!(base64_decode("Zm8=").unwrap(), b"fo");
        assert_eq!(base64_decode("Zm9v").unwrap(), b"foo");
        // 容忍换行
        assert_eq!(base64_decode("Zm9v\n").unwrap(), b"foo");
    }

    #[test]
    fn decodes_what_encode_produces() {
        for input in [
            b"".as_slice(),
            b"f",
            b"fo",
            b"foo",
            b"hello world",
            b"\x00\x01\x02\xff",
        ] {
            assert_eq!(base64_decode(&base64_encode(input)).unwrap(), input);
        }
    }

    #[test]
    fn rejects_invalid_input() {
        assert!(base64_decode("Zg").is_err()); // 长度
        assert!(base64_decode("Z***").is_err()); // 非法字符
        assert!(base64_decode("Zg=Z").is_err()); // 填充位置
    }
}
