use eframe::egui::{Context, Id, Pos2, Rect, pos2, vec2};
use std::{
    collections::HashSet,
    iter, mem, ptr,
    sync::OnceLock,
};
use windows_sys::Win32::{
    Foundation::*,
    System::{
        Diagnostics::ToolHelp::*,
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject, TerminateJobObject,
        },
        Threading::{CreateMutexW, OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE},
    },
    UI::WindowsAndMessaging::*,
};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(iter::once(0)).collect()
}

static CHILD_PROCESS_JOB: OnceLock<isize> = OnceLock::new();

/// Create a Windows Job Object to own every external helper process.
/// Explicitly assigned helpers (and any descendants they create) are terminated
/// together when VRCLT exits.
pub fn init_child_process_job() -> std::io::Result<()> {
    unsafe {
        let job = CreateJobObjectW(ptr::null(), ptr::null());
        if job.is_null() {
            return Err(std::io::Error::last_os_error());
        }

        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &limits as *const _ as *const _,
            mem::size_of_val(&limits) as u32,
        ) == 0
        {
            let error = std::io::Error::last_os_error();
            CloseHandle(job);
            return Err(error);
        }

        if CHILD_PROCESS_JOB.set(job as isize).is_err() {
            CloseHandle(job);
        }
    }
    Ok(())
}

/// Assign a newly spawned helper to VRCLT's private Job Object.
pub fn assign_child_process(pid: u32) -> std::io::Result<()> {
    let Some(job) = CHILD_PROCESS_JOB.get() else {
        return Ok(());
    };
    unsafe {
        let process = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
        if process.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let assigned = AssignProcessToJobObject(*job as HANDLE, process);
        let error = (assigned == 0).then(std::io::Error::last_os_error);
        CloseHandle(process);
        if let Some(error) = error {
            return Err(error);
        }
    }
    Ok(())
}

