//! library_tree 的树构建主逻辑：series_tree / directory_tree / build_tree。
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::model::{py_or_empty, py_or_zero, py_truthy, Directory, Node, Row};
use crate::text::{
    clean_cn_key, episode_of, folder_label, is_generic_folder, norm_title, path_parts, season_of,
    strip_release_noise,
};

fn roots(dirs: &[Directory]) -> Vec<(String, Vec<String>, String)> {
    let mut out: Vec<(String, Vec<String>, String)> = dirs.iter().map(|d| {
        let parts: Vec<String> = path_parts(Some(&d.path)).iter().map(|p| p.to_lowercase()).collect();
        (d.path.clone(), parts, d.id.clone())
    }).collect();
    out.sort_by(|a, b| b.1.len().cmp(&a.1.len())); // 稳定排序：段数多优先
    out
}

fn relative_parts(path: &str, roots: &[(String, Vec<String>, String)]) -> Vec<String> {
    let parts = path_parts(Some(path));
    for (_, root_parts, _) in roots {
        if parts.len() >= root_parts.len() {
            let head: Vec<String> = parts[..root_parts.len()].iter().map(|p| p.to_lowercase()).collect();
            if head == *root_parts {
                return parts[root_parts.len()..].to_vec();
            }
        }
    }
    parts
}

fn folder_key_of(row: &Row, roots: &[(String, Vec<String>, String)]) -> (String, String) {
    let path = row.path_str();
    let all = relative_parts(&path, roots);
    let parent = if all.is_empty() { Vec::new() } else { all[..all.len()-1].to_vec() };
    for part in parent.iter().rev() {
        if is_generic_folder(Some(part)) { continue; }
        let (key, label) = folder_label(Some(part));
        if !key.is_empty() { return (key, label); }
    }
    (String::new(), String::new())
}

fn enrich(row: &Row) -> Row {
    let mut item = row.clone();
    item.tree_season = season_of(row);
    item.tree_episode = episode_of(row);
    item
}

fn int_or(v: &Value, default: i64) -> i64 {
    match v {
        Value::Null => default,
        Value::Bool(b) => if *b { 1 } else { 0 },
        Value::Number(n) => n.as_i64().unwrap_or(default),
        Value::String(s) => magic_core::util::py_int(s.trim()).unwrap_or(default),
        _ => default,
    }
}

fn int_id(v: &Value) -> Value {
    match v {
        Value::Null => Value::Null,
        Value::Bool(b) => json!(if *b { 1 } else { 0 }),
        Value::Number(_) => v.clone(),
        Value::String(s) => json!(magic_core::util::py_int(s.trim()).unwrap_or(0)),
        _ => json!(0),
    }
}

fn completed(item: &Row) -> bool { int_or(&item.completed, 0) == 1 }
fn playing(item: &Row) -> bool {
    !completed(item) && int_or(&item.position_ms, 0) > 0
}

pub fn file_order(item: &Row) -> (i64, i64, i64, String, i64) {
    let season = item.tree_season.unwrap_or(0);
    let ep = item.tree_episode;
    (
        if season != 0 { season } else { 999 },
        if ep.is_none() { 1 } else { 0 },
        ep.unwrap_or(0),
        item.filename_str().to_lowercase(),
        int_or(&item.id, 0),
    )
}

fn sort_files(files: &mut Vec<Row>) {
    files.sort_by(|a, b| file_order(a).cmp(&file_order(b))); // 稳定排序
}

fn next_file_id(files: &[Row]) -> Value {
    if files.is_empty() { return Value::Null; }
    let in_progress: Vec<&Row> = files.iter().filter(|f| playing(f)).collect();
    if !in_progress.is_empty() {
        let mut best = in_progress[0];
        for f in in_progress.iter().skip(1) {
            // Python max 平局取首个 → 严格大于才替换
            if f.last_played_at_str() > best.last_played_at_str() { best = f; }
        }
        return best.id.clone();
    }
    let unwatched: Vec<&Row> = files.iter().filter(|f| !completed(f)).collect();
    if !unwatched.is_empty() { unwatched[0].id.clone() } else { files[0].id.clone() }
}

fn version_entry(item: &Row) -> Value {
    json!({
        "file_id": item.id,
        "filename": py_or_empty(&item.filename),
        "path": py_or_empty(&item.path),
        "size": item.size,
        "completed": int_or(&item.completed, 0),
        "percent": py_or_zero(&item.percent),
    })
}

fn version_rank(item: &Row) -> (i64, i64, i64, i64) {
    (
        if int_or(&item.completed, 0) == 1 { 0 } else { 1 },
        if int_or(&item.position_ms, 0) > 0 { 0 } else { 1 },
        -int_or(&item.size, 0),
        int_or(&item.id, 0),
    )
}

