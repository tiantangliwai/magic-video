//! magic-media：封面/元数据/站点解析的纯逻辑层（任务 56）。
//! 网络、文件 IO、PIL 缩略图不在此 crate；只做可离线对拍的键计算与索引解析。

pub mod covers;
