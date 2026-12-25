//! Dev mode: `lepton-host --lepton-dev <program> [args...]`.
//!
//! Runs a Node command under the host, so `leptonjs dev` uses the same window loop as a
//! packaged app. Output goes to the caller and the child's exit code is passed back.

use std::ffi::OsString;
use std::process::Command;

use tao::event_loop::EventLoopBuilder;

use crate::bridge;
use crate::protocol::HostCommand;

const DEV_FLAG: &str = "--lepton-dev";

/// Returns the command to wrap, or `None` for a normal start.
///
/// A packaged app never enters dev mode, so its executable cannot be used to run
/// other programs.
pub fn requested() -> Option<Vec<OsString>> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != DEV_FLAG {
        return None;
    }

    let (install_dir, _) = crate::install_paths().ok()?;
    if install_dir.join("app").join("launcher.cjs").is_file() {
        return None;
    }

    Some(args.collect())
}

/// Runs the command and returns its exit code.
pub fn run(args: Vec<OsString>) -> Result<i32, String> {
    let mut args = args.into_iter();
    let program = args
        .next()
        .ok_or_else(|| format!("{DEV_FLAG} needs a program to run."))?;

    let mut command = Command::new(program);
    command.args(args);

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(crate::CREATE_NO_WINDOW);
    }

    // WebView2 puts its profile beside the executable by default, which here is inside the
    // installed CLI package.
    #[cfg(windows)]
    if let Some(base) = std::env::var_os("LOCALAPPDATA") {
        let profile = std::path::Path::new(&base)
            .join("LeptonJS")
            .join("dev-webview");
        std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", profile);
    }

    let mut event_loop = EventLoopBuilder::<HostCommand>::with_user_event().build();
    let status = bridge::run(&mut event_loop, &mut command, crate::bind_to_host)?;

    Ok(status.code().unwrap_or(1))
}
