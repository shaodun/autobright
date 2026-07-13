#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod windows_app;

#[cfg(windows)]
fn main() {
    if let Err(error) = windows_app::run() {
        eprintln!("AutoBright 启动失败: {error}");
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("AutoBright 当前仅支持 Windows。");
}
