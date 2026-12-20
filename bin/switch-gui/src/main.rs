// Vive Pro 2 Driver Switcher — a small raw-Win32 GUI (no WinForms, no PowerShell UI).
//
// Mirrors dist/switch-gui.ps1: swap the active SteamVR `viveVR` driver between the
// Vive Pro 2 replacement driver and HTC's viveVR driver, toggling the HTC "VIVE
// Runtime Service" along the way. Both drivers stay on disk; a switch only changes
// SteamVR's registration (via vrpathreg) and the service state.
//
// It can also set the HMD resolution mode (`vivepro2.resolution` in
// steamvr.vrsettings) as a recovery path when the headset is stuck at a mode that
// does not display. SteamVR is only stopped when it is actually running, and the
// user is warned before it is stopped; the new mode is applied by the runtime at
// its next start (nothing is ever launched by this GUI).
//
// The GUI itself is raw Win32. The HTC service *write* (disable/enable) is delegated
// to the already-verified dist/vive-runtime.ps1 (shipped next to this exe) so there
// is a single source of truth shared with the installer/uninstaller; service *state*
// is read natively for the status panel.
#![windows_subsystem = "windows"]

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HWND, HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetStockObject, HBRUSH, UpdateWindow, DEFAULT_GUI_FONT, WHITE_BRUSH,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
use windows::Win32::System::Services::{
    CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceConfigW, QueryServiceStatus,
    QUERY_SERVICE_CONFIGW, SERVICE_QUERY_CONFIG, SERVICE_QUERY_STATUS, SERVICE_STATUS,
    SC_MANAGER_CONNECT,
};
use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
use windows::Win32::UI::Shell::{IsUserAnAdmin, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::*;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

const SERVICE_NAME: &str = "VIVE Runtime Service";
const ID_REFRESH: i32 = 101;
const ID_VIVE: i32 = 102;
const ID_HTC: i32 = 103;
const ID_RES: i32 = 104;
const CREATE_NO_WINDOW: u32 = 0x08000000;

/// The six HMD modes the driver understands (`vivepro2.resolution` = index):
/// label + whether it is a DSC mode (4/5).
const MODES: [(&str, bool); 6] = [
    ("2448x1224 @ 90 Hz", false),
    ("2448x1224 @ 120 Hz", false),
    ("3264x1632 @ 90 Hz", false),
    ("3680x1836 @ 90 Hz", false),
    ("4896x2448 @ 90 Hz", true),
    ("4896x2448 @ 120 Hz", true),
];

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn hinstance() -> HINSTANCE {
    HINSTANCE(unsafe { GetModuleHandleW(None).expect("GetModuleHandleW") }.0)
}

/// Absolute path of the running executable.
fn module_filename() -> PathBuf {
    let mut buf = vec![0u16; 1024];
    let len = unsafe { GetModuleFileNameW(None, &mut buf) };
    if len == 0 {
        return PathBuf::from("switch-gui.exe");
    }
    let w: Vec<u16> = buf[..len as usize].to_vec();
    PathBuf::from(String::from_utf16_lossy(&w))
}

/// A `Command` that will not flash a console window (these are console tools).
fn hidden(program: impl AsRef<OsStr>) -> Command {
    use std::os::windows::process::CommandExt;
    let mut c = Command::new(program);
    c.creation_flags(CREATE_NO_WINDOW);
    c
}

fn utf16_to_string(arr: &[u16]) -> String {
    let end = arr.iter().position(|&c| c == 0).unwrap_or(arr.len());
    String::from_utf16_lossy(&arr[..end])
}

fn path_eq(a: &Path, b: &Path) -> bool {
    let ca = std::fs::canonicalize(a).unwrap_or_else(|_| a.to_path_buf());
    let cb = std::fs::canonicalize(b).unwrap_or_else(|_| b.to_path_buf());
    ca.to_string_lossy().eq_ignore_ascii_case(&cb.to_string_lossy())
}

fn start_type_name(v: u32) -> &'static str {
    match v {
        1 => "Manual",
        2 => "Automatic",
        3 => "Automatic (Delayed)",
        4 => "Disabled",
        _ => "?",
    }
}

// ---------------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------------

