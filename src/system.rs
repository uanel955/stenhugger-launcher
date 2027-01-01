use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

const GPU_KEY: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
const CPU_KEY: &str = r"HKLM\HARDWARE\DESCRIPTION\System\CentralProcessor\0";
const WIN_KEY: &str = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion";

#[derive(Clone, Debug, PartialEq)]
pub struct Java { pub version: String, pub major: u32, pub exe: PathBuf }

#[derive(Clone, Debug, Default)]
pub struct Hardware { pub cpu: String, pub threads: usize, pub ram_mb: u64, pub os: String, pub gpu: String, pub vram_mb: u64, pub javas: Vec<Java> }

/// Windows' egen mappe. Uden hele stien ville en fil med samme navn ved siden af launcheren blive kørt i stedet.
#[cfg(windows)]
fn system_dir() -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    let mut buf = [0u16; 260];
    let n = unsafe { windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() { return PathBuf::from(r"C:\Windows\System32"); }
    PathBuf::from(std::ffi::OsString::from_wide(&buf[..n]))
}
#[cfg(not(windows))]
fn system_dir() -> PathBuf { PathBuf::from("/usr/bin") }

/// Kører et af Windows' egne værktøjer uden at vise et konsolvindue.
fn tool(name: &str, args: &[&str]) -> String {
    let mut c = Command::new(system_dir().join(name));
    c.args(args);
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); }
    c.output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

/// (nøgle, værdi) for hver gang `value` findes i svaret fra reg.exe.
pub fn parse_reg(text: &str, value: &str) -> Vec<(String, String)> {
    let mut key = String::new();
    let mut out = vec![];
    for line in text.lines() {
        if line.starts_with("HKEY") { key = line.trim().into(); }
        let mut p = line.trim().splitn(2, "    ");
        if line.starts_with(' ') && p.next() == Some(value) {
            if let Some((_, v)) = p.next().and_then(|r| r.trim().split_once("    ")) { out.push((key.clone(), v.trim().into())); }
        }
    }
    out
}

fn reg_one(key: &str, value: &str) -> Option<String> { parse_reg(&tool("reg.exe", &["query", key, "/v", value]), value).pop().map(|v| v.1) }

/// Fx "10.0.26300".
pub fn windows_version() -> &'static str {
    static V: OnceLock<String> = OnceLock::new();
    V.get_or_init(|| format!("10.0.{}", reg_one(WIN_KEY, "CurrentBuildNumber").unwrap_or("22000".into())))
}

fn number(s: &str) -> u64 { s.strip_prefix("0x").map_or_else(|| s.parse().unwrap_or(0), |h| u64::from_str_radix(h, 16).unwrap_or(0)) }

/// Windows' egne oversigter viser højst 4 GB VRAM; registreringsdatabasen har det rigtige tal.
fn gpu() -> (String, u64) {
    const MEM: &str = "HardwareInformation.qwMemorySize";
    let query = |v: &str| parse_reg(&tool("reg.exe", &["query", GPU_KEY, "/s", "/v", v]), v);
    let names = query("DriverDesc");
    query(MEM).into_iter().map(|(k, v)| (names.iter().find(|n| n.0 == k).map_or("Ukendt grafikkort".into(), |n| n.1.clone()), number(&v) / 1048576)).max_by_key(|c| c.1)
        .or(names.first().map(|n| (n.1.clone(), 0))).unwrap_or(("Ukendt grafikkort".into(), 0))
}

/// (samlet, ledig) hukommelse i MB.
pub fn memory() -> (u64, u64) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut m: MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut m) != 0 { return (m.ullTotalPhys / 1048576, m.ullAvailPhys / 1048576); }
    }
    (8192, 4096)
}

pub fn read_java(home: &Path) -> Option<Java> {
    let text = std::fs::read_to_string(home.join("release")).ok()?;
    let version = text.split_once("JAVA_VERSION=\"")?.1.split_once('"')?.0.to_string();
    let mut p = version.split('.');
    let first = p.next()?;
    let major = if first == "1" { p.next()? } else { first }.parse().ok()?;
    Some(Java { version, major, exe: home.join("bin").join("javaw.exe") })
}

fn javas() -> Vec<Java> {
    let pf = PathBuf::from(std::env::var("ProgramFiles").unwrap_or(r"C:\Program Files".into()));
    let mut homes: Vec<PathBuf> = std::env::var("JAVA_HOME").ok().map(PathBuf::from).into_iter().collect();
    for vendor in ["Java", "Eclipse Adoptium", "Microsoft", "Zulu", "BellSoft", "Amazon Corretto"] {
        homes.extend(std::fs::read_dir(pf.join(vendor)).into_iter().flatten().flatten().map(|e| e.path()));
    }
    let mut found: Vec<Java> = vec![];
    for j in homes.iter().filter_map(|h| read_java(h)).filter(|j| j.exe.exists()) {
        if !found.iter().any(|f| f.exe.to_string_lossy().eq_ignore_ascii_case(&j.exe.to_string_lossy())) { found.push(j); }
    }
    found.sort_by(|a, b| b.major.cmp(&a.major));
    found
}

