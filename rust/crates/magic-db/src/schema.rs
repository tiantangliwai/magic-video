//! 与 app/db.py::SCHEMA 逐字对齐的建表脚本。
//! 迁移只允许 ALTER TABLE ADD COLUMN，绝不重建表、绝不删播放记录。

pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS settings (
    key         TEXT PRIMARY KEY,
    value       TEXT NOT NULL,
    updated_at  TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);

CREATE TABLE IF NOT EXISTS directories (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    path          TEXT NOT NULL UNIQUE,
    enabled       INTEGER NOT NULL DEFAULT 1,
    last_scan_at  TEXT,
    file_count    INTEGER NOT NULL DEFAULT 0,
    created_at    TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);

CREATE TABLE IF NOT EXISTS subjects (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    bgm_id       INTEGER,
    tmdb_id      INTEGER,
    tvdb_id      INTEGER,
    title_cn     TEXT,
    title_orig   TEXT,
    aliases      TEXT,
    type         TEXT NOT NULL DEFAULT 'anime',
    year         INTEGER,
    season_no    INTEGER,
    cover_url    TEXT,
    cover_local  TEXT,
    summary      TEXT,
    source       TEXT,
    confidence   REAL NOT NULL DEFAULT 0,
    verified     INTEGER NOT NULL DEFAULT 0,
    created_at   TEXT NOT NULL DEFAULT (datetime('now','localtime')),
    updated_at   TEXT
);
CREATE INDEX IF NOT EXISTS ix_subjects_cn ON subjects(title_cn);
CREATE INDEX IF NOT EXISTS ix_subjects_bgm ON subjects(bgm_id);

CREATE TABLE IF NOT EXISTS media_files (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    dir_id        INTEGER REFERENCES directories(id) ON DELETE SET NULL,
    path          TEXT NOT NULL UNIQUE,
    filename      TEXT NOT NULL,
    size          INTEGER,
    mtime         REAL,
    duration_ms   INTEGER,
    partial_hash  TEXT,
    title_raw     TEXT,
    title_guess   TEXT,
    title_cn      TEXT,
    custom_title  TEXT,
    match_by      TEXT,
    tmdb_id       INTEGER,
    tvdb_id       INTEGER,
    season_no     INTEGER,
    episode_no    INTEGER,
    episode_source TEXT,
    episode_confidence TEXT,
    year          INTEGER,
    subject_id    INTEGER REFERENCES subjects(id) ON DELETE SET NULL,
    status        TEXT NOT NULL DEFAULT 'new',
    created_at    TEXT NOT NULL DEFAULT (datetime('now','localtime')),
    updated_at    TEXT,
    deleted_at    TEXT
);
CREATE INDEX IF NOT EXISTS ix_media_filename ON media_files(filename);
CREATE INDEX IF NOT EXISTS ix_media_filename_nocase ON media_files(filename COLLATE NOCASE);
CREATE INDEX IF NOT EXISTS ix_media_subject ON media_files(subject_id);
CREATE INDEX IF NOT EXISTS ix_media_dir ON media_files(dir_id);
CREATE INDEX IF NOT EXISTS ix_media_title_cn ON media_files(title_cn);

CREATE TABLE IF NOT EXISTS watched_list (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    raw_text      TEXT,
    title         TEXT NOT NULL,
    title_cn      TEXT,
    season_no     INTEGER,
    episode_from  INTEGER,
    episode_to    INTEGER,
    subject_id    INTEGER REFERENCES subjects(id) ON DELETE SET NULL,
    source        TEXT NOT NULL DEFAULT 'manual',
    status        TEXT NOT NULL DEFAULT 'watched',
    match_by      TEXT,
    imported_at   TEXT NOT NULL DEFAULT (datetime('now','localtime')),
    note          TEXT
);
CREATE INDEX IF NOT EXISTS ix_watched_title ON watched_list(title);

