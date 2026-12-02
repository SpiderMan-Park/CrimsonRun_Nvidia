//! Private fallback when the current Windows user has no usable Evergreen runtime.
//! The signed Microsoft cabinet is resource 24001. No downloads, global installs,
//! registry changes or changes to the user's saves are part of this preparation.
use std::fs;
use std::io::Read;
use std::os::windows::{fs::MetadataExt, process::CommandExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
struct File {
    name: String,
    size: u64,
    sha256: String,
}

#[derive(Deserialize)]
struct Runtime {
    directory: String,
    version: String,
    archive: File,
    files: Vec<File>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn cabinet() -> Result<&'static [u8], String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn FindResourceW(module: isize, name: *const u16, kind: *const u16) -> isize;
        fn LoadResource(module: isize, info: isize) -> isize;
        fn LockResource(data: isize) -> *const u8;
        fn SizeofResource(module: isize, info: isize) -> u32;
    }
    // SAFETY: a null module means this executable. MAKEINTRESOURCE selectors
    // fit in 16 bits. Windows maps this resource for the life of the process.
    unsafe {
        let h = FindResourceW(0, 24001usize as *const u16, 10usize as *const u16);
        if h != 0 {
            let len = SizeofResource(0, h) as usize;
            let loaded = LoadResource(0, h);
            if loaded != 0 && len > 0 {
                let ptr = LockResource(loaded);
                if !ptr.is_null() {
                    return Ok(std::slice::from_raw_parts(ptr, len));
                }
            }
        }
    }
    Err("客户端缺少离线界面组件。请使用完整的 CrimsonRun 客户端。".into())
}

fn verify_file(file: &Path, spec: &File) -> bool {
    let Ok(mut f) = fs::File::open(file) else { return false };
    if !f.metadata().is_ok_and(|m| m.is_file() && m.len() == spec.size) {
        return false;
    }
    let mut hash = Sha256::new();
    let mut block = vec![0; 128 * 1024];
    loop {
        match f.read(&mut block) {
            Ok(0) => return hex(&hash.finalize()) == spec.sha256,
            Ok(n) => hash.update(&block[..n]),
            Err(_) => return false,
        }
    }
}

fn verify(root: &Path, spec: &Runtime) -> bool {
    if !root.is_dir() {
        return false;
    }
    let mut count = 0;
    for entry in walkdir::WalkDir::new(root) {
        let Ok(entry) = entry else { return false };
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            return false;
        };
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        } // reparse point
        count += usize::from(meta.is_file());
    }
    count == spec.files.len() && spec.files.iter().all(|f| verify_file(&root.join(&f.name), f))
}

fn run(cmd: &mut Command) -> Result<(), String> {
    let result = cmd.creation_flags(0x0800_0000).output().map_err(|e| e.to_string())?;
    if result.status.success() {
        return Ok(());
    }
    Err(format!("{} · {}", cmd.get_program().to_string_lossy(), result.status))
}

fn prepare_private(root: &Path) -> Result<PathBuf, String> {
    let spec: Runtime = serde_json::from_str(include_str!("../assets/webview2-x64.json")).map_err(|e| e.to_string())?;
    let dst = root.join(format!("webview2-{}-x64", spec.version));
    if verify(&dst, &spec) {
        return Ok(dst);
    }
    let data = cabinet()?;
    if data.len() as u64 != spec.archive.size || hex(&Sha256::digest(data)) != spec.archive.sha256 {
        return Err("客户端内置的 WebView2 校验失败。".into());
    }
    fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let temp = tempfile::tempdir_in(root).map_err(|e| e.to_string())?;
    let source = temp.path().join(&spec.archive.name);
    fs::write(&source, data).map_err(|e| e.to_string())?;
    let system = PathBuf::from(std::env::var_os("SystemRoot").ok_or("Missing Windows directory")?).join("System32");
    run(Command::new(system.join("expand.exe"))
        .arg("-F:*")
        .arg(&source)
        .arg(temp.path()))?;
    let staged = temp.path().join(&spec.directory);
    if !verify(&staged, &spec) {
        return Err("WebView2 解压后的文件校验失败。请检查磁盘空间后重试。".into());
    }
    // Grant the renderer read/execute on its own binaries only, per Microsoft's
    // Win32 fixed-runtime distribution instructions. No save or profile ACL changes.
    run(Command::new(system.join("icacls.exe")).arg(&staged).args([
        "/grant",
        "*S-1-15-2-1:(OI)(CI)(RX)",
        "*S-1-15-2-2:(OI)(CI)(RX)",
    ]))?;
    if dst.exists() {
        // A parallel startup may already have published a valid copy.
        if verify(&dst, &spec) {
            return Ok(dst);
        }
        // Keep unrecognized content safe. Never recursively remove a foreign folder.
        let bad = root.join(format!("invalid-webview2-{}", uuid::Uuid::new_v4()));
        fs::rename(&dst, &bad).map_err(|e| e.to_string())?;
        if let Err(e) = fs::rename(&staged, &dst) {
            let _ = fs::rename(&bad, &dst);
            return Err(e.to_string());
        }
    } else if let Err(e) = fs::rename(&staged, &dst) {
        if !verify(&dst, &spec) {
            return Err(e.to_string());
        }
    }
    Ok(dst)
}

/// Called from main, before Tauri or any worker starts.
pub fn prepare(force: bool) -> Result<(), String> {
    if !force
        && tauri::webview_version()
            .ok()
            .and_then(|s| s.split('.').next()?.parse::<u32>().ok())
            .is_some_and(|v| v >= 120)
    {
        return Ok(());
    }
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("Local AppData unavailable")?);
    let folder = prepare_private(&local.join("CrimsonRun").join("runtime"))?;
    // SAFETY: only called at process startup, before creating the first WebView.
    unsafe { std::env::set_var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER", folder) };
    Ok(())
}

/// Verify that the packaged runtime can create a WebView, without registering
/// protocol handlers, opening a game, or touching the player's library.
pub fn smoke_test(mut context: tauri::Context<tauri::Wry>) -> Result<(), String> {
    context.config_mut().app.windows.clear();
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let profile = tmp.path().join("profile");
    let runtime = tmp.path().join("nvidia");
    crate::nvidia_streamline::install(&runtime)?;
    let app = tauri::Builder::default()
        .setup(move |app| {
            use tauri::{WebviewUrl, WebviewWindowBuilder};
            let window = WebviewWindowBuilder::new(app, "offline-check", WebviewUrl::External("about:blank".parse()?))
                .visible(false)
                .data_directory(profile)
                .build()?;
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(5));
                // Closing the last window lets WebView2 release its controller before
                // the event loop exits. Do not call process::exit with a live WebView.
                if window.close().is_err() {
                    handle.exit(1);
                }
            });
            Ok(())
        })
        .build(context)
        .map_err(|e| e.to_string())?;
    match app.run_return(|_, _| {}) {
        0 => Ok(()),
        code => Err(format!("Offline WebView check exited with {code}")),
    }
}

pub fn report(error: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
    use windows::core::{PCWSTR, w};
    let message: Vec<u16> = format!("无法准备内置界面。请检查用户目录写入权限及磁盘空间后重试。\n\n{error}")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    // SAFETY: both strings are NUL-terminated and live through the synchronous call.
    unsafe {
        let _ = MessageBoxW(None, PCWSTR(message.as_ptr()), w!("CrimsonRun"), MB_ICONERROR);
    }
}
