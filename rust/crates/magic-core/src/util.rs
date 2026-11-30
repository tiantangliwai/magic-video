//! Python 语义兼容工具：magic-core 各模块共用。
//! 迁移铁律：逐条复刻 Python 行为，不用 Rust 的"更合理"实现。

use unicode_normalization::UnicodeNormalization;

/// Python `unicodedata.normalize("NFKC", s)`。
pub fn nfkc(s: &str) -> String {
    s.nfkc().collect()
}

/// Python `str.strip(chars)`：chars 是**字符集**，任意字符命中即从两端剥。
pub fn strip_chars<'a>(s: &'a str, chars: &str) -> &'a str {
    s.trim_matches(|c| chars.contains(c))
}

/// Python `int()` 的容错版：去首尾空白、接受 +/-、接受 Unicode 十进制数字。
/// 失败返回 None。正则 \d 捕获的全角数字（"１２"）在 Python int() 里合法。
pub fn py_int(s: &str) -> Option<i64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    // Python int() 接受 Unicode 十进制数字（全角"１２"、阿拉伯"١٢"等）。
    // Rust char::to_digit 只认 ASCII，先用 NFKC 把全角归一化成半角。
    let normalized = nfkc(t);
    let (neg, digits) = if let Some(rest) = normalized.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = normalized.strip_prefix('+') {
        (false, rest)
    } else {
        (false, normalized.as_str())
    };
    if digits.is_empty() {
        return None;
    }
    let mut value: i64 = 0;
    for c in digits.chars() {
        let d = c.to_digit(10)? as i64;
        value = value.checked_mul(10)?.checked_add(d)?;
    }
    Some(if neg { -value } else { value })
}

/// Python `str.isdigit()`：全为数字字符（含 Unicode 数字），且非空。
pub fn py_isdigit(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_numeric())
}

/// Python `str.splitlines()`：比 Rust `str::lines()` 多切 \r \v \f \x1c-\x1e \x85 \u2028 \u2029。
/// 保留 Python 语义：行尾不含分隔符，连续分隔符产生空行。
pub fn py_splitlines(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        let is_break = matches!(c, '\n' | '\r' | '\u{0b}' | '\u{0c}' | '\u{1c}' | '\u{1d}'
            | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}');
        if !is_break {
            cur.push(c);
            continue;
        }
        // \r\n 算一个分隔符
        if c == '\r' && chars.peek() == Some(&'\n') {
            chars.next();
        }
        out.push(std::mem::take(&mut cur));
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Python `len(s)`：Unicode 码点数，不是字节。
pub fn py_len(s: &str) -> usize {
    s.chars().count()
}

/// Python `OrderedDict.fromkeys`：按首次出现顺序去重。
pub fn dedup_ordered<T: Eq + std::hash::Hash + Clone>(items: impl IntoIterator<Item = T>) -> Vec<T> {
    use std::collections::HashSet;
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for x in items {
        if seen.insert(x.clone()) {
            out.push(x);
        }
    }
    out
}

/// Python `max(seq, key=len)`：并列时取**首个**（Rust max_by_key 取末个，必须手写）。
pub fn max_by_len_first(items: impl IntoIterator<Item = String>) -> Option<String> {
    let mut best: Option<String> = None;
    let mut best_len = 0usize;
    for s in items {
        let n = py_len(&s);
        if best.is_none() || n > best_len {
            best_len = n;
            best = Some(s);
        }
    }
    best
}

/// Python `Path(filename).stem`：取最后一段路径、去最后一个后缀。
/// 前置点文件（".mkv"）无后缀。Windows 下 / 和 \ 都是分隔符。
pub fn path_stem(filename: &str) -> String {
    let name = filename.rsplit(|c| c == '/' || c == '\\').next().unwrap_or(filename);
    if let Some(pos) = name.rfind('.') {
        if pos > 0 {
            return name[..pos].to_string();
        }
    }
    name.to_string()
}

/// Python re 的 `\s+` → 单个空格（简化版：用 char::is_whitespace，覆盖 Python 主要空白）。
pub fn collapse_ws(s: &str) -> String {
    let mut out = String::new();
    let mut in_ws = false;
    for c in s.chars() {
        if c.is_whitespace() {
            if !in_ws {
                out.push(' ');
                in_ws = true;
            }
        } else {
            out.push(c);
            in_ws = false;
        }
    }
    out
}
