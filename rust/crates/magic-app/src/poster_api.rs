//! 剧集墙 get_poster_wall（任务 57 续，Step 2）：本地作品卡 + 按季卡聚合。
//! 封面解析 / watched-only 合成卡 / 双层缓存留后续步骤，先返回空 covers 与默认 cover_status。

use serde_json::{json, Value};
use std::path::PathBuf;

const NOISE_WORDS: &[&str] = &[
    "字幕", "中字", "双语", "国配", "粤配", "无修", "高清", "合集",
    "下载", "预览", "未删减", "完整版", "先行", "特典",
];

pub struct PosterCtx {
    pub db_path: String,
    pub data_dir: PathBuf,
}

impl PosterCtx {
    pub fn new(data_dir: &PathBuf) -> Self {
        Self {
            db_path: data_dir.join("library.db").to_string_lossy().to_string(),
            data_dir: data_dir.clone(),
        }
    }
}

fn int_or(v: Option<&Value>, default: i64) -> i64 {
    match v {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)).unwrap_or(default),
        _ => default,
    }
}

fn str_or(v: Option<&Value>, default: &str) -> String {
    v.and_then(|x| x.as_str()).unwrap_or(default).to_string()
}

fn has_cjk2(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    chars.windows(2).any(|w| w.iter().all(|c| ('\u{4e00}'..='\u{9fff}').contains(c)))
}

/// `_card_clean_keyword`：含 2+ 连续中文且不含噪声词。
fn clean_keyword(raw: &str) -> String {
    let text = raw.trim();
    if text.is_empty() || NOISE_WORDS.iter().any(|w| text.contains(w)) {
        return String::new();
    }
    let variants = magic_text::query_variants(text, 1);
    let value = variants.first().map(String::as_str).unwrap_or(text);
    if has_cjk2(value) { value.to_string() } else { String::new() }
}

/// 从标题里提取 `[中文]` / `【中文】` / `《中文》` / `(中文)` 等括号内容。
fn bracket_titles(text: &str) -> Vec<String> {
    let pairs = [('[', ']'), ('【', '】'), ('《', '》'), ('（', '）'), ('(', ')')];
    let mut out = Vec::new();
    for (open, close) in pairs {
        let mut rest = text;
        while let Some(start) = rest.find(open) {
            let after = &rest[start + open.len_utf8()..];
            if let Some(end) = after.find(close) {
                let candidate = after[..end].trim();
                let count = candidate.chars().count();
                if (2..=24).contains(&count) && !candidate.is_empty() {
                    out.push(candidate.to_string());
                }
                rest = &after[end + close.len_utf8()..];
            } else {
                break;
            }
        }
    }
    out
}

fn collect_files(node: &Value, out: &mut Vec<Value>) {
    if let Some(files) = node.get("files").and_then(|v| v.as_array()) {
        out.extend(files.iter().cloned());
    }
    if let Some(children) = node.get("children").and_then(|v| v.as_array()) {
        for child in children {
            collect_files(child, out);
        }
    }
}

fn group_cover_titles(group: &Value) -> Vec<String> {
    let mut files = Vec::new();
    collect_files(group, &mut files);
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for file in files {
        for key in ["title_cn", "title_guess"] {
            let value = str_or(file.get(key), "").trim().to_string();
            if value.is_empty() || seen.contains(&value) {
                continue;
            }
            seen.insert(value.clone());
            out.push(value);
            if out.len() >= 12 {
                return out;
            }
        }
    }
    out
}

fn card_search_keyword(group: &Value, cover_titles: &[String]) -> String {
    let label = str_or(group.get("label"), "").trim().to_string();
    let mut bracket = Vec::new();
    let mut files = Vec::new();
    collect_files(group, &mut files);
    for file in &files {
        for key in ["filename", "title_raw"] {
            bracket.extend(bracket_titles(&str_or(file.get(key), "")));
        }
    }
    for candidate in std::iter::once(&label)
        .chain(cover_titles.iter())
        .chain(bracket.iter())
    {
        let cleaned = clean_keyword(candidate);
        if !cleaned.is_empty() {
            return cleaned;
        }
    }
    // 纯英文脏分组名：退到 label（简化：不做 latin fallback 统计）
    let variants = magic_text::query_variants(&label, 1);
    variants.first().cloned().unwrap_or(label)
}

fn watch_state(all_done: bool, watched: i64, playing: i64, listed: bool) -> &'static str {
    if all_done { "done" }
    else if watched > 0 { "partial" }
    else if playing > 0 { "watching" }
    else if listed { "listed" }
    else { "none" }
}