/// 版本合并：返回按首次出现顺序排列的行。
/// Python 用对象身份替换锚点；这里用「bucket 首项 = 锚点位置」保证等价。
fn collapse_versions(items: Vec<Row>) -> Vec<Row> {
    // 先分组：key -> (首次出现位置, 该组所有行)；无集号的行各自独立
    let mut buckets: HashMap<(i64, i64), (usize, Vec<Row>)> = HashMap::new();
    let mut plain: Vec<(usize, Row)> = Vec::new();

    for (pos, mut item) in items.into_iter().enumerate() {
        item.versions = Vec::new();
        match item.tree_episode {
            None => plain.push((pos, item)),
            Some(ep) => {
                let key = (item.tree_season.unwrap_or(0), ep);
                buckets.entry(key).or_insert((pos, Vec::new())).1.push(item);
            }
        }
    }

    // 每个 bucket 按 rank 排，primary 胜出，versions 按 rank 顺序
    let mut positioned: Vec<(usize, Row)> = Vec::new();
    for (_, (first_pos, mut group)) in buckets {
        if group.len() == 1 {
            group[0].versions = vec![version_entry(&group[0])];
            positioned.push((first_pos, group.remove(0)));
        } else {
            group.sort_by(|a, b| version_rank(a).cmp(&version_rank(b)));
            let mut primary = group[0].clone();
            primary.versions = group.iter().map(version_entry).collect();
            primary.version_count = Some(group.len());
            positioned.push((first_pos, primary));
        }
    }
    positioned.extend(plain);
    positioned.sort_by_key(|(p, _)| *p); // 用原始位置统一排序，等价于 Python 的 order
    positioned.into_iter().map(|(_, r)| r).collect()
}

fn apply_version_merge(group: &mut Node) {
    let all = std::mem::take(&mut group.all_rows);
    let merged = collapse_versions(all);
    let mut by_season: HashMap<i64, Vec<Row>> = HashMap::new();
    for item in &merged {
        by_season.entry(item.tree_season.unwrap_or(0)).or_default().push(item.clone());
    }
    group.files = by_season.get(&0).cloned().unwrap_or_default();
    for child in &mut group.children {
        let s = child.node_season;
        child.all_rows = by_season.get(&s).cloned().unwrap_or_default();
        child.files = child.all_rows.clone();
    }
    group.all_rows = merged;
}

fn finalize(node: &mut Node) {
    for child in &mut node.children { finalize(child); }
    let mut files = node.all_rows.clone();
    sort_files(&mut files);
    node.file_count = files.len();
    node.watched_count = files.iter().filter(|f| completed(f)).count();
    node.playing_count = files.iter().filter(|f| playing(f)).count();
    node.next_file_id = next_file_id(&files);
    if !node.files.is_empty() { sort_files(&mut node.files); }
    let is_series = node.kind == "series";
    node.all_done = is_series && !files.is_empty() && node.watched_count == files.len();
    node.removable_count = if is_series {
        files.iter().filter(|f| completed(f) && !py_truthy(&f.deleted_at)).count()
    } else { 0 };
    node.file_ids = if node.all_done {
        files.iter().filter(|f| !f.id.is_null()).map(|f| int_id(&f.id)).collect()
    } else { Vec::new() };
    let hint = node.hint.clone();
    if node.kind == "series" {
        let seasons = node.children.len();
        node.sub = format!("{}{}{} 集",
            if hint.is_empty() { String::new() } else { format!("{} · ", hint) },
            if seasons > 0 { format!("{} 季 · ", seasons) } else { String::new() },
            files.len());
    } else if node.kind == "folder" {
        node.sub = format!("{} 个文件{}", files.len(),
            if !node.children.is_empty() { format!(" · {} 个子目录", node.children.len()) } else { String::new() });
    } else {
        node.sub = format!("{} 集 · 已看完 {}", files.len(), node.watched_count);
    }
    if node.kind == "season" { node.season_no = Some(node.node_season); }
}

/// 计数 + 首次出现顺序的 most_common(1)。
fn most_common(items: &[String]) -> Option<String> {
    let mut counts: HashMap<&str, (usize, usize)> = HashMap::new();
    for (i, s) in items.iter().enumerate() {
        let e = counts.entry(s.as_str()).or_insert((0, i));
        e.0 += 1;
    }
    counts.into_iter().max_by(|a, b| {
        a.1.0.cmp(&b.1.0).then_with(|| b.1.1.cmp(&a.1.1)) // 数多优先，平局首次优先
    }).map(|(s, _)| s.to_string())
}

