use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::process::{Command, Output};
use std::ptr;
use std::sync::{Mutex, OnceLock, mpsc};

/// Windows creation flag to prevent console windows from flashing during background operations.
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const WM_POWERBROADCAST: u32 = 0x0218;
const PBT_APMSUSPEND: usize = 0x0004;
const PBT_APMRESUMESUSPEND: usize = 0x0007;
const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;
const HWND_MESSAGE: isize = -3;
const DEVICE_NOTIFY_WINDOW_HANDLE: u32 = 0;
const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;

const TOKEN_QUERY: u32 = 0x0008;
const TOKEN_ELEVATION_CLASS: u32 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerEvent {
    Suspend,
    ResumeAutomatic,
    ResumeSuspend,
}

static POWER_TX: OnceLock<Mutex<Option<mpsc::Sender<PowerEvent>>>> = OnceLock::new();

#[repr(C)]
struct WndClassExW {
    cb_size: u32,
    style: u32,
    lpfn_wnd_proc: Option<unsafe extern "system" fn(isize, u32, usize, isize) -> isize>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: isize,
    h_icon: isize,
    h_cursor: isize,
    hbr_background: isize,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
    h_icon_sm: isize,
}

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct Msg {
    hwnd: isize,
    message: u32,
    w_param: usize,
    l_param: isize,
    time: u32,
    pt: Point,
    l_private: u32,
}

#[repr(C)]
struct TokenElevation {
    token_is_elevated: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(lp_module_name: *const u16) -> isize;
    fn GetCurrentProcess() -> isize;
    fn CloseHandle(h_object: isize) -> i32;
    fn GetLastError() -> u32;
    fn LoadLibraryA(lp_lib_file_name: *const u8) -> isize;
    fn GetProcAddress(h_module: isize, lp_proc_name: *const u8) -> *const c_void;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassExW(lpwcx: *const WndClassExW) -> u16;
    fn CreateWindowExW(
        dw_ex_style: u32,
        lp_class_name: *const u16,
        lp_window_name: *const u16,
        dw_style: u32,
        x: i32,
        y: i32,
        n_width: i32,
        n_height: i32,
        h_wnd_parent: isize,
        h_menu: isize,
        h_instance: isize,
        lp_param: *const c_void,
    ) -> isize;
    fn GetMessageW(
        lp_msg: *mut Msg,
        h_wnd: isize,
        w_msg_filter_min: u32,
        w_msg_filter_max: u32,
    ) -> i32;
    fn TranslateMessage(lp_msg: *const Msg) -> i32;
    fn DispatchMessageW(lp_msg: *const Msg) -> isize;
    fn DefWindowProcW(h_wnd: isize, msg: u32, w_param: usize, l_param: isize) -> isize;
    fn DestroyWindow(h_wnd: isize) -> i32;
    fn UnregisterClassW(lp_class_name: *const u16, h_instance: isize) -> i32;
    fn RegisterSuspendResumeNotification(recipient: isize, flags: u32) -> isize;
    fn UnregisterSuspendResumeNotification(handle: isize) -> i32;
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn power_wnd_proc(
    hwnd: isize,
    msg: u32,
    w_param: usize,
    l_param: isize,
) -> isize {
    if msg == WM_POWERBROADCAST {
        let ev = match w_param {
            PBT_APMSUSPEND => Some(PowerEvent::Suspend),
            PBT_APMRESUMEAUTOMATIC => Some(PowerEvent::ResumeAutomatic),
            PBT_APMRESUMESUSPEND => Some(PowerEvent::ResumeSuspend),
            _ => None,
        };
        if let Some(event) = ev
            && let Some(lock) = POWER_TX.get()
            && let Ok(guard) = lock.lock()
            && let Some(tx) = guard.as_ref()
        {
            let _ = tx.send(event);
        }
        return 1; // TRUE per Win32 WM_POWERBROADCAST specification
    }
    unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) }
}

// Dropping the sender also tells watch to fall back to polling on startup failure.
struct ListenerGuard;

impl Drop for ListenerGuard {
    fn drop(&mut self) {
        if let Some(lock) = POWER_TX.get()
            && let Ok(mut guard) = lock.lock()
        {
            guard.take();
        }
    }
}

/// Single listener for the process. Message-only windows need explicit registration.
pub fn spawn_power_listener() -> mpsc::Receiver<PowerEvent> {
    spawn_listener_with_ready(|_| {})
}