struct Paths {
    /// Install directory (the folder this exe lives in; holds the driver + manifest).
    target: PathBuf,
    vrpathreg: PathBuf,
    htc_driver: PathBuf,
    runtime_script: PathBuf,
    manifest: PathBuf,
    /// SteamVR's settings file (`vivepro2.resolution` lives here).
    vrsettings: PathBuf,
}

fn discover_paths() -> Paths {
    let exe = module_filename();
    let target = exe
        .parent()
        .unwrap_or(Path::new("."))
        .to_path_buf();
    let pf86 = std::env::var("ProgramFiles(x86)")
        .unwrap_or_else(|_| r"C:\Program Files (x86)".to_string());
    let steamvr = Path::new(&pf86)
        .join("Steam")
        .join("steamapps")
        .join("common")
        .join("SteamVR");
    let steamvr_parent = steamvr
        .parent()
        .unwrap_or(Path::new(&pf86))
        .to_path_buf();
    let htc_driver = steamvr_parent
        .join("VIVEDriver")
        .join("App")
        .join("ViveVRRuntime")
        .join("ViveVR_openvr_driver")
        .join("ViveVR");
    let vrpathreg = steamvr.join("bin").join("win64").join("vrpathreg.exe");
    let runtime_script = target.join("vive-runtime.ps1");
    let manifest = target.join("driver.vrdrivermanifest");
    let vrsettings = Path::new(&pf86)
        .join("Steam")
        .join("config")
        .join("steamvr.vrsettings");
    Paths {
        target,
        vrpathreg,
        htc_driver,
        runtime_script,
        manifest,
        vrsettings,
    }
}

// ---------------------------------------------------------------------------
// Driver / service / process logic (no GUI)
// ---------------------------------------------------------------------------

/// Parse `vrpathreg show` for registered `viveVR` driver paths.
fn get_vive_drivers(paths: &Paths) -> Vec<String> {
    let mut drivers = Vec::new();
    if !paths.vrpathreg.exists() {
        return drivers;
    }
    if let Ok(out) = hidden(&paths.vrpathreg).arg("show").output() {
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            if let Some(idx) = line.find(':') {
                let key = line[..idx].trim();
                if key.eq_ignore_ascii_case("vivevr") {
                    let p = line[idx + 1..].trim();
                    if !p.is_empty() {
                        drivers.push(p.to_string());
                    }
                }
            }
        }
    }
    drivers
}

/// Enumerate the SteamVR processes (vrserver / vrcompositor / vrstartup).
fn steamvr_processes() -> Vec<(String, u32)> {
    let mut found = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if let Ok(snap) = snap {
            let mut entry = PROCESSENTRY32W::default();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut ok = Process32FirstW(snap, &mut entry).is_ok();
            while ok {
                let name = utf16_to_string(&entry.szExeFile);
                let lower = name.to_lowercase();
                let base = lower.strip_suffix(".exe").unwrap_or(lower.as_str());
                if base == "vrserver" || base == "vrcompositor" || base == "vrstartup" {
                    found.push((name, entry.th32ProcessID));
                }
                ok = Process32NextW(snap, &mut entry).is_ok();
            }
            let _ = CloseHandle(snap);
        }
    }
    found
}

/// True when at least one SteamVR process is running.
fn steamvr_is_running() -> bool {
    !steamvr_processes().is_empty()
}

/// Stop SteamVR (vrserver / vrcompositor / vrstartup) so the driver swap is clean.
fn stop_steamvr() -> Vec<String> {
    let mut log = Vec::new();
    for (name, pid) in steamvr_processes() {
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, pid) {
                let _ = TerminateProcess(h, 1);
                let _ = CloseHandle(h);
                log.push(format!("stopped SteamVR process {}", name));
            }
        }
    }
    if log.is_empty() {
        log.push("SteamVR was not running.".to_string());
    }
    log
}