pub fn series_tree(rows: &[Row], dirs: &[Directory], labels: &HashMap<String, String>) -> Value {
    let enriched: Vec<Row> = rows.iter().map(enrich).collect();
    let root_list = roots(dirs);

    let mut candidates: Vec<(Row, String, String, String, String)> = Vec::new();
    let mut folder_counts: HashMap<String, usize> = HashMap::new();
    for item in &enriched {
        let cn = clean_cn_key(item);
        let (fk, folder_label_val) = folder_key_of(item, &root_list);
        let title_guess = item.title_guess_str();
        let filename = item.filename_str();
        let guess = norm_title(Some(if !title_guess.is_empty() { &title_guess } else { &filename }));
        candidates.push((item.clone(), cn, fk.clone(), folder_label_val, guess));
        if !fk.is_empty() { *folder_counts.entry(fk).or_insert(0) += 1; }
    }

    let adjusted: Vec<(Row, String, String, String, String)> = candidates.into_iter().map(|(item, cn, fk, fl, guess)| {
        if fk.is_empty() || folder_counts.get(&fk).copied().unwrap_or(0) < 2 {
            (item, cn, String::new(), String::new(), guess)
        } else { (item, cn, fk, fl, guess) }
    }).collect();

    let mut alias: HashMap<String, String> = HashMap::new();
    for (_, cn, fk, _, guess) in &adjusted {
        if cn.is_empty() { continue; }
        alias.entry(cn.clone()).or_insert_with(|| cn.clone());
        if !fk.is_empty() { alias.entry(fk.clone()).or_insert_with(|| cn.clone()); }
        if !guess.is_empty() { alias.entry(guess.clone()).or_insert_with(|| cn.clone()); }
    }

    let mut groups: Vec<(String, Node)> = Vec::new();
    let mut group_idx: HashMap<String, usize> = HashMap::new();
    for (item, cn, fk, folder_lbl, guess) in &adjusted {
        let key = if !fk.is_empty() && alias.contains_key(fk) { alias[fk].clone() }
            else if !guess.is_empty() && alias.contains_key(guess) { alias[guess].clone() }
            else if !cn.is_empty() { cn.clone() }
            else if !fk.is_empty() { fk.clone() }
            else if !guess.is_empty() { format!("guess::{}", guess) }
            else { format!("guess::{}", norm_title(Some(&item.filename_str()))) };
        let idx = *group_idx.entry(key.clone()).or_insert_with(|| {
            groups.push((key.clone(), Node::new(format!("series::{}", key), "series", key.clone())));
            groups.len() - 1
        });
        let group = &mut groups[idx].1;
        let title_cn = item.title_cn_str();
        group.titles.push(if clean_cn_key(item).is_empty() { String::new() } else { title_cn.trim().to_string() });
        group.guesses.push(item.title_guess_str().trim().to_string());
        if !folder_lbl.is_empty() { group.folders.push(folder_lbl.clone()); }
        group.all_rows.push(item.clone());

        let season = item.tree_season.unwrap_or(0);
        if season == 0 {
            group.files.push(item.clone());
            continue;
        }
        let season_id = format!("{}::season::{}", group.id, season);
        let sidx = if let Some(pos) = group.children.iter().position(|c| c.id == season_id) { pos } else {
            let mut sn = Node::new(season_id, "season", format!("第 {} 季", season));
            sn.node_season = season;
            group.children.push(sn);
            group.children.len() - 1
        };
        group.children[sidx].all_rows.push(item.clone());
        group.children[sidx].files.push(item.clone());
    }

    let mut result: Vec<Node> = Vec::new();
    for (key, mut group) in groups {
        apply_version_merge(&mut group);
        let cns: Vec<String> = group.titles.iter().filter(|t| !t.is_empty()).cloned().collect();
        let folders: Vec<String> = group.folders.iter().filter(|t| !t.is_empty()).cloned().collect();
        let guesses: Vec<String> = group.guesses.iter().filter(|g| !g.is_empty()).cloned().collect();
        // title_guess 常带发布组串（DTS-CHD / HD1080P CHS BT世界网）。分组 key 仍用原串
        // 保证匹配稳定，但展示 label 必须清洗，否则卡片标题会露出这些噪声。
        let clean_label = |raw: &str| {
            let cleaned = strip_release_noise(Some(raw));
            if cleaned.trim().is_empty() { raw.trim().to_string() } else { cleaned }
        };
        let label = if !cns.is_empty() { most_common(&cns) }
            else if !folders.is_empty() { most_common(&folders).map(|s| clean_label(&s)) }
            else { Some(clean_label(&most_common(&guesses).unwrap_or_else(|| key.split("::").last().unwrap_or("").to_string()))) }
            .unwrap_or_else(|| key.clone());
        let label_chars: String = label.chars().take(60).collect();
        group.label = labels.get(&group.id).filter(|v| !v.trim().is_empty())
            .map(|v| v.trim().to_string()).unwrap_or(label_chars);
        let other: Vec<String> = guesses.iter()
            .map(|g| clean_label(g))
            .filter(|g| norm_title(Some(g)) != norm_title(Some(&group.label)))
            .collect();
        group.hint = other.first().map(|s| s.chars().take(40).collect()).unwrap_or_default();
        group.children.sort_by(|a, b| {
            let ka = if a.node_season == 0 { (1, 0) } else { (0, a.node_season) };
            let kb = if b.node_season == 0 { (1, 0) } else { (0, b.node_season) };
            ka.cmp(&kb)
        });
        finalize(&mut group);
        result.push(group);
    }
    result.sort_by(|a, b| (norm_title(Some(&a.label)), a.label.clone()).cmp(&(norm_title(Some(&b.label)), b.label.clone())));
    json!({"mode": "series", "groups": result, "total": rows.len(), "group_count": result.len()})
}

