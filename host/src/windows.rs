//! Windows-only process setup: the app id and the Job Object that owns Node.

use std::ffi::c_void;

#[repr(C)]
struct BasicLimitInfo {
    _per_process_time: i64,
    _per_job_time: i64,
    limit_flags: u32,
    _min_ws: usize,
    _max_ws: usize,
    _active_procs: u32,
    _affinity: usize,
    _priority: u32,
    _scheduling: u32,
}

#[repr(C)]
struct IoCounters {
    _data: [u64; 6],
}

#[repr(C)]
struct ExtendedLimitInfo {
    basic: BasicLimitInfo,
    _io: IoCounters,
    _mem: [usize; 4],
}

extern "system" {
    fn CreateJobObjectW(attrs: *const c_void, name: *const u16) -> *mut c_void;
    fn SetInformationJobObject(job: *mut c_void, class: u32, info: *const c_void, len: u32) -> i32;
    fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    fn SetCurrentProcessExplicitAppUserModelID(app_id: *const u16) -> i32;
}

/// Sets the taskbar identity of this process to `LeptonJS.<exe name>`.
pub fn set_app_id_from_exe_name() {
    let Some(exe) = std::env::current_exe().ok() else {
        return;
    };
    let Some(stem) = exe.file_stem() else { return };
    let id = format!("LeptonJS.{}", stem.to_string_lossy());
    let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        SetCurrentProcessExplicitAppUserModelID(wide.as_ptr());
    }
}

/// Assigns a child process to a Job Object that kills all children
/// when this (parent) process exits for any reason.
///
/// # Safety
///
/// `child_handle` must be an open process handle.
pub unsafe fn bind_child_to_parent(child_handle: *mut c_void) -> Result<(), String> {
    let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
    if job.is_null() {
        return Err("Failed to create Job Object".into());
    }

    let mut info: ExtendedLimitInfo = std::mem::zeroed();
    info.basic.limit_flags = 0x2000; // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE

    let ok = SetInformationJobObject(
        job,
        9, // JobObjectExtendedLimitInformation
        &info as *const _ as *const c_void,
        std::mem::size_of::<ExtendedLimitInfo>() as u32,
    );
    if ok == 0 {
        return Err("Failed to configure Job Object".into());
    }

    if AssignProcessToJobObject(job, child_handle) == 0 {
        return Err("Failed to assign process to Job Object".into());
    }
    // Intentionally leak the job handle — must stay open for
    // kill-on-close to work. OS cleans up when we exit.
    Ok(())
}