/// Remove every registered viveVR driver, then register `want`. Mirrors install.ps1.
fn set_active_driver(paths: &Paths, want: &str) -> Result<Vec<String>, String> {
    let mut log = Vec::new();
    if !paths.vrpathreg.exists() {
        return Err(format!(
            "vrpathreg.exe not found at {}",
            paths.vrpathreg.display()
        ));
    }
    for d in get_vive_drivers(paths) {
        let status = hidden(&paths.vrpathreg)
            .arg("removedriver")
            .arg(&d)
            .status()
            .map_err(|e| format!("failed to run vrpathreg removedriver: {}", e))?;
        if !status.success() {
            return Err(format!(
                "vrpathreg removedriver failed (exit {:?}) for: {}",
                status.code(),
                d
            ));
        }
        log.push(format!("unregistered viveVR: {}", d));
    }
    let status = hidden(&paths.vrpathreg)
        .arg("adddriver")
        .arg(want)
        .status()
        .map_err(|e| format!("failed to run vrpathreg adddriver: {}", e))?;
    if !status.success() {
        return Err(format!(
            "vrpathreg adddriver failed (exit {:?}) for: {}",
            status.code(),
            want
        ));
    }
    log.push(format!("registered viveVR: {}", want));

    let active = get_vive_drivers(paths);
    if active.is_empty() {
        return Err("no viveVR driver is registered after the swap".to_string());
    }
    log.push(format!("active viveVR now: {}", active.join(", ")));
    Ok(log)
}

/// Toggle the HTC VIVE Runtime Service by running vive-runtime.ps1 (shipped beside us).
fn set_htc_service(paths: &Paths, enable: bool) -> Vec<String> {
    let mut log = Vec::new();
    if !paths.runtime_script.exists() {
        log.push(
            "vive-runtime.ps1 not found next to the switcher; skipping service change.".to_string(),
        );
        return log;
    }
    let mut cmd = hidden("powershell.exe");
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]);
    cmd.arg(&paths.runtime_script);
    if enable {
        cmd.arg("-Enable");
    }
    match cmd.status() {
        Ok(status) if status.success() => log.push(format!(
            "VIVE Runtime Service {}.",
            if enable {
                "enabled (Automatic + started)"
            } else {
                "disabled"
            }
        )),
        Ok(status) => log.push(format!("service change failed (exit {:?}).", status.code())),
        Err(e) => log.push(format!("service change failed: {}", e)),
    }
    log
}

struct ServiceState {
    exists: bool,
    running: Option<bool>,
    start_type: Option<u32>,
}

/// Read-only native query of the HTC service (for the status panel).
fn query_service_state() -> ServiceState {
    unsafe {
        let null = PCWSTR(std::ptr::null());
        let mgr = match OpenSCManagerW(null, null, SC_MANAGER_CONNECT) {
            Ok(m) => m,
            Err(_) => {
                return ServiceState {
                    exists: false,
                    running: None,
                    start_type: None,
                }
            }
        };
        let svc_name = wide(SERVICE_NAME);
        let svc = match OpenServiceW(mgr, PCWSTR(svc_name.as_ptr()), SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG)
        {
            Ok(s) => s,
            Err(_) => {
                let _ = CloseServiceHandle(mgr);
                return ServiceState {
                    exists: false,
                    running: None,
                    start_type: None,
                };
            }
        };
        let mut status: SERVICE_STATUS = std::mem::zeroed();
        let running = QueryServiceStatus(svc, &mut status)
            .ok()
            .map(|_| status.dwCurrentState.0 == 4); // 4 == SERVICE_RUNNING
        let mut buf = vec![0u16; 4096];
        let mut needed = 0u32;
        let start_type = QueryServiceConfigW(
            svc,
            Some(buf.as_mut_ptr() as *mut QUERY_SERVICE_CONFIGW),
            (buf.len() * 2) as u32,
            &mut needed,
        )
        .ok()
        .map(|_| {
            let cfg = &*(buf.as_ptr() as *const QUERY_SERVICE_CONFIGW);
            cfg.dwStartType.0
        });
        let _ = CloseServiceHandle(svc);
        let _ = CloseServiceHandle(mgr);
        ServiceState {
            exists: true,
            running,
            start_type,
        }
    }
}

fn run_switch(paths: &Paths, to: &str) -> Result<Vec<String>, String> {
    let mut log = Vec::new();
    if to == "vivepro2" {
        if !paths.manifest.exists() {
            return Err(format!(
                "Vive Pro 2 driver is not installed at {}. Run the installer first.",
                paths.target.display()
            ));
        }
    } else if !paths.htc_driver.exists() {
        return Err(format!(
            "HTC viveVR driver not found at {}. Cannot switch to HTC.",
            paths.htc_driver.display()
        ));
    }

    for l in stop_steamvr() {
        log.push(l);
    }
    std::thread::sleep(std::time::Duration::from_millis(400));

    let want = if to == "vivepro2" {
        paths.target.display().to_string()
    } else {
        paths.htc_driver.display().to_string()
    };
    log.push(format!("switching to {}...", to.to_uppercase()));
    for l in set_active_driver(paths, &want)? {
        log.push(l);
    }
    for l in set_htc_service(paths, to == "htc") {
        log.push(l);
    }
    Ok(log)
}

