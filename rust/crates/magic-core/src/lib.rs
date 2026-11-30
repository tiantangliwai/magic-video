//! Magic Video 解析逻辑的 Rust 实现（阶段 2）。
//! 逐条复刻 app/scanner.py 与 app/importer.py 的纯函数。
//! 本 crate 为纯逻辑：不联网、不查库、不写文件。

#[cfg(feature = "python")]
mod python;
mod importer;
mod records;
mod scanner;
pub mod util;

pub use importer::{
    clean_line, clean_watched_title, episode_from_filename, looks_like_season_only, movie_note,
    normalize_title, season_key, season_tokens, strip_episode_suffix, sync_key,
    work_title_from_filename,
};
pub use records::{make_record, parse_line, parse_text, Record};
pub use scanner::{parse_filename, should_ignore, under_prefix, ParsedFilename};
