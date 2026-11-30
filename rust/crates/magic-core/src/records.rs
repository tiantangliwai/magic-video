//! 逐条复刻 importer 的记录结构、parse_line / parse_text / group_watched。
use serde::Serialize;
use std::collections::HashSet;

use crate::importer::{
    book_extract_re, clean_line, clean_watched_title, episode_re, junk_title_re, leading_season_re,
    looks_like_season_only, movie_note, noise_sentence_re, normalize_title, range_re, season_tokens,
    year_re,
};
use crate::util::{py_int, py_isdigit, py_splitlines, py_len};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Record {
    pub raw_text: String,
    pub title: String,
    pub title_cn: String,
    pub match_by: String,
    pub cn_edited: bool,
    pub season_no: Option<i64>,
    pub episode_from: Option<i64>,
    pub episode_to: Option<i64>,
    pub seasons: Vec<i64>,
    pub note: String,
}

/// 复刻 importer._make_record。
pub fn make_record(
    raw: &str, title: &str, season: Option<i64>, ep_from: Option<i64>, ep_to: Option<i64>,
) -> Record {
    let title = normalize_title(Some(title));
    let (ep_from, ep_to) = match (ep_from, ep_to) {
        (Some(a), Some(b)) if a != 0 && b != 0 && b < a => (Some(b), Some(a)),
        (a, b) => (a, b),
    };
    let seasons = if let Some(s) = season { if s != 0 { vec![s] } else { vec![] } } else { vec![] };
    Record {
        raw_text: raw.to_string(),
        title: title.clone(),
        title_cn: title,
        match_by: "none".into(),
        cn_edited: false,
        season_no: season,
        episode_from: ep_from,
        episode_to: ep_to,
        seasons,
        note: String::new(),
    }
}

/// 复刻 importer._key。
fn key_of(rec: &Record) -> (String, i64, i64, i64) {
    (
        rec.title.to_lowercase(),
        rec.season_no.unwrap_or(0),
        rec.episode_from.unwrap_or(0),
        rec.episode_to.unwrap_or(0),
    )
}

/// 简单 CSV 行解析：支持引号包裹与双写引号转义（Python csv.reader 核心行为）。
fn parse_csv_line(raw: &str, delimiter: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cur.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                cur.push(c);
            }
        } else if c == '"' {
            in_quotes = true;
        } else if c == delimiter {
            parts.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    parts.push(cur.trim().to_string());
    parts
}

/// 复刻 importer.parse_line。
pub fn parse_line(line: Option<&str>) -> Option<Record> {
    let raw = line.unwrap_or("").trim();
    if raw.is_empty() || raw.starts_with('#') || raw.starts_with("//") {
        return None;
    }
    if noise_sentence_re().is_match(raw).unwrap_or(false) && !raw.chars().any(|c| c.is_ascii_alphabetic()) {
        return None;
    }

    // CSV 分支
    if raw.contains(',') || raw.contains('\t') {
        let delim = if raw.contains('\t') { '\t' } else { ',' };
        let parts = parse_csv_line(raw, delim);
        let numeric_tail = parts.len() >= 2
            && !parts[0].is_empty()
            && parts[1..].iter().any(|p| py_isdigit(p))
            && parts[1..].iter().all(|p| p.is_empty() || py_isdigit(p));
        if numeric_tail {
            let nums: Vec<i64> = parts[1..].iter()
                .filter(|p| py_isdigit(p))
                .filter_map(|p| py_int(p))
                .collect();
            let (season, ep_from, ep_to) = if nums.len() >= 3 {
                (Some(nums[0]), Some(nums[1]), Some(nums[2]))
            } else if nums.len() == 2 {
                (None, Some(nums[0]), Some(nums[1]))
            } else if nums.len() == 1 {
                (Some(nums[0]), None, None)
            } else {
                (None, None, None)
            };
            return Some(make_record(raw, &clean_line(Some(&parts[0])), season, ep_from, ep_to));
        }
    }

    let cleaned = clean_line(Some(raw));
    let (seasons, mut remainder) = season_tokens(&cleaned);

    if let Some(m) = leading_season_re().captures(&remainder).ok().flatten() {
        let tail = &remainder[m.get(0).unwrap().end()..];
        if py_len(tail.trim()) > 1 {
            remainder = tail.trim().to_string();
        }
    }

    if let Some(m) = year_re().captures(&remainder).ok().flatten() {
        let start = m.get(0).unwrap().start();
        let end = m.get(0).unwrap().end();
        remainder = format!("{} {}", &remainder[..start], &remainder[end..]);
    }

    let (mut ep_from, mut ep_to) = (None, None);
    if let Some(m) = range_re().captures(&remainder).ok().flatten() {
        ep_from = py_int(m.get(1).unwrap().as_str());
        ep_to = py_int(m.get(2).unwrap().as_str());
        let start = m.get(0).unwrap().start();
        let end = m.get(0).unwrap().end();
        remainder = format!("{} {}", &remainder[..start], &remainder[end..]);
    } else if let Some(m) = episode_re().captures(&remainder).ok().flatten() {
        ep_from = py_int(m.get(1).unwrap().as_str());
        ep_to = ep_from;
        let start = m.get(0).unwrap().start();
        let end = m.get(0).unwrap().end();
        remainder = format!("{} {}", &remainder[..start], &remainder[end..]);
    }

    let title = normalize_title(Some(&remainder));
    if title.is_empty() { return None; }
    let mut rec = make_record(raw, &title, seasons.first().copied(), ep_from, ep_to);
    rec.seasons = seasons;
    Some(rec)
}