fn group_file_ids(group: &Value) -> Vec<i64> {
    let mut files = Vec::new();
    collect_files(group, &mut files);
    files.iter().map(|f| int_or(f.get("id"), 0)).collect()
}

/// `_watched_list_matches` 的简化版：按标题归一匹配 watched_list → 文件 id 集合。
fn watched_matches(ctx: &PosterCtx) -> Vec<(Vec<i64>, String)> {
    let rows = magic_db::rows(&ctx.db_path, "SELECT title, title_cn FROM watched_list", &[])
        .unwrap_or_default();
    let empty = std::collections::HashMap::new();
    let state = magic_blacklist::build_state(
        &magic_db::get_setting(&ctx.db_path, "video_blacklist", None, &empty).ok().flatten().unwrap_or_default(),
        &magic_db::get_setting(&ctx.db_path, "video_blacklist_paths", None, &empty).ok().flatten().unwrap_or_default(),
        &magic_db::get_setting(&ctx.db_path, "blacklist_enabled", None, &empty).ok().flatten().unwrap_or_default(),
    );
    let media = magic_watchlist::media_haystacks(&ctx.db_path, &state, &empty).unwrap_or_default();
    let mut out = Vec::new();
    for row in rows {
        for key in ["title_cn", "title"] {
            let name = str_or(row.get(key), "");
            if name.is_empty() {
                continue;
            }
            let result = magic_watchlist::match_files(&name, &media);
            let ids: Vec<i64> = result.shown.iter().map(|f| int_or(f.get("id"), 0)).collect();
            if !ids.is_empty() {
                out.push((ids, name));
                break;
            }
        }
    }
    out
}

fn title_contains(names: &[String], candidate: &str) -> bool {
    let norm = |s: &str| -> String {
        s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase()
    };
    let c = norm(candidate);
    if c.is_empty() {
        return false;
    }
    names.iter().any(|n| {
        let x = norm(n);
        x == c || (x.chars().count() >= 4 && c.chars().count() >= 4 && (x.contains(&c) || c.contains(&x)))
    })
}

fn listed_in_watched_list(group: &Value, cover_titles: &[String], matches: &[(Vec<i64>, String)]) -> bool {
    if matches.is_empty() {
        return false;
    }
    let ids: std::collections::HashSet<i64> = group_file_ids(group).into_iter().collect();
    if ids.is_empty() {
        return false;
    }
    let mut names = vec![str_or(group.get("label"), "")];
    names.extend(cover_titles.iter().cloned());
    matches.iter().any(|(matched, name)| {
        matched.iter().any(|id| ids.contains(id)) && title_contains(&names, name)
    })
}

