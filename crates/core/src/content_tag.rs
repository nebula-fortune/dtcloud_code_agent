//! 内容标签（hashline-lite）：read 输出的轻量指纹。
//!
//! omp 的 hashline 用 4-hex 快照标签拦截「基于过期读缓存的编辑」。
//! 这里取最小增量：FNV-1a 32-bit over (路径 + 规范化行流)，编码为 4-hex。
//! 两侧（read 输出 / edit 校验）通过同一个 TagBuilder 保证同源：
//! 行按 str::lines 语义规范化（剥行尾换行与 CR），每行后混入一个 \n。
//! 不是加密哈希——只用于陈旧检测（文件变了 → 标签几乎必变）。

/// 增量标签构建器：read_file 流式扫描时逐行喂入，与整文件计算等价。
pub struct TagBuilder {
    h: u32,
}

impl TagBuilder {
    /// 以文件路径为域分隔（同内容不同路径 → 不同标签）。
    #[must_use]
    pub fn new(path: &str) -> Self {
        let mut h = 0x811c_9dc5_u32;
        for b in path.as_bytes() {
            h ^= u32::from(*b);
            h = h.wrapping_mul(0x0100_0193);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x0100_0193);
        Self { h }
    }

    /// 喂入一行（已按 str::lines 语义剥掉行尾符）。
    pub fn push_line(&mut self, line: &str) {
        for b in line.as_bytes() {
            self.h ^= u32::from(*b);
            self.h = self.h.wrapping_mul(0x0100_0193);
        }
        self.h ^= u32::from(b'\n');
        self.h = self.h.wrapping_mul(0x0100_0193);
    }

    /// 完成：4-hex 标签值。
    #[must_use]
    pub fn finish(&self) -> u32 {
        self.h & 0xffff
    }
}

/// 整文件内容标签（edit 侧校验用，与 read 侧 TagBuilder 流式结果等价）。
#[must_use]
pub fn content_tag(path: &str, content: &str) -> u32 {
    let mut b = TagBuilder::new(path);
    for line in content.lines() {
        b.push_line(line);
    }
    b.finish()
}

/// 磁盘文件当前标签。
#[must_use]
pub fn file_tag(path: &str, disk_content: &str) -> u32 {
    content_tag(path, disk_content)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_changes_when_content_changes() {
        let a = content_tag("a.rs", "fn main() {}");
        let b = content_tag("a.rs", "fn main() { println!(); }");
        assert_ne!(a, b, "内容变化标签必须变化");
    }

    #[test]
    fn tag_changes_when_path_changes() {
        let a = content_tag("a.rs", "same");
        let b = content_tag("b.rs", "same");
        assert_ne!(a, b, "路径参与标签，跨文件不可混用");
    }

    #[test]
    fn builder_equals_whole_file_hash() {
        // read 侧流式喂行 == edit 侧整文件计算（同源保证）。
        let whole = content_tag("x.txt", "alpha\nbeta\ngamma");
        let mut b = TagBuilder::new("x.txt");
        for line in ["alpha", "beta", "gamma"] {
            b.push_line(line);
        }
        assert_eq!(b.finish(), whole);
    }

    #[test]
    fn crlf_and_lf_files_hash_identically() {
        // 行规范化：CRLF 与 LF 文本同标签（剥离 CR 一致）。
        let lf = content_tag("c.txt", "a\nb\n");
        let crlf = content_tag("c.txt", "a\r\nb\r\n");
        assert_eq!(lf, crlf);
    }

    #[test]
    fn tag_fits_4_hex() {
        let t = content_tag("任意", "内容");
        assert!(t <= 0xffff);
    }
}