fn spawn_listener_with_ready(
    ready: impl FnOnce(isize) + Send + 'static,
) -> mpsc::Receiver<PowerEvent> {
    let (tx, rx) = mpsc::channel();
    let lock = POWER_TX.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = lock.lock() {
        *guard = Some(tx);
    }

    std::thread::spawn(move || unsafe {
        let _guard = ListenerGuard;
        let h_instance = GetModuleHandleW(ptr::null());
        let class_name = to_wide_null("DeskBridgePowerBroadcastClass");
        let window_name = to_wide_null("DeskBridgePowerBroadcastWindow");

        let wc = WndClassExW {
            cb_size: std::mem::size_of::<WndClassExW>() as u32,
            style: 0,
            lpfn_wnd_proc: Some(power_wnd_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance,
            h_icon: 0,
            h_cursor: 0,
            hbr_background: 0,
            lpsz_menu_name: ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
            h_icon_sm: 0,
        };

        let registered_class = RegisterClassExW(&wc) != 0;
        if !registered_class && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return;
        }
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            window_name.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            0,
            h_instance,
            ptr::null(),
        );

        if hwnd == 0 {
            if registered_class {
                UnregisterClassW(class_name.as_ptr(), h_instance);
            }
            return;
        }
        let notification = RegisterSuspendResumeNotification(hwnd, DEVICE_NOTIFY_WINDOW_HANDLE);
        if notification == 0 {
            DestroyWindow(hwnd);
            if registered_class {
                UnregisterClassW(class_name.as_ptr(), h_instance);
            }
            return;
        }

        ready(hwnd);
        let mut msg: Msg = std::mem::zeroed();
        while GetMessageW(&mut msg, hwnd, 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        UnregisterSuspendResumeNotification(notification);
        DestroyWindow(hwnd);
        if registered_class {
            UnregisterClassW(class_name.as_ptr(), h_instance);
        }
    });

    rx
}

#[test]
fn registers_listener_and_delivers_synthetic_resume() {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SendMessageW(hwnd: isize, msg: u32, w_param: usize, l_param: isize) -> isize;
        fn PostQuitMessage(exit_code: i32);
    }
    let rx = spawn_listener_with_ready(|hwnd| unsafe {
        SendMessageW(hwnd, WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC, 0);
        PostQuitMessage(0);
    });
    let timeout = std::time::Duration::from_secs(5);
    assert_eq!(rx.recv_timeout(timeout), Ok(PowerEvent::ResumeAutomatic));
    assert_eq!(
        rx.recv_timeout(timeout),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
}

/// Native Win32 privilege check using `OpenProcessToken` + `GetTokenInformation(TokenElevation)`
/// resolved dynamically from `advapi32.dll` (works across MSVC, GNU, and self-contained gnullvm toolchains).
pub fn is_elevated() -> bool {
    type OpenProcessTokenFn = unsafe extern "system" fn(isize, u32, *mut isize) -> i32;
    type GetTokenInformationFn =
        unsafe extern "system" fn(isize, u32, *mut c_void, u32, *mut u32) -> i32;

    unsafe {
        let advapi = LoadLibraryA(c"advapi32.dll".as_ptr().cast::<u8>());
        if advapi == 0 {
            return false;
        }
        let open_ptr = GetProcAddress(advapi, c"OpenProcessToken".as_ptr().cast::<u8>());
        let info_ptr = GetProcAddress(advapi, c"GetTokenInformation".as_ptr().cast::<u8>());
        if open_ptr.is_null() || info_ptr.is_null() {
            return false;
        }
        let open_process_token: OpenProcessTokenFn = std::mem::transmute(open_ptr);
        let get_token_information: GetTokenInformationFn = std::mem::transmute(info_ptr);

        let mut token: isize = 0;
        if open_process_token(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevation = TokenElevation {
            token_is_elevated: 0,
        };
        let mut ret_len: u32 = 0;
        let ok = get_token_information(
            token,
            TOKEN_ELEVATION_CLASS,
            (&mut elevation as *mut TokenElevation).cast::<c_void>(),
            std::mem::size_of::<TokenElevation>() as u32,
            &mut ret_len,
        );
        CloseHandle(token);
        ok != 0 && elevation.token_is_elevated != 0
    }
}

/// Run an executable silently with `CREATE_NO_WINDOW`.
pub fn run_hidden(program: &str, args: &[&str]) -> Result<Output, String> {
    Command::new(program)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("执行 {program} 失败: {e}"))
}

/// Run a Windows PowerShell snippet silently with forced UTF-8 console output.
pub fn run_powershell(script: &str) -> Result<(bool, String, String), String> {
    let wrapped = format!(
        "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; $OutputEncoding = [System.Text.Encoding]::UTF8; {script}"
    );
    let out = run_hidden(
        "powershell.exe",
        &["-NoProfile", "-NonInteractive", "-Command", &wrapped],
    )?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Ok((out.status.success(), stdout, stderr))
}
