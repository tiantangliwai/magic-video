//! magic-watcher：app/watcher.py 的 Rust 重写。
//! 守护轮询写侧：完成判定四阈值、断点防回退、completed 只增不减、会话管理。
//! 所有写操作走 magic_db::transaction_immediate（BEGIN IMMEDIATE），防 SQLITE_BUSY_SNAPSHOT。

use magic_db as db;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

// ---- 纯函数：可离线对拍 ----

/// _resume_ms：已看完清 0；片头阈值内 / 时长百分比不足都不生成续播点。
pub fn resume_ms(position_ms: i64, duration_ms: i64, completed: bool, start_sec: i64, min_percent: i64) -> i64 {
    if completed {
        return 0;
    }
    if position_ms < start_sec.saturating_mul(1000) {
        return 0;
    }
    if duration_ms != 0 && position_ms as f64 / duration_ms as f64 * 100.0 < min_percent as f64 {
        return 0;
    }
    position_ms
}

/// _tick 完成判定：percent>=complete_at 或 (percent>0 且 100-percent<=end_ignore)。
pub fn completed_flag(percent: f64, duration_status: i64, duration: i64, complete_at: i64, end_ignore: i64) -> i32 {
    let _ = duration_status;
    let p = if percent > 0.0 { percent } else { 0.0 };
    let hit = p >= complete_at as f64 || (p > 0.0 && 100.0 - p <= end_ignore as f64);
    if hit && (duration_status != 0 || duration != 0 || p > 0.0) {
        1
    } else {
        0
    }
}

/// Python round(x, 2)：十进制正确舍入，对齐 status_shape 的 percent。
pub fn round2(x: f64) -> f64 {
    if !x.is_finite() { return 0.0; }
    format!("{:.2}", x).parse::<f64>().unwrap_or(0.0)
}

/// 连续观看增量：moved 判定与 9000ms 上限（对齐 _tick 的 delta）。
/// prev=None 时首帧强制记 0（不计时），之后 abs(pos-prev)>=1000 且 0<raw<=limit 才计入。
pub fn watched_delta(prev: Option<i64>, pos: i64, interval_sec: i64) -> i64 {
    let moved = match prev {
        None => return 0,
        Some(p) => (pos - p).abs() >= 1000,
    };
    if !moved {
        return 0;
    }
    let raw = pos - prev.unwrap();
    let limit = (interval_sec.max(1) * 1000).max(1000) * 3;
    if raw > 0 && raw <= limit { raw } else { 0 }
}

// ---- Watcher 写侧 ----

#[derive(Debug, Clone)]
pub struct Status {
    pub available: bool,
    pub media_name: String,
    pub position_ms: i64,
    pub duration_ms: i64,
    pub percent: f64,
    pub state: String,
}

impl Status {
    pub fn from_json(v: &Value) -> Option<Self> {
        if v.get("available").and_then(|x| x.as_bool()) != Some(true) {
            return None;
        }
        Some(Self {
            available: true,
            media_name: v.get("media_name").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            position_ms: v.get("position_ms").and_then(|x| x.as_i64()).unwrap_or(0),
            duration_ms: v.get("duration_ms").and_then(|x| x.as_i64()).unwrap_or(0),
            percent: v.get("percent").and_then(|x| x.as_f64()).unwrap_or(0.0),
            state: v.get("state").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        })
    }
}

#[derive(Debug, Clone)]
struct Current {
    file_id: i64,
    session_id: i64,
    max_ms: i64,
    duration_ms: i64,
    last_written_ms: Option<i64>,
    watched_ms: i64,
}

pub struct Watcher {
    db_path: String,
    stop: Arc<AtomicBool>,
    current: Option<Current>,
    pub last_error: String,
}

impl Watcher {
    pub fn new(db_path: String) -> Self {
        Self {
            db_path,
            stop: Arc::new(AtomicBool::new(false)),
            current: None,
            last_error: String::new(),
        }
    }