pub fn directory_tree(rows: &[Row], dirs: &[Directory]) -> Value {
    let root_list = roots(dirs);
    let enriched: Vec<Row> = rows.iter().map(enrich).collect();
    let mut top: Vec<Node> = Vec::new();

    for item in enriched {
        let path = item.path_str();
        let all = path_parts(Some(&path));
        let parent = if all.is_empty() { Vec::new() } else { all[..all.len()-1].to_vec() };
        let chain: Vec<(String, String)> = if let Some(root) = root_list.iter().find(|r| {
            parent.len() >= r.1.len() && parent[..r.1.len()].iter().map(|p| p.to_lowercase())
                .collect::<Vec<_>>() == r.1
        }) {
            let mut c = vec![(format!("folder::{}::{}", root.0, root.2), root.0.clone())];
            let rest = &parent[root.1.len()..];
            let mut prefix = root.0.clone();
            for seg in rest {
                prefix = format!("{}/{}", prefix, seg);
                c.push((format!("folder::{}::{}", prefix, root.2), seg.clone()));
            }
            c
        } else {
            let root_label = parent.first().cloned().unwrap_or_else(|| "（根目录）".to_string());
            let rest = if parent.is_empty() { &[][..] } else { &parent[1..] };
            let mut c = vec![(format!("folder::{}", root_label), root_label.clone())];
            let mut prefix = root_label.clone();
            for seg in rest {
                prefix = format!("{}/{}", prefix, seg);
                c.push((format!("folder::{}", prefix), seg.clone()));
            }
            c
        };

        // 沿 chain 逐层定位/创建节点，用 node_id 在**当前层的兄弟节点**内查找
        let mut path: Vec<usize> = Vec::new();
        for (node_id, label) in &chain {
            let found = if path.is_empty() {
                top.iter().position(|n| n.id == *node_id)
            } else {
                let mut node = &top[path[0]];
                for &i in &path[1..] { node = &node.children[i]; }
                node.children.iter().position(|n| n.id == *node_id)
            };
            let idx = if let Some(i) = found { i } else {
                if path.is_empty() {
                    top.push(Node::new(node_id.clone(), "folder", label.clone()));
                    top.len() - 1
                } else {
                    let mut node = &mut top[path[0]];
                    for &i in &path[1..] { node = &mut node.children[i]; }
                    node.children.push(Node::new(node_id.clone(), "folder", label.clone()));
                    node.children.len() - 1
                }
            };
            path.push(idx);
        }
        // 给路径上每个节点加 all_rows；末端加 files
        for depth in 0..path.len() {
            let node = if depth == 0 { &mut top[path[0]] } else {
                let mut n = &mut top[path[0]];
                for &i in &path[1..=depth] { n = &mut n.children[i]; }
                n
            };
            node.all_rows.push(item.clone());
        }
        if !path.is_empty() {
            let mut node = &mut top[path[0]];
            for &i in &path[1..] { node = &mut node.children[i]; }
            node.files.push(item.clone());
        }
    }

    fn sort_children(n: &mut Node) {
        n.children.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()));
        for c in &mut n.children { sort_children(c); }
    }
    for g in &mut top { sort_children(g); finalize(g); }
    top.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()));
    json!({"mode": "folder", "groups": top, "total": rows.len(), "group_count": top.len()})
}

pub fn build_tree(rows: &[Row], mode: &str, dirs: &[Directory], labels: &HashMap<String, String>) -> Value {
    let wanted = mode.trim().to_lowercase();
    if ["folder", "directory", "path"].contains(&wanted.as_str()) {
        directory_tree(rows, dirs)
    } else {
        series_tree(rows, dirs, labels)
    }
}