// ---------------------------------------------------------------------------
// Resolution mode (vivepro2.resolution in steamvr.vrsettings)
// ---------------------------------------------------------------------------

/// Human description of a mode id, e.g. "4896x2448 @ 90 Hz (DSC)".
fn mode_desc(n: i32) -> String {
    match MODES.get(n as usize) {
        Some((label, true)) => format!("{} (DSC)", label),
        Some((label, false)) => (*label).to_string(),
        None => format!("mode {}", n),
    }
}

/// Combo box entry text: "4 - 4896x2448 @ 90 Hz (DSC)".
fn mode_combo_text(n: i32) -> String {
    format!("{} - {}", n, mode_desc(n))
}

/// Read the currently configured mode from steamvr.vrsettings.
fn read_resolution(paths: &Paths) -> Result<i32, String> {
    let text = std::fs::read_to_string(&paths.vrsettings)
        .map_err(|e| format!("cannot read {}: {}", paths.vrsettings.display(), e))?;
    let root: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| format!("cannot parse {}: {}", paths.vrsettings.display(), e))?;
    root.get("vivepro2")
        .and_then(|v| v.get("resolution"))
        .and_then(|v| v.as_i64())
        .map(|v| v as i32)
        .ok_or_else(|| "vivepro2.resolution is not set".to_string())
}

