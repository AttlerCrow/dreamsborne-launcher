#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bridge;
mod channel;
mod files;
mod game;
mod pack;
mod prism;
mod settings;
mod shaders;
mod status;
mod ui;
mod update;

use std::{
    fs::{File, OpenOptions, TryLockError},
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Result, bail};

fn main() {
    if let Err(error) = run() {
        eprintln!("{error:#}");
        #[cfg(windows)]
        message_box(&format!("{error:#}"));
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let root = game::data_dir()?;
    let arg = std::env::args_os().nth(1);
    let instance_lock = Arc::new(Mutex::new(Some(lock(
        &root,
        arg.as_deref() == Some(std::ffi::OsStr::new("--after-update")),
    )?)));
    let pack = pack::Pack::cached(&root).ok().flatten();
    let settings = settings::Settings::load(&root);
    ui::launch_app(root, pack, settings, instance_lock);
    Ok(())
}

fn lock(root: &Path, after_update: bool) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("launcher.lock"))?;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) if after_update && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(TryLockError::WouldBlock) => bail!(channel::ALREADY_RUNNING_MESSAGE),
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
    }
}

#[cfg(windows)]
fn message_box(message: &str) {
    let text: Vec<u16> = message.encode_utf16().chain([0]).collect();
    let title: Vec<u16> = channel::APP_TITLE.encode_utf16().chain([0]).collect();
    // The strings are NUL terminated and live until the call returns.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONERROR,
        );
    }
}