/// 复刻 importer.parse_text。
pub fn parse_text(text: Option<&str>) -> Vec<Record> {
    let mut results: Vec<Record> = Vec::new();
    let mut seen: HashSet<(String, i64, i64, i64, String)> = HashSet::new();
    let mut last_title = String::new();

    for raw_line in py_splitlines(text.unwrap_or("")) {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") { continue; }
        if noise_sentence_re().is_match(line).unwrap_or(false) { continue; }

        let cleaned = clean_line(Some(line));
        let (seasons, _) = season_tokens(&cleaned);
        let is_continuation = looks_like_season_only(&cleaned);

        let to_add: Vec<Record> = if is_continuation && !last_title.is_empty() {
            let base_title = last_title.clone();
            let note = if seasons.is_empty() { movie_note(&cleaned) } else { String::new() };
            let season_values: Vec<Option<i64>> = if seasons.is_empty() {
                vec![None]
            } else {
                seasons.iter().map(|s| Some(*s)).collect()
            };
            season_values.iter().map(|season| {
                let mut rec = make_record(line, &base_title, *season, None, None);
                rec.note = note.clone();
                rec
            }).collect()
        } else {
            let mut record = parse_line(Some(line));
            if record.is_none() && is_continuation && last_title.is_empty() {
                if let Some(m) = book_extract_re().captures(line).ok().flatten() {
                    let book = m.get(1).unwrap().as_str();
                    let fallback = clean_watched_title(Some(book));
                    if !fallback.is_empty() && !junk_title_re().is_match(&fallback).unwrap_or(false) {
                        let after = &line[m.get(0).unwrap().end()..];
                        let ep = episode_re().captures(after).ok().flatten()
                            .and_then(|c| c.get(1).map(|m| m.as_str()))
                            .and_then(py_int);
                        let mut rec = make_record(
                            line, &fallback, seasons.first().copied(), ep, ep,
                        );
                        rec.seasons = seasons.clone();
                        record = Some(rec);
                    }
                }
            }
            let record = match record { Some(r) => r, None => continue };
            let base_title = record.title.clone();
            let season_values: Vec<Option<i64>> = if record.seasons.is_empty() {
                vec![None]
            } else {
                record.seasons.iter().map(|s| Some(*s)).collect()
            };
            if !is_continuation { last_title = base_title; }
            season_values.iter().map(|season| {
                let mut rec = record.clone();
                rec.season_no = *season;
                rec.seasons = if let Some(s) = season { vec![*s] } else { vec![] };
                rec
            }).collect()
        };

        for rec in to_add {
            let k = (key_of(&rec).0, key_of(&rec).1, key_of(&rec).2, key_of(&rec).3,
                     rec.note.clone());
            if seen.contains(&k) { continue; }
            seen.insert(k);
            results.push(rec);
        }
    }
    results
}