/// Write `vivepro2.resolution`. SteamVR owns that file while it runs, so it is
/// stopped first — but only when it is actually running. The parse happens before
/// any write, so a corrupt settings file is never overwritten. The new mode is
/// applied by the runtime at its next start; nothing is launched here.
fn apply_resolution(paths: &Paths, mode: i32) -> Result<Vec<String>, String> {
    let mut log = Vec::new();
    let was_running = steamvr_is_running();
    if was_running {
        for l in stop_steamvr() {
            log.push(l);
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
    } else {
        log.push("SteamVR is not running; nothing to stop.".to_string());
    }
    let text = std::fs::read_to_string(&paths.vrsettings)
        .map_err(|e| format!("cannot read {}: {}", paths.vrsettings.display(), e))?;
    let mut root: serde_json::Value = serde_json::from_str(&text).map_err(|e| {
        format!(
            "cannot parse {}; refusing to write: {}",
            paths.vrsettings.display(),
            e
        )
    })?;
    if !root.get("vivepro2").map_or(false, |v| v.is_object()) {
        root["vivepro2"] = serde_json::json!({});
    }
    root["vivepro2"]["resolution"] = serde_json::json!(mode);
    let out = serde_json::to_string_pretty(&root)
        .map_err(|e| format!("cannot serialize settings: {}", e))?;
    std::fs::write(&paths.vrsettings, out)
        .map_err(|e| format!("cannot write {}: {}", paths.vrsettings.display(), e))?;
    log.push(format!(
        "wrote vivepro2.resolution = {} ({})",
        mode,
        mode_desc(mode)
    ));
    if was_running {
        log.push(format!("done. start SteamVR to apply mode {}.", mode));
    } else {
        log.push(format!("done. mode {} applies when SteamVR starts next.", mode));
    }
    Ok(log)
}

// ---------------------------------------------------------------------------
// GUI state
// ---------------------------------------------------------------------------

struct Ui {
    status: HWND,
    log: HWND,
    admin: HWND,
    res: HWND,
}

struct App {
    paths: Paths,
    elevated: bool,
    main: HWND,
    ui: Ui,
    log_lines: Vec<String>,
    busy: bool,
}

static mut APP: *mut App = std::ptr::null_mut();

fn append_log(app: &mut App, msg: String) {
    app.log_lines.push(msg);
    let text = app.log_lines.join("\r\n");
    let t = wide(&text);
    unsafe {
        let _ = SetWindowTextW(app.ui.log, PCWSTR(t.as_ptr()));
    }
}

fn refresh_status(app: &mut App) {
    let drivers = get_vive_drivers(&app.paths);
    let mut lines: Vec<String> = Vec::new();
    if drivers.is_empty() {
        lines.push("viveVR: (none registered)".to_string());
    } else {
        for d in &drivers {
            if path_eq(Path::new(d), &app.paths.target) {
                lines.push(format!("viveVR: Vive Pro 2 driver  ({})", d));
            } else if path_eq(Path::new(d), &app.paths.htc_driver) {
                lines.push(format!("viveVR: HTC viveVR  ({})", d));
            } else {
                lines.push(format!("viveVR: {}", d));
            }
        }
    }
    match read_resolution(&app.paths) {
        Ok(n) => {
            lines.push(format!("Resolution: {} - {}", n, mode_desc(n)));
            if (0..MODES.len() as i32).contains(&n) {
                unsafe {
                    let _ = SendMessageW(
                        app.ui.res,
                        CB_SETCURSEL,
                        Some(WPARAM(n as usize)),
                        Some(LPARAM(0)),
                    );
                }
            }
        }
        Err(e) => lines.push(format!("Resolution: unknown ({})", e)),
    }
    let svc = query_service_state();
    if svc.exists {
        let state = svc
            .running
            .map(|r| if r { "Running" } else { "Stopped" })
            .unwrap_or("Unknown");
        let start = svc.start_type.map(start_type_name).unwrap_or("?");
        lines.push(format!(
            "{}: {} / startup {}",
            SERVICE_NAME, state, start
        ));
    } else {
        lines.push(format!("{}: not installed", SERVICE_NAME));
    }
    lines.push(format!(
        "Vive Pro 2 installed: {}",
        app.paths.manifest.exists()
    ));
    lines.push(format!(
        "HTC driver found: {}",
        app.paths.htc_driver.exists()
    ));
    let text = lines.join("\r\n");
    let t = wide(&text);
    unsafe {
        let _ = SetWindowTextW(app.ui.status, PCWSTR(t.as_ptr()));
    }
    let admin_text = format!(
        "Running with administrator rights: {}",
        if app.elevated { "Yes" } else { "No" }
    );
    let aw = wide(&admin_text);
    unsafe {
        let _ = SetWindowTextW(app.ui.admin, PCWSTR(aw.as_ptr()));
    }
}

unsafe fn do_switch(to: &'static str) {
    let app: &mut App = &mut *APP;
    if app.busy {
        return;
    }
    if !app.elevated {
        let t = wide("Administrator rights are required to switch SteamVR drivers.");
        let c = wide("Vive Pro 2 Driver Switcher");
        MessageBoxW(
            Some(app.main),
            PCWSTR(t.as_ptr()),
            PCWSTR(c.as_ptr()),
            MB_OK | MB_ICONWARNING,
        );
        return;
    }

    // Confirm.
    let prompt = format!(
        "Switch the active SteamVR driver to {}?\r\n\r\nSteamVR will be stopped if running.",
        to.to_uppercase()
    );
    {
        let p = wide(&prompt);
        let c = wide("Confirm switch");
        let r = MessageBoxW(
            Some(app.main),
            PCWSTR(p.as_ptr()),
            PCWSTR(c.as_ptr()),
            MB_YESNO | MB_ICONQUESTION,
        );
        if r != IDYES {
            return;
        }
    }

    app.busy = true;
    let result = run_switch(&app.paths, to);
    app.busy = false;
    match result {
        Ok(lines) => {
            for l in lines {
                append_log(app, l);
            }
            append_log(app, "done. start SteamVR to use the new driver.".to_string());
        }
        Err(e) => append_log(app, format!("ERROR: {}", e)),
    }
    refresh_status(app);
}

unsafe fn do_apply_resolution() {
    let app: &mut App = &mut *APP;
    if app.busy {
        return;
    }
    if !app.elevated {
        let t = wide("Administrator rights are required to change the SteamVR resolution setting.");
        let c = wide("Vive Pro 2 Driver Switcher");
        MessageBoxW(
            Some(app.main),
            PCWSTR(t.as_ptr()),
            PCWSTR(c.as_ptr()),
            MB_OK | MB_ICONWARNING,
        );
        return;
    }
    let sel = SendMessageW(app.ui.res, CB_GETCURSEL, Some(WPARAM(0)), Some(LPARAM(0))).0 as i32;
    if sel < 0 || sel as usize >= MODES.len() {
        append_log(app, "ERROR: select a resolution mode first.".to_string());
        return;
    }
    let mode = sel;
    let running = steamvr_is_running();
    let leaving_dsc = matches!(read_resolution(&app.paths), Ok(4) | Ok(5));

    // Warn before anything is stopped; never stop (or launch) anything when
    // SteamVR is not running — the setting alone takes effect at next start.
    let mut prompt = format!("Set the resolution to mode {} ({})?", mode, mode_desc(mode));
    if running {
        prompt.push_str(
            "\r\n\r\nSteamVR is running: it will be stopped, and the new mode applies \
             when SteamVR starts again. Any running VR application will be closed.",
        );
    } else {
        prompt.push_str(
            "\r\n\r\nSteamVR is not running. The new mode applies the next time SteamVR starts.",
        );
    }
    let latch_warning = leaving_dsc && mode < 4;
    if latch_warning {
        prompt.push_str(
            "\r\n\r\nWarning: modes 0-3 can stay black after a DSC session until the \
             link box is power-cycled (the video bridge latches in DSC mode; there is \
             no software fix).",
        );
    }
    {
        let p = wide(&prompt);
        let c = wide("Confirm resolution change");
        let icon = if latch_warning {
            MB_ICONWARNING
        } else {
            MB_ICONQUESTION
        };
        let r = MessageBoxW(
            Some(app.main),
            PCWSTR(p.as_ptr()),
            PCWSTR(c.as_ptr()),
            MB_YESNO | icon,
        );
        if r != IDYES {
            return;
        }
    }

    app.busy = true;
    let result = apply_resolution(&app.paths, mode);
    app.busy = false;
    match result {
        Ok(lines) => {
            for l in lines {
                append_log(app, l);
            }
        }
        Err(e) => append_log(app, format!("ERROR: {}", e)),
    }
    refresh_status(app);
}

// ---------------------------------------------------------------------------
// Window procedure
// ---------------------------------------------------------------------------

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            let hinst = hinstance();
            let cls_static = wide("STATIC");
            let cls_button = wide("BUTTON");
            let cls_edit = wide("EDIT");
            let cls_combo = wide("COMBOBOX");
            let sp = PCWSTR(cls_static.as_ptr());
            let bp = PCWSTR(cls_button.as_ptr());
            let ep = PCWSTR(cls_edit.as_ptr());
            let cp = PCWSTR(cls_combo.as_ptr());
            let null = HMENU(std::ptr::null_mut());

            let mk = |text: &str,
                      class: PCWSTR,
                      style: WINDOW_STYLE,
                      x: i32,
                      y: i32,
                      w: i32,
                      h: i32,
                      id: HMENU| {
                let t = wide(text);
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    class,
                    PCWSTR(t.as_ptr()),
                    style,
                    x,
                    y,
                    w,
                    h,
                    Some(hwnd),
                    Some(id),
                    Some(hinst),
                    None,
                )
                .unwrap_or(HWND(std::ptr::null_mut()))
            };

            let edit_style = WS_CHILD
                | WS_VISIBLE
                | WS_VSCROLL
                | WINDOW_STYLE((ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32);
            let button_face = WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_GROUPBOX as u32);
            let push = WS_CHILD | WS_VISIBLE;

            let title = mk("Active SteamVR headset driver", sp, WS_CHILD | WS_VISIBLE, 12, 12, 536, 20, null);
            let status = mk("", ep, edit_style, 12, 36, 536, 112, null);
            let res_group = mk("Resolution (applied when SteamVR starts)", bp, button_face, 12, 156, 536, 58, null);
            let res_combo = mk(
                "",
                cp,
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
                20,
                176,
                378,
                200,
                null,
            );
            let btn_res = mk("Apply resolution", bp, push, 406, 174, 130, 26, HMENU(ID_RES as *mut std::ffi::c_void));
            let group = mk("Log", bp, button_face, 12, 222, 536, 158, null);
            let log = mk("", ep, edit_style, 20, 240, 520, 130, null);
            let btn_vive = mk("Switch to Vive Pro 2", bp, push, 12, 388, 170, 34, HMENU(ID_VIVE as *mut std::ffi::c_void));
            let btn_htc = mk("Switch to HTC", bp, push, 192, 388, 170, 34, HMENU(ID_HTC as *mut std::ffi::c_void));
            let btn_refresh = mk("Refresh", bp, push, 372, 388, 90, 34, HMENU(ID_REFRESH as *mut std::ffi::c_void));
            let admin = mk("", sp, WS_CHILD | WS_VISIBLE, 12, 432, 536, 18, null);

            // Populate the mode combo (entry index == mode id).
            for idx in 0..MODES.len() {
                let t = wide(&mode_combo_text(idx as i32));
                let _ = SendMessageW(
                    res_combo,
                    CB_ADDSTRING,
                    Some(WPARAM(0)),
                    Some(LPARAM(t.as_ptr() as isize)),
                );
            }

            // Use a modern GUI font on every control.
            let font = GetStockObject(DEFAULT_GUI_FONT);
            for &c in &[title, status, res_group, res_combo, btn_res, group, log, btn_vive, btn_htc, btn_refresh, admin] {
                let _ = SendMessageW(c, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
            }

            let app: &mut App = &mut *APP;
            app.ui = Ui { status, log, admin, res: res_combo };
            refresh_status(app);
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wp.0 & 0xFFFF) as i32;
            match id {
                ID_REFRESH => {
                    unsafe {
                        let app: &mut App = &mut *APP;
                        app.log_lines.clear();
                        let empty = wide("");
                        let _ = SetWindowTextW(app.ui.log, PCWSTR(empty.as_ptr()));
                        refresh_status(app);
                    }
                }
                ID_VIVE => unsafe { do_switch("vivepro2") },
                ID_HTC => unsafe { do_switch("htc") },
                ID_RES => unsafe { do_apply_resolution() },
                _ => {}
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                if !APP.is_null() {
                    drop(Box::from_raw(APP));
                    APP = std::ptr::null_mut();
                }
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

fn main() {
    // Self-elevate: switching toggles the HTC service, and the resolution setting
    // lives under Program Files (x86)\Steam — both need admin rights.
    let elevated = unsafe { IsUserAnAdmin().as_bool() };
    if !elevated {
        let exe = module_filename();
        let exe_w = wide(&exe.to_string_lossy());
        let verb_w = wide("runas");
        let empty_w = wide("");
        let ret = unsafe {
            ShellExecuteW(
                None,
                PCWSTR(verb_w.as_ptr()),
                PCWSTR(exe_w.as_ptr()),
                PCWSTR(empty_w.as_ptr()),
                PCWSTR(empty_w.as_ptr()),
                SW_SHOWNORMAL,
            )
        };
        if (ret.0 as isize) <= 32 {
            // UAC declined or relaunch failed.
            let t = wide("Administrator rights are required to switch SteamVR drivers.");
            let c = wide("Vive Pro 2 Driver Switcher");
            unsafe {
                MessageBoxW(
                    None,
                    PCWSTR(t.as_ptr()),
                    PCWSTR(c.as_ptr()),
                    MB_OK | MB_ICONWARNING,
                );
            }
        }
        return;
    }

    let app = Box::new(App {
        paths: discover_paths(),
        elevated: true,
        main: HWND(std::ptr::null_mut()),
        ui: Ui {
            status: HWND(std::ptr::null_mut()),
            log: HWND(std::ptr::null_mut()),
            admin: HWND(std::ptr::null_mut()),
            res: HWND(std::ptr::null_mut()),
        },
        log_lines: Vec::new(),
        busy: false,
    });
    unsafe {
        APP = Box::into_raw(app);
    }

    unsafe {
        let hinst = hinstance();
        let class_name = wide("VivePro2SwitcherWindow");
        let mut wc = WNDCLASSEXW::default();
        wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
        wc.lpfnWndProc = Some(wndproc);
        wc.hInstance = hinst;
        wc.hCursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        wc.hbrBackground = HBRUSH(GetStockObject(WHITE_BRUSH).0);
        wc.lpszClassName = PCWSTR(class_name.as_ptr());
        RegisterClassExW(&wc);

        let title = wide("Vive Pro 2 Driver Switcher");
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            572,
            512,
            None,
            None,
            Some(hinst),
            None,
        )
        .expect("CreateWindowExW failed");

        (*APP).main = hwnd;
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = UpdateWindow(hwnd);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}