pub fn get_poster_wall(ctx: &PosterCtx, args: &[Value]) -> Value {
    let opt = args.get(0).cloned().unwrap_or_else(|| json!({}));
    let keyword = str_or(opt.get("keyword"), "").to_lowercase();
    let source = str_or(opt.get("source"), "all");
    let match_state = str_or(opt.get("match_state"), "");
    let default_limit = if source == "all" || source == "watched" { 600 } else { 300 };
    let max_cards = int_or(opt.get("limit"), default_limit).clamp(1, 2000) as usize;

    let dbctx = super::service_api::DbCtx::new(&ctx.data_dir);
    let tree = super::service_api::build_series_tree(&dbctx);
    let groups = tree.get("groups").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let matches = watched_matches(ctx);
    let mut cards = Vec::new();
    let mut season_cards = Vec::new();

    for group in &groups {
        let child_nodes = group.get("children").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let seasons: Vec<String> = child_nodes
            .iter()
            .map(|c| str_or(c.get("label"), ""))
            .collect();
        let cover_titles = group_cover_titles(group);
        let label = str_or(group.get("label"), "");
        // 卡片标题中文兜底：label 无中文而 keyword 有中文时替换
        let keyword_for_card = card_search_keyword(group, &cover_titles);
        let display_title = if !has_cjk2(&label) && has_cjk2(&keyword_for_card) {
            keyword_for_card.clone()
        } else {
            label.clone()
        };
        let watched_count = int_or(group.get("watched_count"), 0);
        let playing_count = int_or(group.get("playing_count"), 0);
        let all_done = group.get("all_done").and_then(|v| v.as_bool()).unwrap_or(false);
        let listed = listed_in_watched_list(group, &cover_titles, &matches);

        // 季卡
        for node in &child_nodes {
            let s_files = int_or(node.get("file_count"), 0);
            if s_files == 0 {
                continue;
            }
            let s_watched = int_or(node.get("watched_count"), 0);
            let s_playing = int_or(node.get("playing_count"), 0);
            let s_done = s_watched == s_files;
            let s_label = str_or(node.get("label"), "");
            let s_removable: i64 = node.get("files").and_then(|v| v.as_array())
                .map(|files| files.iter().filter(|f| {
                    int_or(f.get("completed"), 0) == 1 && f.get("deleted_at").and_then(|v| v.as_str()).unwrap_or("").is_empty()
                }).count() as i64)
                .unwrap_or(0);
            season_cards.push(json!({
                "title": format!("{label} · {s_label}"),
                "work_title": label,
                "search_keyword": keyword_for_card,
                "file_count": s_files,
                "watched_count": s_watched,
                "playing_count": s_playing,
                "next_file_id": node.get("next_file_id").cloned().unwrap_or(Value::Null),
                "season_no": int_or(node.get("season_no"), 0),
                "season_count": seasons.len(),
                "seasons": &seasons[..seasons.len().min(12)],
                "sub": str_or(node.get("sub"), ""),
                "group_id": str_or(node.get("id"), ""),
                "work_key": str_or(group.get("id"), ""),
                "all_done": s_done,
                "watch_state": watch_state(s_done, s_watched, s_playing, listed),
                "watched_listed": listed,
                "removable_count": s_removable,
            }));
        }

        cards.push(json!({
            "title": display_title,
            "search_keyword": keyword_for_card,
            "file_count": int_or(group.get("file_count"), 0),
            "watched_count": watched_count,
            "playing_count": playing_count,
            "next_file_id": group.get("next_file_id").cloned().unwrap_or(Value::Null),
            "season_count": seasons.len(),
            "seasons": &seasons[..seasons.len().min(12)],
            "sub": str_or(group.get("sub"), ""),
            "group_id": str_or(group.get("id"), ""),
            "work_key": str_or(group.get("id"), ""),
            "all_done": all_done,
            "watch_state": watch_state(all_done, watched_count, playing_count, listed),
            "watched_listed": listed,
            "removable_count": int_or(group.get("removable_count"), 0),
        }));
    }

    if source == "watched" {
        cards.clear();
        season_cards.clear();
    }
    if !keyword.is_empty() {
        cards.retain(|c| str_or(c.get("title"), "").to_lowercase().contains(&keyword));
        season_cards.retain(|c| str_or(c.get("title"), "").to_lowercase().contains(&keyword));
    }
    let _ = match_state; // with_cover/no_cover 过滤依赖封面解析，Step 4 补
    let total = cards.len();
    let season_total = season_cards.len();
    cards.truncate(max_cards);
    season_cards.truncate(max_cards);
    let shown = cards.len();

    json!({
        "ok": true,
        "cards": cards,
        "total": total,
        "shown": shown,
        "season_cards": season_cards,
        "season_total": season_total,
        "covers": {},
        "cover_status": {
            "running": false, "total": 0, "done": 0, "ok": 0, "failed": 0,
            "current": "", "last_query": "", "last_hit": "", "recent_failures": [],
            "source_hits": {}, "started_at": "", "finished_at": "", "error": "",
            "cancel": false, "cached": 0,
        },
    })
}

pub fn dispatch(ctx: &PosterCtx, name: &str, args: &[Value]) -> Option<(bool, Value)> {
    match name {
        "get_poster_wall" => {
            let v = get_poster_wall(ctx, args);
            let ok = v["ok"].as_bool().unwrap_or(true);
            Some((ok, v))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyword_extraction() {
        assert_eq!(clean_keyword("葬送的芙莉莲"), "葬送的芙莉莲");
        assert!(clean_keyword("高清合集").is_empty());
        assert_eq!(bracket_titles("[葬送的芙莉莲] 01"), vec!["葬送的芙莉莲"]);
    }

    #[test]
    fn watch_state_priority() {
        assert_eq!(watch_state(true, 0, 0, false), "done");
        assert_eq!(watch_state(false, 1, 1, true), "partial");
        assert_eq!(watch_state(false, 0, 1, true), "watching");
        assert_eq!(watch_state(false, 0, 0, true), "listed");
        assert_eq!(watch_state(false, 0, 0, false), "none");
    }
}