    pub fn stop_handle(&self) -> Arc<AtomicBool> { self.stop.clone() }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.close_session();
    }

    fn get_int(&self, key: &str, default: i64) -> i64 {
        // 直接读 settings 表，避免依赖 magic-db::get_int 的 defaults 映射。
        match db::scalar(&self.db_path, "SELECT value FROM settings WHERE key=?", &[json!(key)]) {
            Ok(v) => v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok())).unwrap_or(default),
            Err(_) => default,
        }
    }

    /// 三条 SQL 的 IMMEDIATE 事务：INSERT session + INSERT OR IGNORE progress + bump play_count。
    pub fn open_session(&mut self, file_id: i64, status: &Status) -> Result<(), String> {
        let now = db::now();
        let start_sec = self.get_int("ignore_seconds_at_start", 30);
        let min_pct = self.get_int("min_resume_percent", 5);
        let resume = resume_ms(status.position_ms, status.duration_ms, false, start_sec, min_pct);
        let stmts = vec![
            (
                "INSERT INTO watch_sessions(file_id, started_at, from_ms, to_ms, max_ms) VALUES (?,?,?,?,?)".to_string(),
                vec![json!(file_id), json!(now), json!(status.position_ms), json!(status.position_ms), json!(status.position_ms)],
            ),
            (
                "INSERT OR IGNORE INTO watch_progress(file_id, position_ms, duration_ms, percent, completed, play_count, first_played_at, last_played_at, updated_at) VALUES (?,?,?,?,0,0,?,?,?)".to_string(),
                vec![json!(file_id), json!(resume), json!(status.duration_ms), json!(status.percent), json!(now), json!(now), json!(now)],
            ),
            (
                "UPDATE watch_progress SET play_count = play_count + 1, first_played_at = COALESCE(first_played_at, ?) WHERE file_id = ?".to_string(),
                vec![json!(now), json!(file_id)],
            ),
        ];
        db::transaction_immediate(&self.db_path, &stmts)?;
        let session_id = db::scalar(&self.db_path, "SELECT MAX(id) FROM watch_sessions WHERE file_id=?", &[json!(file_id)])
            .ok().and_then(|v| v.as_i64()).unwrap_or(0);
        self.current = Some(Current {
            file_id,
            session_id,
            max_ms: status.position_ms,
            duration_ms: status.duration_ms,
            last_written_ms: None,
            watched_ms: 0,
        });
        Ok(())
    }

    /// 单次轮询写进度：completed=MAX、position 防回退、total_watched_ms 增量。
    pub fn write_progress(&mut self, status: &Status) -> Result<(), String> {
        if self.current.is_none() {
            return Ok(());
        }
        let now = db::now();
        let complete_at = self.get_int("complete_percent", 90);
        let end_ignore = self.get_int("ignore_percent_at_end", 8);
        let start_sec = self.get_int("ignore_seconds_at_start", 30);
        let min_pct = self.get_int("min_resume_percent", 5);
        let interval = self.get_int("poll_interval_sec", 3);
        let db_path = self.db_path.clone();
        let cur = self.current.as_mut().unwrap();

        let pos = status.position_ms;
        let mut duration = status.duration_ms;
        if duration == 0 {
            duration = cur.duration_ms;
        }
        if duration == 0 {
            if let Ok(v) = db::scalar(&db_path, "SELECT duration_ms FROM watch_progress WHERE file_id=?", &[json!(cur.file_id)]) {
                duration = v.as_i64().unwrap_or(0);
            }
        }
        let percent = if status.duration_ms == 0 && duration != 0 {
            round2(pos as f64 / duration as f64 * 100.0)
        } else {
            status.percent
        };
        let completed = completed_flag(percent, status.duration_ms, duration, complete_at, end_ignore);
        let resume = resume_ms(pos, duration, completed == 1, start_sec, min_pct);

        let delta = watched_delta(cur.last_written_ms, pos, interval);
        cur.watched_ms += delta;
        cur.last_written_ms = Some(pos);
        cur.max_ms = cur.max_ms.max(pos);
        if duration != 0 { cur.duration_ms = duration; }

        let stmts = vec![
            (
                "UPDATE watch_progress SET position_ms = CASE WHEN ? = 1 THEN 0 WHEN ? > COALESCE(position_ms,0) THEN ? ELSE position_ms END, duration_ms=?, percent=?, completed=MAX(completed,?), total_watched_ms=COALESCE(total_watched_ms,0)+?, last_played_at=?, updated_at=? WHERE file_id=?".to_string(),
                vec![json!(completed), json!(resume), json!(resume), json!(duration), json!(percent), json!(completed), json!(delta), json!(now), json!(now), json!(cur.file_id)],
            ),
            (
                "UPDATE watch_sessions SET to_ms=?, max_ms=?, watched_ms=? WHERE id=?".to_string(),
                vec![json!(pos), json!(cur.max_ms), json!(cur.watched_ms), json!(cur.session_id)],
            ),
        ];
        db::transaction_immediate(&db_path, &stmts).map(|_| ())
    }

    /// 关闭会话：若从未写过进度，用 max_ms 兜底再写一次；补 ended_at。
    pub fn close_session(&mut self) -> Result<(), String> {
        let cur = match self.current.take() {
            Some(c) => c,
            None => return Ok(()),
        };
        let now = db::now();
        let mut stmts = Vec::new();
        if cur.last_written_ms.is_none() {
            stmts.push((
                "UPDATE watch_progress SET position_ms = CASE WHEN ? > COALESCE(position_ms,0) THEN ? ELSE position_ms END, last_played_at=?, updated_at=? WHERE file_id=?".to_string(),
                vec![json!(cur.max_ms), json!(cur.max_ms), json!(now), json!(now), json!(cur.file_id)],
            ));
        }
        stmts.push((
            "UPDATE watch_sessions SET ended_at=?, to_ms=?, max_ms=? WHERE id=?".to_string(),
            vec![json!(now), json!(cur.max_ms), json!(cur.max_ms), json!(cur.session_id)],
        ));
        db::transaction_immediate(&self.db_path, &stmts).map(|_| ())
    }

    /// 外部文件登记：INSERT OR IGNORE media_files(status='external')。
    pub fn register_external(&self, path: &str, media_name: &str) -> Result<i64, String> {
        let now = db::now();
        db::execute(
            &self.db_path,
            "INSERT OR IGNORE INTO media_files(path, filename, title_guess, status, created_at) VALUES (?,?,?, 'external', ?)",
            &[json!(path), json!(media_name), json!(media_name), json!(now)],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resume_rules() {
        assert_eq!(resume_ms(1000, 100000, false, 30, 5), 0); // 片头
        assert_eq!(resume_ms(40000, 1000000, false, 30, 5), 0); // 4% < 5%
        assert_eq!(resume_ms(60000, 1000000, false, 30, 5), 60000);
        assert_eq!(resume_ms(60000, 1000000, true, 30, 5), 0); // completed 清 0
    }

    #[test]
    fn completed_rules() {
        assert_eq!(completed_flag(90.0, 100, 100, 90, 8), 1);
        assert_eq!(completed_flag(93.0, 100, 100, 90, 8), 1); // 100-93=7<=8
        assert_eq!(completed_flag(0.0, 0, 0, 90, 8), 0); // 无时长不误判
        assert_eq!(completed_flag(50.0, 100, 100, 90, 8), 0);
    }

    #[test]
    fn delta_rules() {
        assert_eq!(watched_delta(None, 1000, 3), 0);
        assert_eq!(watched_delta(Some(1000), 1500, 3), 0); // <1000ms 不算移动
        assert_eq!(watched_delta(Some(1000), 4000, 3), 3000);
        assert_eq!(watched_delta(Some(1000), 20000, 3), 0); // >9000ms 视为 seek
    }
}

#[cfg(test)]
mod db_tests {
    use super::*;
    use serde_json::json;

    fn temp_db(name: &str) -> String {
        let dir = std::env::temp_dir().join(format!("mv_watcher_test_{}_{}", name, std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        dir.join("library.db").to_string_lossy().to_string()
    }

    fn status(pos: i64, dur: i64, pct: f64) -> Status {
        Status { available: true, media_name: "test.mkv".into(), position_ms: pos,
                 duration_ms: dur, percent: pct, state: "playing".into() }
    }

    #[test]
    fn watcher_progress_end_to_end() {
        let db_path = temp_db("e2e");
        let _ = std::fs::remove_file(&db_path);
        let mut defaults = std::collections::HashMap::new();
        defaults.insert("complete_percent".into(), "90".into());
        defaults.insert("min_resume_percent".into(), "5".into());
        defaults.insert("ignore_seconds_at_start".into(), "30".into());
        defaults.insert("poll_interval_sec".into(), "3".into());
        magic_db::init_db(&db_path, &defaults).unwrap();
        // 造一个 media_files 行（watch_progress 无外键，但会话需要 file_id）
        magic_db::execute(&db_path,
            "INSERT INTO media_files(id, path, filename, status) VALUES (1,'D:/v/test.mkv','test.mkv','new')", &[]).unwrap();

        let mut w = Watcher::new(db_path.clone());
        // 片头 10 秒不生成进度
        w.open_session(1, &status(10_000, 100_000, 10.0)).unwrap();
        // 前进到 60%
        w.write_progress(&status(60_000, 100_000, 60.0)).unwrap();
        let row = magic_db::row(&db_path, "SELECT position_ms, percent, completed FROM watch_progress WHERE file_id=1", &[]).unwrap().unwrap();
        assert_eq!(row["position_ms"].as_i64(), Some(60_000));
        assert_eq!(row["completed"].as_i64(), Some(0));
        // 回退到 40% 不覆盖（防回退）
        w.write_progress(&status(40_000, 100_000, 40.0)).unwrap();
        let row = magic_db::row(&db_path, "SELECT position_ms FROM watch_progress WHERE file_id=1", &[]).unwrap().unwrap();
        assert_eq!(row["position_ms"].as_i64(), Some(60_000));
        // 到 95% 标完成
        w.write_progress(&status(95_000, 100_000, 95.0)).unwrap();
        let row = magic_db::row(&db_path, "SELECT position_ms, completed FROM watch_progress WHERE file_id=1", &[]).unwrap().unwrap();
        assert_eq!(row["completed"].as_i64(), Some(1));
        assert_eq!(row["position_ms"].as_i64(), Some(0)); // completed 清 0
        // 回退播放不减 completed
        w.write_progress(&status(10_000, 100_000, 10.0)).unwrap();
        let row = magic_db::row(&db_path, "SELECT completed FROM watch_progress WHERE file_id=1", &[]).unwrap().unwrap();
        assert_eq!(row["completed"].as_i64(), Some(1));
        w.close_session().unwrap();
        let row = magic_db::row(&db_path, "SELECT ended_at FROM watch_sessions WHERE id=1", &[]).unwrap().unwrap();
        assert!(row["ended_at"].as_str().map(|s| !s.is_empty()).unwrap_or(false));
        let _ = std::fs::remove_dir_all(std::path::Path::new(&db_path).parent().unwrap());
    }
}
