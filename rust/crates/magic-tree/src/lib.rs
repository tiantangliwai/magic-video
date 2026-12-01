//! Magic Video 剧集树/剧集墙逻辑的 Rust 实现（阶段 3）。
//! 逐条复刻 app/library_tree.py 的纯函数。不联网、不查库、不写文件。

#[cfg(feature = "python")]
mod python;
mod model;
mod text;
mod tree;

pub use model::{py_str, Directory, Row};
pub use text::{clean_cn_key, episode_of, folder_label, norm_title, season_of};
pub use tree::{build_tree, directory_tree, file_order, series_tree};
