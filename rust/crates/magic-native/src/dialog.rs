//! Win32 原生文件/目录选择对话框（零新依赖，复用 windows-sys）。
//! 纯 GUI 副作用：这里只封装调用与错误映射，参数构造由单测覆盖，真机点击需人工验证。

use std::ffi::{c_void, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};

pub struct Choice {
    pub path: String,
    pub cancelled: bool,
    pub error: String,
}

impl Choice {
    fn ok(path: String) -> Self {
        Self { path, cancelled: false, error: String::new() }
    }
    fn cancel() -> Self {
        Self { path: String::new(), cancelled: true, error: String::new() }
    }
    fn fail(message: &str) -> Self {
        Self { path: String::new(), cancelled: false, error: message.to_string() }
    }
}

fn wide(text: &str) -> Vec<u16> {
    let mut v: Vec<u16> = OsString::from(text).encode_wide().collect();
    v.push(0);
    v
}

/// 把 PAIRNULL 结尾的过滤串转成 Win32 lpstrFilter（"显示\0*.ext\0\0"）。
pub fn filter_string(pairs: &[(&str, &str)]) -> Vec<u16> {
    let mut out = Vec::new();
    for (label, pattern) in pairs {
        out.extend(wide(label));
        out.pop(); // 去掉 wide() 加的结尾 0，改用下面的单 0 分隔
        out.push(0);
        out.extend(wide(pattern));
        out.pop();
        out.push(0);
    }
    out.push(0);
    out
}

#[cfg(windows)]
fn open_file(kind: &str) -> Choice {
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OPENFILENAMEW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST,
    };
    const MAX_PATH_W: usize = 32768;
    let (label, pattern): (&str, &str) = match kind {
        "image" => ("图片文件 (*.jpg;*.jpeg;*.png;*.webp;*.gif;*.bmp)", "*.jpg;*.jpeg;*.png;*.webp;*.gif;*.bmp"),
        "import" => ("清单文件 (*.xml;*.json;*.txt)", "*.xml;*.json;*.txt"),
        _ => return Choice::fail("未知的对话框类型"),
    };
    let filter = filter_string(&[(label, pattern), ("所有文件 (*.*)", "*.*")]);
    let mut file_buf = vec![0u16; MAX_PATH_W];
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = file_buf.as_mut_ptr();
    ofn.nMaxFile = MAX_PATH_W as u32;
    ofn.lpstrTitle = wide(if kind == "image" { "选择封面图片" } else { "选择导入清单" }).as_ptr();
    ofn.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST;
    ofn.nFilterIndex = 1;
    let ok = unsafe { GetOpenFileNameW(&mut ofn) };
    if ok == 0 {
        // CommDlgExtendedError()==0 表示用户取消；extended error 需 comdlg32 feature，
        // 这里用「缓冲区仍为空」近似取消，非空按错误处理。
        if file_buf[0] == 0 {
            return Choice::cancel();
        }
        return Choice::fail("打开文件对话框失败");
    }
    let len = file_buf.iter().position(|c| *c == 0).unwrap_or(file_buf.len());
    Choice::ok(OsString::from_wide(&file_buf[..len]).to_string_lossy().to_string())
}

#[cfg(windows)]
fn browse_folder() -> Choice {
    use windows_sys::Win32::UI::Shell::{
        SHBrowseForFolderW, SHGetPathFromIDListW, BIF_RETURNONLYFSDIRS, BIF_NEWDIALOGSTYLE, BROWSEINFOW,
    };
    use windows_sys::Win32::System::Com::{CoTaskMemFree, CoInitializeEx, COINIT_APARTMENTTHREADED};
    let title = wide("选择扫描目录");
    let mut display = vec![0u16; 260];
    let mut bi: BROWSEINFOW = unsafe { std::mem::zeroed() };
    bi.lpszTitle = title.as_ptr();
    bi.pszDisplayName = display.as_mut_ptr();
    bi.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE;
    // BROWSEINFOW 需要 COM 初始化（BIF_NEWDIALOGSTYLE）
    unsafe { CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED as u32); }
    let pidl = unsafe { SHBrowseForFolderW(&bi) };
    if pidl.is_null() {
        return Choice::cancel();
    }
    let mut path_buf = vec![0u16; 32768];
    let got = unsafe { SHGetPathFromIDListW(pidl, path_buf.as_mut_ptr()) };
    unsafe { CoTaskMemFree(pidl as *const c_void); }
    if got == 0 {
        return Choice::fail("读取目录路径失败");
    }
    let len = path_buf.iter().position(|c| *c == 0).unwrap_or(path_buf.len());
    Choice::ok(OsString::from_wide(&path_buf[..len]).to_string_lossy().to_string())
}

#[cfg(not(windows))]
fn open_file(_kind: &str) -> Choice { Choice::fail("仅 Windows 支持文件对话框") }
#[cfg(not(windows))]
fn browse_folder() -> Choice { Choice::fail("仅 Windows 支持目录对话框") }

pub fn choose_image_file() -> Choice { open_file("image") }
pub fn choose_import_file() -> Choice { open_file("import") }
pub fn choose_directory() -> Choice { browse_folder() }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_is_pairnull_terminated() {
        let f = filter_string(&[("图片 (*.png)", "*.png"), ("所有 (*.*)", "*.*")]);
        assert_eq!(f.last(), Some(&0));
        assert!(f.windows(2).any(|w| w == [0, 0]));
        let text: String = f.iter().map(|c| if *c == 0 { '|' } else { char::from_u32(*c as u32).unwrap_or('?') }).collect();
        assert!(text.contains("*.png"));
        assert!(text.ends_with("||"));
    }

    #[test]
    fn choice_helpers() {
        assert!(Choice::cancel().cancelled);
        assert!(Choice::ok("D:/x".into()).path == "D:/x");
        assert!(Choice::fail("err").error == "err");
    }
}
