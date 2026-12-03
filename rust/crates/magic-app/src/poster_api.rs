//! 剧集墙 get_poster_wall：本地作品卡 + 按季卡聚合 + 封面批量解析 + 双层缓存。
//! 对齐 app/api.py::get_poster_wall：卡片标题 → 封面文件名一次解析，绝不逐卡重算索引。

use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;

const NOISE_WORDS: &[&str] = &[
    "字幕", "中字", "双语", "国配", "粤配", "无修", "高清", "合集",
    "下载", "预览", "未删减", "完整版", "先行", "特典",
];

pub struct PosterCtx {
    pub db_path: String,
    pub data_dir: PathBuf,
    /// 资源目录（项目根 / 安装包根），随包封面资产在 `<resource>/assets/covers`。
    pub resource_dir: PathBuf,
}

impl PosterCtx {
    pub fn new(data_dir: &PathBuf, resource_dir: &PathBuf) -> Self {
        Self {
            db_path: data_dir.join("library.db").to_string_lossy().to_string(),
            data_dir: data_dir.clone(),
            resource_dir: resource_dir.clone(),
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
    // anchor 索引整批只建一次：旧实现在循环里调 match_files，每条看过的记录
    // 都重建一次 2105 行的索引，138 条实测多花 ~10 秒（剧集墙首屏慢的主因）。
    let anchor = magic_watchlist::build_anchor_index(&media);
    let mut out = Vec::new();
    for row in rows {
        for key in ["title_cn", "title"] {
            let name = str_or(row.get(key), "");
            if name.is_empty() {
                continue;
            }
            let result = magic_watchlist::match_files_with_anchor(&name, &media, &anchor);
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

/// 本机已落库封面 + 随包资产（本机优先），对齐 covers.all_cover_entries。
fn cover_entries(ctx: &PosterCtx) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    for row in magic_db::rows(&ctx.db_path,
        "SELECT COALESCE(NULLIF(TRIM(title_cn),''), NULLIF(TRIM(title_orig),'')) AS title, \
         cover_local FROM subjects WHERE COALESCE(cover_local,'')<>'' \
         ORDER BY (source='manual') DESC, id DESC", &[]).unwrap_or_default() {
        let title = row.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let name = row.get("cover_local").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if !title.is_empty() && !name.is_empty() { entries.push((title, name)); }
    }
    // 随包资产：assets/covers/index.json（只读，绝不回写安装目录）
    let asset_dir = ctx.resource_dir.join("assets").join("covers");
    let index_path = asset_dir.join("index.json");
    if let Ok(text) = std::fs::read_to_string(&index_path) {
        if let Ok(doc) = serde_json::from_str::<Value>(&text) {
            if let Some(list) = doc.get("covers").and_then(|v| v.as_array()) {
                for item in list {
                    let name = item.get("file").and_then(|v| v.as_str()).unwrap_or("");
                    if name.is_empty() { continue; }
                    let mut names = vec![item.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string()];
                    if let Some(aliases) = item.get("aliases").and_then(|v| v.as_array()) {
                        names.extend(aliases.iter().filter_map(|v| v.as_str().map(str::to_string)));
                    }
                    for title in names.into_iter().filter(|s| !s.is_empty()) {
                        entries.push((title, name.to_string()));
                    }
                }
            }
        }
    }
    entries
}

/// 一次解析所有卡片候选标题 → {卡片标题: 封面文件名}，文件存在性只查一次。
fn resolve_covers(ctx: &PosterCtx, pairs: &[(String, Vec<String>)]) -> HashMap<String, String> {
    let entries = cover_entries(ctx);
    let index = magic_media::covers::cover_index(&entries);
    let cover_dir = ctx.data_dir.join("covers");
    let assets = ctx.resource_dir.join("assets").join("covers");
    let file_ok = |name: &str| cover_dir.join(name).is_file() || assets.join(name).is_file();
    let mut out = magic_media::covers::resolve_cover_exact(pairs, &entries, Some(&index), &file_ok);

    // 模糊兜底（对齐 app/covers.py::resolve_cover_many）：只有精确全未命中才走，
    // 避免把别的作品封面套上来。带季标题不参与模糊，防止第二季糊到第一季。
    let misses: Vec<&(String, Vec<String>)> = pairs.iter()
        .filter(|(key, _)| !out.contains_key(key)).collect();
    if misses.is_empty() { return out; }
    let fuzzy: Vec<(String, String, String, bool)> = entries.iter()
        .filter(|(_, name)| file_ok(name))
        .filter(|(title, _)| !has_season_tail(title))
        .map(|(title, name)| {
            let norm = magic_media::covers::norm_key(title);
            let base = norm_key_strip(title);
            let short = norm.chars().count() <= 2;
            (norm, base, name.clone(), short)
        })
        .filter(|(norm, _, _, _)| !norm.is_empty())
        .collect();

    for (key, candidates) in misses {
        for text in candidates {
            let a = magic_media::covers::norm_key(text);
            if a.is_empty() { continue; }
            let a_base = norm_key_strip(text);
            let a_short = a.chars().count() <= 2;
            let mut hit = String::new();
            for (norm, norm_base, name, norm_short) in &fuzzy {
                if a == *norm || (!a_base.is_empty() && a_base == *norm_base) {
                    hit = name.clone();
                    break;
                }
                // 裸子串包含只在双方都不是短标题时允许：否则 K 会命中长作品名
                if !a_short && !*norm_short && (a.contains(norm.as_str()) || norm.contains(a.as_str())) {
                    hit = name.clone();
                    break;
                }
            }
            if !hit.is_empty() { out.insert(key.clone(), hit); break; }
        }
    }
    out
}

fn has_season_tail(title: &str) -> bool {
    let t = title.to_lowercase();
    (t.contains('第') && t.contains('季')) || t.contains("season") || t.ends_with("s2")
}

fn norm_key_strip(title: &str) -> String {
    magic_media::covers::norm_key(&strip_season_suffix(title))
}

fn strip_season_suffix(title: &str) -> String {
    let t = title.trim();
    for marker in ["第", "Season", "season"] {
        if let Some(pos) = t.find(marker) {
            if pos > 0 { return t[..pos].trim().to_string(); }
        }
    }
    t.to_string()
}

pub fn get_poster_wall(ctx: &PosterCtx, args: &[Value]) -> Value {
    let opt = args.get(0).cloned().unwrap_or_else(|| json!({}));
    let keyword = str_or(opt.get("keyword"), "").to_lowercase();
    let source = str_or(opt.get("source"), "all");
    let match_state = str_or(opt.get("match_state"), "");
    let default_limit = if source == "all" || source == "watched" { 600 } else { 300 };
    let max_cards = int_or(opt.get("limit"), default_limit).clamp(1, 2000) as usize;

    let dbctx = super::service_api::DbCtx::new(&ctx.data_dir);
    let tree = super::service_api::build_series_tree_cached(&dbctx);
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
        let mut card_candidates = vec![label.clone(), display_title.clone()];
        card_candidates.extend(cover_titles.iter().cloned());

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
            // 季卡自己的标题带季标记，必须排在候选最前，才能命中单独设过的季封面
            let season_title = format!("{label} · {s_label}");
            let mut season_candidates = vec![season_title.clone(), label.clone()];
            season_candidates.extend(cover_titles.iter().cloned());
            season_cards.push(json!({
                "title": season_title,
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
                "_cover_titles": season_candidates,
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
            "_cover_titles": card_candidates,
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
    let total = cards.len();
    let season_total = season_cards.len();
    cards.truncate(max_cards);
    season_cards.truncate(max_cards);
    let shown = cards.len();

    // 一次解析全部卡片的封面：索引与「文件存在」检查都只做一次。
    let mut pairs: Vec<(String, Vec<String>)> = Vec::new();
    for card in cards.iter().chain(season_cards.iter()) {
        let title = str_or(card.get("title"), "");
        if title.is_empty() { continue; }
        let mut candidates = vec![title.clone()];
        if let Some(w) = card.get("work_title").and_then(|v| v.as_str()) {
            if !w.is_empty() { candidates.push(w.to_string()); }
        }
        if let Some(k) = card.get("search_keyword").and_then(|v| v.as_str()) {
            if !k.is_empty() { candidates.push(k.to_string()); }
        }
        if let Some(arr) = card.get("_cover_titles").and_then(|v| v.as_array()) {
            candidates.extend(arr.iter().filter_map(|v| v.as_str().map(str::to_string)));
        }
        // 展示名被清洗后（如 "AURA -Maryuiniko..." → "AURA"）可能不再命中封面索引；
        // 把原候选也作为独立 key 解析，下面再把命中结果映射回展示名。
        let mut seen = vec![title.clone()];
        for candidate in candidates.iter().cloned() {
            if candidate.is_empty() || seen.contains(&candidate) { continue; }
            pairs.push((candidate.clone(), vec![candidate.clone()]));
            seen.push(candidate);
        }
        pairs.push((title, candidates));
    }
    let mut resolved = resolve_covers(ctx, &pairs);
    // 原候选命中后回填到清洗后的展示名，前端仍只需按 card.title 查封面。
    for card in cards.iter().chain(season_cards.iter()) {
        let title = str_or(card.get("title"), "");
        if title.is_empty() || resolved.contains_key(&title) { continue; }
        let found = card.get("_cover_titles").and_then(|v| v.as_array())
            .and_then(|arr| arr.iter().filter_map(|v| v.as_str())
                .find_map(|c| resolved.get(c).cloned()));
        if let Some(file) = found { resolved.insert(title, file); }
    }
    let display_titles: Vec<String> = cards.iter().chain(season_cards.iter())
        .map(|c| str_or(c.get("title"), "")).filter(|t| !t.is_empty()).collect();
    resolved.retain(|k, _| display_titles.iter().any(|t| t == k));
    let covers_value: serde_json::Map<String, Value> = resolved.into_iter()
        .map(|(k, v)| (k, Value::String(v))).collect();

    // with_cover / no_cover 过滤必须在封面解析之后做（对齐 Python）
    if match_state == "with_cover" || match_state == "no_cover" {
        let wanted = match_state == "with_cover";
        cards.retain(|c| covers_value.contains_key(&str_or(c.get("title"), "")) == wanted);
        season_cards.retain(|c| covers_value.contains_key(&str_or(c.get("title"), "")) == wanted);
    }
    // 内部候选字段不对外暴露
    for card in cards.iter_mut().chain(season_cards.iter_mut()) {
        if let Some(obj) = card.as_object_mut() { obj.remove("_cover_titles"); }
    }
    let cached = covers_value.len();

    json!({
        "ok": true,
        "cards": cards,
        "total": total,
        "shown": shown,
        "season_cards": season_cards,
        "season_total": season_total,
        "covers": Value::Object(covers_value),
        "cover_status": {
            "running": false, "total": 0, "done": 0, "ok": 0, "failed": 0,
            "current": "", "last_query": "", "last_hit": "", "recent_failures": [],
            "source_hits": {}, "started_at": "", "finished_at": "", "error": "",
            "cancel": false, "cached": cached,
        },
    })
}

pub fn dispatch(ctx: &PosterCtx, name: &str, args: &[Value]) -> Option<(bool, Value)> {
    match name {
        "get_poster_wall" => {
            // 按「视图选项 + 数据指纹」缓存 20 秒：守护每 3 秒写播放进度不会击穿缓存，
            // 而导入 / 改名 / 增删文件 / 看过的列表变化会立刻换指纹失效。
            let opt = args.first().cloned().unwrap_or(Value::Null);
            let opt_json = serde_json::to_string(&opt).unwrap_or_default();
            let fp = super::wall_cache::fingerprint(&ctx.db_path);
            let key = format!("wall|{}|{}", opt_json, fp);
            if let Some(cached) = super::wall_cache::get("wall", &fp, &key) {
                return Some((true, cached));
            }
            let v = get_poster_wall(ctx, args);
            let ok = v["ok"].as_bool().unwrap_or(true);
            super::wall_cache::put(&key, &fp, "wall", &v);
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
