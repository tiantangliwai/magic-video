//! Windows 可执行文件图标：把项目根 assets/brand/app-icon.ico 编进 magic-video.exe。
//! 不引入新的 Cargo 依赖，直接用 Windows SDK 的 rc.exe；SDK 缺失时静默跳过，
//! 窗口仍会在运行时用 PNG 设置图标，不影响构建。

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn find_rc() -> Option<PathBuf> {
    if let Ok(path) = env::var("RC_PATH") {
        let p = PathBuf::from(path);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(kits) = env::var("WindowsSdkDir") {
        let p = PathBuf::from(kits).join("bin");
        if let Some(found) = search_bin(&p) {
            return Some(found);
        }
    }
    for base in [
        r"C:\Program Files (x86)\Windows Kits\10\bin",
        r"C:\Program Files\Windows Kits\10\bin",
    ] {
        if let Some(found) = search_bin(&PathBuf::from(base)) {
            return Some(found);
        }
    }
    None
}

fn search_bin(base: &PathBuf) -> Option<PathBuf> {
    let mut versions: Vec<PathBuf> = fs::read_dir(base).ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    versions.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
    for version in versions {
        for arch in ["x64", "x86"] {
            let candidate = version.join(arch).join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    {
        let icon = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../assets/brand/app-icon.ico");
        println!("cargo:rerun-if-changed={}", icon.display());
        if !icon.is_file() {
            return;
        }
        let Some(rc) = find_rc() else {
            println!("cargo:warning=Windows SDK rc.exe 未找到，跳过 exe 图标嵌入");
            return;
        };
        let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
        let rc_src = out.join("magic-video.rc");
        let res = out.join("magic-video.res");
        let icon_path = icon.to_string_lossy().replace('\\', "/");
        fs::write(&rc_src, format!("1 ICON \"{icon_path}\"\n")).expect("写 rc 文件失败");
        let status = Command::new(rc)
            .arg("/nologo")
            .arg("/fo")
            .arg(&res)
            .arg(&rc_src)
            .status()
            .expect("调用 rc.exe 失败");
        if !status.success() || !res.is_file() {
            panic!("rc.exe 编译图标资源失败");
        }
        println!("cargo:rustc-link-arg={}", res.display());
    }
    #[cfg(not(windows))]
    let _ = find_rc;
}
