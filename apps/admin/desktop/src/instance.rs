//! Single-instance guard and activation of the already running admin window.

pub const WINDOW_TITLE: &str = "UnityBuildTool 管理端";

pub struct InstanceGuard {
    _inner: platform::Guard,
}

/// Tries to become the one primary admin process.
///
/// `Ok(Some(guard))` means this process owns the instance and must keep the
/// guard alive until exit. `Ok(None)` means another instance is already
/// running and should be activated with [`activate_existing`].
pub fn acquire() -> Result<Option<InstanceGuard>, String> {
    platform::acquire().map(|guard| guard.map(|inner| InstanceGuard { _inner: inner }))
}

/// Brings the existing admin window back from hidden-to-tray or minimized.
///
/// Returns `false` when no window could be located before the timeout.
pub fn activate_existing() -> bool {
    platform::activate_existing()
}

#[cfg(windows)]
mod platform {
    use std::{
        ptr,
        time::{Duration, Instant},
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, GetLastError, BOOL, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM},
        System::Threading::{
            AttachThreadInput, CreateMutexW, GetCurrentThreadId, OpenProcess,
            QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
        },
        UI::WindowsAndMessaging::{
            BringWindowToTop, EnumWindows, GetForegroundWindow, GetWindowTextLengthW,
            GetWindowTextW, GetWindowThreadProcessId, IsIconic, SetForegroundWindow, ShowWindow,
            SW_RESTORE, SW_SHOW,
        },
    };

    use super::WINDOW_TITLE;

    // `Local\` keeps one instance per Windows logon session, matching the
    // per-user configuration directory used by the app.
    const MUTEX_NAME: &str = "Local\\UnityBuildTool.Admin.SingleInstance.v1";
    const ACTIVATE_TIMEOUT: Duration = Duration::from_secs(15);
    const ACTIVATE_RETRY: Duration = Duration::from_millis(100);

    pub struct Guard {
        handle: HANDLE,
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                unsafe {
                    CloseHandle(self.handle);
                }
            }
        }
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub(super) fn acquire_named(name: &str) -> Result<Option<Guard>, String> {
        let name = wide(name);
        let handle = unsafe { CreateMutexW(ptr::null(), 0, name.as_ptr()) };
        if handle.is_null() {
            return Err(format!(
                "创建单实例锁失败: {}",
                std::io::Error::last_os_error()
            ));
        }
        let already_running = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if already_running {
            unsafe {
                CloseHandle(handle);
            }
            return Ok(None);
        }
        Ok(Some(Guard { handle }))
    }

    pub(super) fn acquire() -> Result<Option<Guard>, String> {
        acquire_named(MUTEX_NAME)
    }

    pub(super) fn activate_existing() -> bool {
        let title = wide(WINDOW_TITLE);
        let executable = std::env::current_exe()
            .ok()
            .map(|path| normalize_path(&path.to_string_lossy()))
            .unwrap_or_default();
        let deadline = Instant::now() + ACTIVATE_TIMEOUT;
        loop {
            // The primary process may still be creating its viewport right
            // after acquiring the mutex, so retry briefly until it exists.
            let window = find_window(&title, &executable);
            if !window.is_null() {
                unsafe {
                    bring_to_front(window);
                }
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(ACTIVATE_RETRY);
        }
    }

    fn normalize_path(path: &str) -> String {
        path.strip_prefix(r"\\?\")
            .unwrap_or(path)
            .replace('/', "\\")
            .to_ascii_lowercase()
    }

    struct WindowSearch<'a> {
        title: &'a [u16],
        executable: &'a str,
        found: HWND,
    }

    /// Finds the admin window owned by the process running this same
    /// executable. This avoids activating another build that happens to use
    /// the same window title.
    fn find_window(title: &[u16], executable: &str) -> HWND {
        let mut search = WindowSearch {
            title,
            executable,
            found: ptr::null_mut(),
        };
        unsafe {
            EnumWindows(
                Some(enum_window),
                &mut search as *mut WindowSearch<'_> as isize as LPARAM,
            );
        }
        search.found
    }

    unsafe extern "system" fn enum_window(window: HWND, lparam: LPARAM) -> BOOL {
        let search = &mut *(lparam as *mut WindowSearch<'_>);
        if search.executable.is_empty() {
            return 1;
        }
        let title_length = GetWindowTextLengthW(window);
        let expected_length = search.title.len().saturating_sub(1);
        if title_length <= 0 || title_length as usize != expected_length {
            return 1;
        }
        let mut title = vec![0u16; title_length as usize + 1];
        let copied = GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32);
        if copied != title_length
            || &title[..title_length as usize] != &search.title[..expected_length]
        {
            return 1;
        }

        let mut process_id = 0u32;
        GetWindowThreadProcessId(window, &mut process_id);
        if process_id == 0 {
            return 1;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id);
        if process.is_null() {
            return 1;
        }
        let mut path = [0u16; 1024];
        let mut path_length = path.len() as u32;
        let read = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut path_length);
        CloseHandle(process);
        if read == 0 {
            return 1;
        }
        let image = String::from_utf16_lossy(&path[..path_length as usize]);
        if normalize_path(&image) == search.executable {
            search.found = window;
            return 0;
        }
        1
    }

    unsafe fn bring_to_front(window: HWND) {
        // The process launched by the user normally has foreground permission,
        // but explicitly share the foreground thread's input state so the
        // existing window is activated reliably from minimized or tray-hidden.
        let current_thread = GetCurrentThreadId();
        let foreground = GetForegroundWindow();
        let foreground_thread = if foreground.is_null() {
            0
        } else {
            GetWindowThreadProcessId(foreground, ptr::null_mut())
        };
        let target_thread = GetWindowThreadProcessId(window, ptr::null_mut());
        let attached_foreground = foreground_thread != 0
            && foreground_thread != current_thread
            && AttachThreadInput(current_thread, foreground_thread, 1) != 0;
        let attached_target = target_thread != 0
            && target_thread != current_thread
            && target_thread != foreground_thread
            && AttachThreadInput(current_thread, target_thread, 1) != 0;

        // SW_RESTORE un-minimizes, SW_SHOW brings a tray-hidden window back.
        // The primary app notices the regained focus and updates its state.
        if IsIconic(window) != 0 {
            ShowWindow(window, SW_RESTORE);
        } else {
            ShowWindow(window, SW_SHOW);
        }
        BringWindowToTop(window);
        SetForegroundWindow(window);
        if attached_target {
            AttachThreadInput(current_thread, target_thread, 0);
        }
        if attached_foreground {
            AttachThreadInput(current_thread, foreground_thread, 0);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::time::{SystemTime, UNIX_EPOCH};

        #[test]
        fn second_acquire_is_rejected_until_primary_guard_is_dropped() {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let name = format!(
                "Local\\UnityBuildTool.Admin.Test.{}.{}",
                std::process::id(),
                unique
            );

            let first = acquire_named(&name).unwrap().expect("first instance");
            assert!(acquire_named(&name).unwrap().is_none());
            assert!(acquire_named(&name).unwrap().is_none());

            drop(first);
            let again = acquire_named(&name)
                .unwrap()
                .expect("mutex is released after the primary exits");
            drop(again);
        }
    }
}

#[cfg(unix)]
mod platform {
    use std::{
        fs::{File, OpenOptions},
        os::fd::AsRawFd,
    };

    pub struct Guard {
        _file: File,
    }

    pub(super) fn acquire() -> Result<Option<Guard>, String> {
        let path = std::env::temp_dir().join(format!("unitybuildtool-admin-{}.lock", unsafe {
            libc::getuid()
        }));
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(&path)
            .map_err(|error| format!("打开单实例锁文件失败 {}: {error}", path.display()))?;
        let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if result != 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::WouldBlock {
                return Ok(None);
            }
            return Err(format!("创建单实例锁失败: {error}"));
        }
        Ok(Some(Guard { _file: file }))
    }

    pub(super) fn activate_existing() -> bool {
        false
    }
}

#[cfg(not(any(windows, unix)))]
mod platform {
    pub struct Guard;

    pub(super) fn acquire() -> Result<Option<Guard>, String> {
        Ok(Some(Guard))
    }

    pub(super) fn activate_existing() -> bool {
        false
    }
}