/// Stop all helper processes now, before Tokio shuts down its blocking workers.
pub fn terminate_child_processes() {
    if let Some(job) = CHILD_PROCESS_JOB.get() {
        unsafe {
            TerminateJobObject(*job as HANDLE, 1);
        }
    }
}
fn console_window_id() -> Id {
    Id::new("native_console_hwnd")
}
pub fn register_console(cc: &eframe::CreationContext<'_>) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if let Ok(RawWindowHandle::Win32(handle)) = cc.window_handle().map(|w| w.as_raw()) {
        cc.egui_ctx
            .data_mut(|d| d.insert_temp(console_window_id(), handle.hwnd.get()));
    }
}
pub fn wake_console(ctx: &Context) {
    ctx.request_repaint();
    // A hidden/minimized eframe viewport may be asleep. Queue a harmless native
    // message so the winit message pump wakes and can consume the pending action.
    if let Some(raw) = ctx.data(|d| d.get_temp::<isize>(console_window_id())) {
        let hwnd = raw as HWND;
        unsafe {
            if IsWindow(hwnd) != 0 {
                PostMessageW(hwnd, WM_NULL, 0, 0);
                if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
                    PostMessageW(hwnd, WM_PAINT, 0, 0);
                }
            }
        }
    }
}
pub fn restore_console(ctx: &Context) {
    ctx.request_repaint();
    if let Some(raw) = ctx.data(|d| d.get_temp::<isize>(console_window_id())) {
        let hwnd = raw as HWND;
        unsafe {
            if IsWindow(hwnd) != 0 {
                // Restore also shows a window hidden by the close-to-tray action.
                ShowWindow(hwnd, SW_RESTORE);
                SetForegroundWindow(hwnd);
                PostMessageW(hwnd, WM_NULL, 0, 0);
            }
        }
    }
}
pub fn console_size() -> [f32; 2] {
    let area = primary_work_area();
    [
        (area.width() - 20.).clamp(780., 980.),
        (area.height() - 24.).clamp(540., 828.),
    ]
}
fn monitor_area(monitor: windows_sys::Win32::Graphics::Gdi::HMONITOR) -> Option<(Rect, f32)> {
    use windows_sys::Win32::{Graphics::Gdi::*, UI::HiDpi::*};
    unsafe {
        let mut info: MONITORINFO = mem::zeroed();
        info.cbSize = mem::size_of::<MONITORINFO>() as u32;
        let (mut dx, mut dy) = (96, 96);
        if GetMonitorInfoW(monitor, &mut info) == 0
            || GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) != 0
        {
            return None;
        }
        let work = info.rcWork;
        let point = |x, y| {
            pos2(
                x as f32 * 96. / dx.max(1) as f32,
                y as f32 * 96. / dy.max(1) as f32,
            )
        };
        Some((
            Rect::from_min_max(point(work.left, work.top), point(work.right, work.bottom)),
            dx.max(1) as f32 / 96.,
        ))
    }
}
pub fn primary_work_area() -> Rect {
    use windows_sys::Win32::Graphics::Gdi::*;
    let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    monitor_area(monitor)
        .map(|(area, _)| area)
        .unwrap_or_else(|| Rect::from_min_size(Pos2::ZERO, vec2(1280., 736.)))
}
pub fn overlay_work_area(center: Pos2) -> (Rect, f32) {
    use windows_sys::Win32::Graphics::Gdi::*;
    unsafe extern "system" fn visit(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> i32 {
        let (center, found) = unsafe { &mut *(data as *mut (Pos2, Option<(Rect, f32)>)) };
        if let Some(area) = monitor_area(monitor).filter(|(r, _)| r.contains(*center)) {
            *found = Some(area);
            return 0;
        }
        1
    }
    let mut search = (center, None::<(Rect, f32)>);
    unsafe {
        EnumDisplayMonitors(
            ptr::null_mut(),
            ptr::null(),
            Some(visit),
            &mut search as *mut _ as LPARAM,
        )
    };
    search.1.unwrap_or_else(|| (primary_work_area(), 1.))
}
pub struct Handle(pub HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
pub fn single_instance(name: &str, focus_existing: bool) -> std::io::Result<Option<Handle>> {
    unsafe {
        let h = CreateMutexW(ptr::null(), 0, wide(name).as_ptr());
        if h.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let duplicate = GetLastError() == ERROR_ALREADY_EXISTS;
        let handle = Handle(h);
        if duplicate {
            let hwnd = FindWindowW(ptr::null(), wide("VRCLT").as_ptr());
            if focus_existing && !hwnd.is_null() {
                ShowWindow(hwnd, SW_RESTORE);
                SetForegroundWindow(hwnd);
            }
            return Ok(None);
        }
        Ok(Some(handle))
    }
}
pub fn process_id(target: &str) -> Option<u32> {
    let target = target.trim().to_ascii_lowercase();
    if target.is_empty() {
        return None;
    }
    let name = if target.ends_with(".exe") {
        target
    } else {
        format!("{target}.exe")
    };
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return None;
        }
        let h = Handle(snapshot);
        let mut entry: PROCESSENTRY32W = mem::zeroed();
        entry.dwSize = mem::size_of_val(&entry) as u32;
        let mut ok = Process32FirstW(h.0, &mut entry);
        let mut matches = Vec::new();
        while ok != 0 {
            let n = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            if String::from_utf16_lossy(&entry.szExeFile[..n]).eq_ignore_ascii_case(&name) {
                matches.push((entry.th32ProcessID, entry.th32ParentProcessID));
            }
            ok = Process32NextW(h.0, &mut entry);
        }
        let ids: HashSet<_> = matches.iter().map(|x| x.0).collect();
        matches
            .iter()
            .filter(|x| !ids.contains(&x.1))
            .max_by_key(|x| matches.iter().filter(|p| p.1 == x.0).count())
            .map(|x| x.0)
    }
}
pub fn locale() -> String {
    let mut buf = [0u16; 85];
    unsafe {
        windows_sys::Win32::Globalization::GetUserDefaultLocaleName(buf.as_mut_ptr(), 85);
    }
    String::from_utf16_lossy(&buf)
        .split(['-', '\0'])
        .next()
        .unwrap_or("en")
        .into()
}