CREATE TABLE IF NOT EXISTS watchlist (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    title        TEXT NOT NULL,
    downloaded   INTEGER NOT NULL DEFAULT 0,
    sort_order   INTEGER NOT NULL DEFAULT 0,
    note         TEXT,
    source       TEXT NOT NULL DEFAULT 'manual',
    created_at   TEXT NOT NULL DEFAULT (datetime('now','localtime')),
    updated_at   TEXT
);
CREATE INDEX IF NOT EXISTS ix_watchlist_order ON watchlist(downloaded, sort_order, id);

CREATE TABLE IF NOT EXISTS watch_progress (
    file_id          INTEGER PRIMARY KEY REFERENCES media_files(id) ON DELETE CASCADE,
    position_ms      INTEGER NOT NULL DEFAULT 0,
    duration_ms      INTEGER NOT NULL DEFAULT 0,
    percent          REAL NOT NULL DEFAULT 0,
    completed        INTEGER NOT NULL DEFAULT 0,
    play_count       INTEGER NOT NULL DEFAULT 0,
    total_watched_ms INTEGER NOT NULL DEFAULT 0,
    first_played_at  TEXT,
    last_played_at   TEXT,
    updated_at       TEXT,
    dismissed_at     TEXT
);

CREATE TABLE IF NOT EXISTS watch_sessions (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    file_id     INTEGER REFERENCES media_files(id) ON DELETE CASCADE,
    started_at  TEXT,
    ended_at    TEXT,
    from_ms     INTEGER NOT NULL DEFAULT 0,
    to_ms       INTEGER NOT NULL DEFAULT 0,
    max_ms      INTEGER NOT NULL DEFAULT 0,
    watched_ms  INTEGER NOT NULL DEFAULT 0,
    source      TEXT NOT NULL DEFAULT 'potplayer'
);
CREATE INDEX IF NOT EXISTS ix_sessions_file ON watch_sessions(file_id);
CREATE INDEX IF NOT EXISTS ix_sessions_start ON watch_sessions(started_at);

CREATE TABLE IF NOT EXISTS name_alias (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    raw_title   TEXT NOT NULL UNIQUE,
    title_cn    TEXT NOT NULL,
    title_orig  TEXT,
    subject_key TEXT,
    source      TEXT NOT NULL DEFAULT 'local',
    verified    INTEGER NOT NULL DEFAULT 0,
    created_at  TEXT NOT NULL DEFAULT (datetime('now','localtime'))
);

CREATE TABLE IF NOT EXISTS scrape_cache (
    raw_title   TEXT PRIMARY KEY,
    status      TEXT NOT NULL DEFAULT 'miss',
    bgm_id      INTEGER,
    title_cn    TEXT,
    title_orig  TEXT,
    season_no   INTEGER,
    error       TEXT,
    hits        INTEGER NOT NULL DEFAULT 0,
    created_at  TEXT NOT NULL DEFAULT (datetime('now','localtime')),
    expires_at  TEXT
);
CREATE INDEX IF NOT EXISTS ix_scrape_expires ON scrape_cache(expires_at);

CREATE TABLE IF NOT EXISTS work_meta (
    work_key    TEXT PRIMARY KEY,
    rating      INTEGER,
    tags        TEXT,
    updated_at  TEXT
);
"#;

pub const MIGRATIONS: &[(&str, &[(&str, &str)])] = &[
    ("media_files", &[
        ("title_cn", "TEXT"),
        ("match_by", "TEXT"),
        ("deleted_at", "TEXT"),
        ("custom_title", "TEXT"),
        ("partial_hash", "TEXT"),
        ("tmdb_id", "INTEGER"),
        ("tvdb_id", "INTEGER"),
        ("missing_since", "TEXT"),
        ("episode_source", "TEXT"),
        ("episode_confidence", "TEXT"),
    ]),
    ("subjects", &[("tvdb_id", "INTEGER")]),
    ("watched_list", &[("match_by", "TEXT")]),
    ("watch_progress", &[
        ("dismissed_at", "TEXT"),
        ("total_watched_ms", "INTEGER NOT NULL DEFAULT 0"),
    ]),
    ("watch_sessions", &[("watched_ms", "INTEGER NOT NULL DEFAULT 0")]),
];