pub fn detect() -> Hardware {
    let clean = regex::Regex::new(r"\((R|TM)\)|CPU|\d+-Core Processor").unwrap();
    let cpu = reg_one(CPU_KEY, "ProcessorNameString").unwrap_or("Ukendt processor".into());
    let mut os = reg_one(WIN_KEY, "ProductName").unwrap_or("Windows".into());
    // Windows 11 kalder stadig sig selv 10 i registreringsdatabasen.
    if windows_version().rsplit('.').next().and_then(|b| b.parse::<u32>().ok()).is_some_and(|b| b >= 22000) { os = os.replace("Windows 10", "Windows 11"); }
    let (gpu, vram_mb) = gpu();
    Hardware {
        cpu: clean.replace_all(&cpu, "").split_whitespace().collect::<Vec<_>>().join(" "),
        threads: std::thread::available_parallelism().map_or(4, |n| n.get()),
        ram_mb: memory().0, os, gpu, vram_mb, javas: javas(),
    }
}

/// Hukommelse, processen bruger lige nu, i MB.
pub fn memory_of(pid: u32) -> Option<u64> {
    let out = tool("tasklist.exe", &["/fi", &format!("PID eq {pid}"), "/fo", "csv", "/nh"]);
    let kb: String = out.trim().split("\",\"").nth(4)?.chars().filter(|c| c.is_ascii_digit()).collect();
    kb.parse::<u64>().ok().map(|k| k / 1024)
}

/* ---------- Spillets proces ---------- */

/// Et nummer kan genbruges af et andet program, så starttidspunktet hører med.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Process { pub pid: u32, pub started: u64 }

impl Process {
    pub fn of(pid: u32) -> Option<Process> { started(pid).map(|started| Process { pid, started }) }
    pub fn alive(&self) -> bool { started(self.pid) == Some(self.started) }

    /// Beder vinduet om at lukke, ligesom krydset. Spillet gemmer så selv først. Falsk, hvis der ikke er et vindue.
    #[cfg(windows)]
    pub fn close(&self) -> bool {
        use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
        use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE};
        struct Search { pid: u32, found: bool }
        unsafe extern "system" fn each(w: HWND, p: LPARAM) -> BOOL {
            let s = &mut *(p as *mut Search);
            let mut pid = 0;
            GetWindowThreadProcessId(w, &mut pid);
            if pid == s.pid && IsWindowVisible(w) != 0 && PostMessageW(w, WM_CLOSE, 0, 0) != 0 { s.found = true; }
            1
        }
        if !self.alive() { return false; }
        let mut s = Search { pid: self.pid, found: false };
        unsafe { EnumWindows(Some(each), &mut s as *mut Search as LPARAM); }
        s.found
    }
    #[cfg(not(windows))]
    pub fn close(&self) -> bool { false }

    #[cfg(windows)]
    pub fn kill(&self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE, 0, self.pid);
            if h.is_null() { return; }
            if self.alive() { TerminateProcess(h, 1); }
            CloseHandle(h);
        }
    }
    #[cfg(not(windows))]
    pub fn kill(&self) { if self.alive() { let _ = Command::new("kill").args(["-9", &self.pid.to_string()]).status(); } }
}

/// Hvornår processen startede, eller None hvis den ikke kører længere.
#[cfg(windows)]
fn started(pid: u32) -> Option<u64> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() { return None; }
        let none = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut from, mut a, mut b, mut c, mut code) = (none, none, none, none, 0);
        let ok = GetProcessTimes(h, &mut from, &mut a, &mut b, &mut c) != 0 && GetExitCodeProcess(h, &mut code) != 0 && code == STILL_ACTIVE as u32;
        CloseHandle(h);
        ok.then(|| (from.dwHighDateTime as u64) << 32 | from.dwLowDateTime as u64)
    }
}
#[cfg(not(windows))]
fn started(pid: u32) -> Option<u64> {
    let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let f: Vec<&str> = s.rsplit_once(')')?.1.split_whitespace().collect();
    if f.first() == Some(&"Z") { None } else { f.get(19)?.parse().ok() }
}

/* ---------- Kryptering med Windows' egen databeskyttelse ---------- */

#[cfg(windows)]
pub fn protect(data: &[u8], open: bool) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};
    use std::ptr::{null, null_mut};
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
        let ok = if open { CryptUnprotectData(&input, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) }
            else { CryptProtectData(&input, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) };
        if ok == 0 { return None; }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as _);
        Some(v)
    }
}

/// Uden databeskyttelse gemmes loginnøgler slet ikke.
#[cfg(not(windows))]
pub fn protect(_data: &[u8], _open: bool) -> Option<Vec<u8>> { None }
