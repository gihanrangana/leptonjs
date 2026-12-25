#![windows_subsystem = "windows"]

mod bridge;
mod dev;
mod protocol;
mod window;
#[cfg(windows)]
mod windows;

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use tao::event_loop::EventLoopBuilder;

use crate::protocol::HostCommand;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Makes the child die with the host.
fn bind_to_host(_child: &Child) {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        unsafe {
            let _ = windows::bind_child_to_parent(_child.as_raw_handle() as _);
        }
    }
}

fn main() {
    if let Some(args) = dev::requested() {
        match dev::run(args) {
            Ok(code) => std::process::exit(code),
            Err(err) => {
                eprintln!("lepton-host: {err}");
                std::process::exit(1);
            }
        }
    }

    if let Err(err) = run() {
        show_error(&err);
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    // Set AUMID on the host process
    #[cfg(windows)]
    windows::set_app_id_from_exe_name();

    let (install_dir, runtime_dir) = install_paths()?;
    let launcher = install_dir.join("app").join("launcher.cjs");
    if !launcher.is_file() {
        return Err(format!("Launcher not found:\n{}", launcher.display()));
    }

    let node = resolve_node(&runtime_dir)?;
    let app_name = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "LeptonJS".to_string());
    let log_path = host_log_path(&app_name)?;
    let log = File::create(&log_path)
        .map_err(|e| format!("Could not write {}:\n{e}", log_path.display()))?;
    let log_err = log
        .try_clone()
        .map_err(|e| format!("Could not clone log handle:\n{e}"))?;

    let mut cmd = Command::new(&node);
    cmd.env_remove("NODE_OPTIONS");
    cmd.arg(&launcher)
        .args(std::env::args_os().skip(1))
        .current_dir(&install_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err));

    // Pass AUMID to child so Node process can set the same ID
    if let Some(stem) = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
    {
        cmd.env("LEPTON_APP_ID", format!("LeptonJS.{stem}"));
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    // Windows live on this thread. Node asks for them over the bridge.
    let mut event_loop = EventLoopBuilder::<HostCommand>::with_user_event().build();
    let status = bridge::run(&mut event_loop, &mut cmd, bind_to_host)?;

    if status.success() {
        return Ok(());
    }

    let code = status
        .code()
        .map(|c| format!("code {c}"))
        .unwrap_or_else(|| "a signal".into());
    Err(format!(
        "The app exited with {code}.\n\nDetails: {}",
        log_path.display()
    ))
}

fn host_log_path(app_name: &str) -> Result<PathBuf, String> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("TEMP").map(PathBuf::from))
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join("LeptonJS").join(app_name);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create log directory:\n{e}"))?;
    Ok(dir.join("lepton-host.log"))
}

fn install_paths() -> Result<(PathBuf, PathBuf), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let runtime_dir = exe
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "Could not resolve runtime directory.".to_string())?;
    let install_dir = runtime_dir
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "Could not resolve install directory.".to_string())?;
    Ok((install_dir, runtime_dir))
}

fn resolve_node(runtime_dir: &Path) -> Result<PathBuf, String> {
    // Try branded name: {AppName}-runtime.exe (matches packager output)
    if let Some(stem) = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
    {
        let branded = runtime_dir.join(format!(
            "{stem}-runtime{}",
            if cfg!(windows) { ".exe" } else { "" }
        ));
        if branded.is_file() {
            return Ok(branded);
        }
    }

    // Fallback: plain node.exe (dev or unbundled)
    let bundled = runtime_dir.join(if cfg!(windows) { "node.exe" } else { "node" });
    if bundled.is_file() {
        return Ok(bundled);
    }
    which_node().ok_or_else(|| {
        format!(
            "Node.js not found.\nLooked for:\n{}\nand `node` on PATH.",
            bundled.display()
        )
    })
}

fn which_node() -> Option<PathBuf> {
    let name = if cfg!(windows) { "node.exe" } else { "node" };
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths).find_map(|dir| {
            let p = dir.join(name);
            p.is_file().then_some(p)
        })
    })
}

fn show_error(message: &str) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

        let title = std::env::current_exe()
            .ok()
            .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "App".into());
        let text = wide(message);
        let caption = wide(&title);
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                caption.as_ptr(),
                MB_OK | MB_ICONERROR,
            );
        }
    }

    #[cfg(not(windows))]
    eprintln!("{message}");
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
