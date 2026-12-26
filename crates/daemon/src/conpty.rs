//! Windows consoles for the server. CS2's Windows server reads its console input only from a real console: with a pipe
//! for stdin it logs "CTextConsoleWin::GetLine: !GetNumberOfConsoleInputEvents" every frame and never sees a command,
//! `quit` included. The default (console_input, at the end) gives it the manager's console as stdin and pipes for its
//! output. A pseudo console (ConPTY, Windows 10 1809+; CS2M_WIN_CONSOLE=conpty) is kept for trying: it works for console
//! programs, but CS2's server printed nothing in one and read nothing.
#![cfg(windows)]

use std::ffi::{c_void, OsString};
use std::fs::File;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::FromRawHandle;
use std::process::Command;

type Handle = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct Coord {
    x: i16,
    y: i16,
}

#[repr(C)]
struct StartupInfoW {
    cb: u32,
    reserved: *mut u16,
    desktop: *mut u16,
    title: *mut u16,
    x: u32,
    y: u32,
    x_size: u32,
    y_size: u32,
    x_chars: u32,
    y_chars: u32,
    fill: u32,
    flags: u32,
    show_window: u16,
    cb_reserved2: u16,
    reserved2: *mut u8,
    std_input: Handle,
    std_output: Handle,
    std_error: Handle,
}

#[repr(C)]
struct StartupInfoExW {
    info: StartupInfoW,
    attributes: *mut c_void,
}

#[repr(C)]
struct ProcessInformation {
    process: Handle,
    thread: Handle,
    pid: u32,
    tid: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn CreatePipe(read: *mut Handle, write: *mut Handle, attrs: *const c_void, size: u32) -> i32;
    fn CloseHandle(h: Handle) -> i32;
    fn InitializeProcThreadAttributeList(list: *mut c_void, count: u32, flags: u32, size: *mut usize) -> i32;
    fn UpdateProcThreadAttribute(list: *mut c_void, flags: u32, attr: usize, value: *const c_void, size: usize, prev: *mut c_void, ret: *mut usize) -> i32;
    fn DeleteProcThreadAttributeList(list: *mut c_void);
    fn CreateProcessW(app: *const u16, cmdline: *mut u16, pa: *const c_void, ta: *const c_void, inherit: i32, flags: u32, env: *const c_void, cwd: *const u16, si: *const StartupInfoExW, pi: *mut ProcessInformation) -> i32;
    fn WaitForSingleObject(h: Handle, ms: u32) -> u32;
    fn GetExitCodeProcess(h: Handle, code: *mut u32) -> i32;
    fn GetModuleHandleW(name: *const u16) -> Handle;
    fn GetProcAddress(module: Handle, name: *const u8) -> *const c_void;
}

type CreatePc = unsafe extern "system" fn(Coord, Handle, Handle, u32, *mut Handle) -> i32;
type ClosePc = unsafe extern "system" fn(Handle);

const PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE: usize = 0x0002_0016;
const EXTENDED_STARTUPINFO_PRESENT: u32 = 0x0008_0000;
const CREATE_UNICODE_ENVIRONMENT: u32 = 0x0000_0400;
const INFINITE: u32 = 0xFFFF_FFFF;
const STARTF_USESTDHANDLES: u32 = 0x0000_0100;
const INVALID_HANDLE: Handle = -1isize as Handle;
/// Wide enough that the console does not wrap long log lines; output arrives as lines either way.
const SIZE: Coord = Coord { x: 1000, y: 50 };

fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}

fn kernel32(name: &[u8]) -> *const c_void {
    // SAFETY: kernel32 is loaded in every process; `name` ends with a NUL byte.
    unsafe { GetProcAddress(GetModuleHandleW(wide("kernel32.dll").as_ptr()), name.as_ptr()) }
}

/// True when this Windows has pseudo consoles.
pub fn available() -> bool {
    !kernel32(b"CreatePseudoConsole\0").is_null() && !kernel32(b"ClosePseudoConsole\0").is_null()
}

/// A program running in its own pseudo console: write keys to `input`, read what it prints from `output`.
pub struct Console {
    pub pid: u32,
    pub input: File,
    pub output: File,
    pub exit: Exit,
}

/// The running program and its console.
pub struct Exit {
    process: usize,
    console: usize,
}

impl Exit {
    /// Blocks until the program exits, then closes the console (which ends `output`). Returns the exit code.
    pub fn wait(self) -> Option<i32> {
        let (process, console) = (self.process as Handle, self.console as Handle);
        let mut code = 0u32;
        // SAFETY: both handles are ours and closed only here; ClosePseudoConsole was found by available().
        unsafe {
            WaitForSingleObject(process, INFINITE);
            let got = GetExitCodeProcess(process, &mut code) != 0;
            CloseHandle(process);
            let close: ClosePc = std::mem::transmute(kernel32(b"ClosePseudoConsole\0"));
            close(console);
            got.then_some(code as i32)
        }
    }
}

/// The program, arguments, working folder and environment of `cmd`, started in a new pseudo console.
pub fn spawn(cmd: &Command) -> std::io::Result<Console> {
    let err = |what: &str| std::io::Error::new(std::io::ErrorKind::Other, format!("{what} failed: {}", std::io::Error::last_os_error()));
    let create = kernel32(b"CreatePseudoConsole\0");
    if create.is_null() {
        return Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "this Windows has no pseudo consoles"));
    }
    let mut line = quote(&cmd.get_program().to_string_lossy());
    for a in cmd.get_args() {
        line.push(' ');
        line.push_str(&quote(&a.to_string_lossy()));
    }
    let mut line = wide(line);
    let cwd = cmd.get_current_dir().map(wide);
    let env = environment(cmd);
    // SAFETY: plain Win32 calls; every handle made here is either handed to a File or closed before returning.
    unsafe {
        let (mut in_read, mut in_write, mut out_read, mut out_write) = (std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
        if CreatePipe(&mut in_read, &mut in_write, std::ptr::null(), 0) == 0 {
            return Err(err("CreatePipe"));
        }
        if CreatePipe(&mut out_read, &mut out_write, std::ptr::null(), 0) == 0 {
            CloseHandle(in_read);
            CloseHandle(in_write);
            return Err(err("CreatePipe"));
        }
        let create: CreatePc = std::mem::transmute(create);
        let mut console: Handle = std::ptr::null_mut();
        let hr = create(SIZE, in_read, out_write, 0, &mut console);
        // The console has its own copies of these two ends.
        CloseHandle(in_read);
        CloseHandle(out_write);
        if hr != 0 {
            CloseHandle(in_write);
            CloseHandle(out_read);
            return Err(std::io::Error::new(std::io::ErrorKind::Other, format!("CreatePseudoConsole failed: 0x{:08x}", hr as u32)));
        }
        let close_all = |console: Handle| {
            let close: ClosePc = std::mem::transmute(kernel32(b"ClosePseudoConsole\0"));
            close(console);
            CloseHandle(in_write);
            CloseHandle(out_read);
        };
        let mut size = 0usize;
        InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size);
        let mut list = vec![0u8; size];
        let attrs = list.as_mut_ptr() as *mut c_void;
        if InitializeProcThreadAttributeList(attrs, 1, 0, &mut size) == 0 {
            let e = err("InitializeProcThreadAttributeList");
            close_all(console);
            return Err(e);
        }
        if UpdateProcThreadAttribute(attrs, 0, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, console, std::mem::size_of::<Handle>(), std::ptr::null_mut(), std::ptr::null_mut()) == 0 {
            let e = err("UpdateProcThreadAttribute");
            DeleteProcThreadAttributeList(attrs);
            close_all(console);
            return Err(e);
        }
        let mut si: StartupInfoExW = std::mem::zeroed();
        si.info.cb = std::mem::size_of::<StartupInfoExW>() as u32;
        si.attributes = attrs;
        // Without this the program writes to our own standard handles when those are redirected (a log file, a
        // service) instead of to the console (wezterm's portable-pty does the same).
        si.info.flags = STARTF_USESTDHANDLES;
        si.info.std_input = INVALID_HANDLE;
        si.info.std_output = INVALID_HANDLE;
        si.info.std_error = INVALID_HANDLE;
        let mut pi: ProcessInformation = std::mem::zeroed();
        let ok = CreateProcessW(
            std::ptr::null(),
            line.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
            env.as_ref().map_or(std::ptr::null(), |e| e.as_ptr() as *const c_void),
            cwd.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
            &si,
            &mut pi,
        );
        let e = (ok == 0).then(|| std::io::Error::last_os_error());
        DeleteProcThreadAttributeList(attrs);
        if let Some(e) = e {
            close_all(console);
            return Err(e);
        }
        CloseHandle(pi.thread);
        Ok(Console { pid: pi.pid, input: File::from_raw_handle(in_write), output: File::from_raw_handle(out_read), exit: Exit { process: pi.process as usize, console: console as usize } })
    }
}

/// The environment block for CreateProcessW when `cmd` changes any variable, else None (the child inherits ours).
fn environment(cmd: &Command) -> Option<Vec<u16>> {
    if cmd.get_envs().next().is_none() {
        return None;
    }
    let mut vars: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    for (k, v) in cmd.get_envs() {
        vars.retain(|(x, _)| !x.to_string_lossy().eq_ignore_ascii_case(&k.to_string_lossy()));
        if let Some(v) = v {
            vars.push((k.to_os_string(), v.to_os_string()));
        }
    }
    vars.sort_by_key(|(k, _)| k.to_string_lossy().to_uppercase());
    let mut block: Vec<u16> = Vec::new();
    for (k, v) in vars {
        block.extend(k.encode_wide());
        block.push('=' as u16);
        block.extend(v.encode_wide());
        block.push(0);
    }
    block.push(0);
    Some(block)
}

/// What the manager writes ends lines with \n; typed into a console, Enter is \r.
pub struct Keys(pub tokio::fs::File);

impl tokio::io::AsyncWrite for Keys {
    fn poll_write(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>, buf: &[u8]) -> std::task::Poll<std::io::Result<usize>> {
        let keys: Vec<u8> = buf.iter().map(|&b| if b == b'\n' { b'\r' } else { b }).collect();
        std::pin::Pin::new(&mut self.0).poll_write(cx, &keys)
    }
    fn poll_flush(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.0).poll_flush(cx)
    }
    fn poll_shutdown(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

/// One argument as Windows programs parse it back (CommandLineToArgvW rules).
fn quote(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '"']) {
        return a.into();
    }
    let (mut out, mut slashes) = (String::from('"'), 0);
    for c in a.chars() {
        if c == '"' {
            out.push_str(&"\\".repeat(slashes + 1));
        }
        slashes = if c == '\\' { slashes + 1 } else { 0 };
        out.push(c);
    }
    out + &"\\".repeat(slashes) + "\""
}

// ---------------------------------------------------------------- shared console (the default)
//
// CS2's Windows server is a windowed program (that is what -console is for). In a pseudo console it never got the
// console's handles: on a real Windows PC (2026-12-22) it printed nothing to the manager and never saw `quit`. With pipes its
// output arrives, but a pipe for stdin gives the GetNumberOfConsoleInputEvents loop. So the server gets pipes for its
// output and, for its stdin, the input of the manager's own console (a hidden one is made when the manager has none):
// what the manager writes there arrives as typed keys.

#[link(name = "kernel32")]
extern "system" {
    fn CreateFileW(name: *const u16, access: u32, share: u32, sa: *const c_void, disposition: u32, flags: u32, template: Handle) -> Handle;
    fn AllocConsole() -> i32;
    fn FreeConsole() -> i32;
    fn AttachConsole(process: u32) -> i32;
    fn GetConsoleWindow() -> Handle;
    fn GetConsoleCP() -> u32;
    fn GetStdHandle(which: u32) -> Handle;
    fn WriteConsoleInputW(input: Handle, records: *const KeyRecord, count: u32, written: *mut u32) -> i32;
}
#[link(name = "user32")]
extern "system" {
    fn ShowWindow(hwnd: Handle, cmd: i32) -> i32;
    fn VkKeyScanW(ch: u16) -> i16;
}

/// INPUT_RECORD holding a KEY_EVENT_RECORD (20 bytes).
#[repr(C)]
struct KeyRecord {
    event_type: u16,
    _pad: u16,
    key_down: i32,
    repeat: u16,
    vk: u16,
    scan: u16,
    ch: u16,
    control: u32,
}

const KEY_EVENT: u16 = 1;
const VK_RETURN: u16 = 0x0D;

fn open_conin() -> Handle {
    const GENERIC_READ_WRITE: u32 = 0x8000_0000 | 0x4000_0000;
    const SHARE_READ_WRITE: u32 = 1 | 2;
    const OPEN_EXISTING: u32 = 3;
    // SAFETY: a zero-terminated name; no security attributes or template.
    unsafe { CreateFileW(wide("CONIN$").as_ptr(), GENERIC_READ_WRITE, SHARE_READ_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut()) }
}

/// The windowed program (window.rs) run from a terminal for its text (--version, --headless...): prints there.
/// Output that already goes somewhere (a pipe, a file) stays there.
#[cfg(feature = "window")]
pub fn attach_console() {
    // SAFETY: plain calls; -11 is standard output, -1 the parent process. No console there: nothing changes.
    unsafe {
        let out = GetStdHandle(-11i32 as u32);
        if out.is_null() || out == INVALID_HANDLE {
            AttachConsole(u32::MAX);
        }
    }
}

/// Keeps a console program (SteamCMD, reg, taskkill) from opening a console window when the manager has none itself.
pub fn no_window(c: &mut std::process::Command) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // SAFETY: a plain call; 0 = this process has no console.
    if unsafe { GetConsoleCP() } == 0 {
        std::os::windows::process::CommandExt::creation_flags(c, CREATE_NO_WINDOW);
    }
}

/// A console that never had a window: Windows 11 24H2 and later can make one, so nothing flashes up.
fn alloc_unseen() -> bool {
    #[repr(C)]
    struct Options {
        mode: i32,
        use_show_window: i32,
        show_window: u16,
    }
    const NO_WINDOW: i32 = 2;
    // SAFETY: the function is looked up by name and called with the arguments wincon.h gives it; both pointers live
    // through the call.
    unsafe {
        let f = GetProcAddress(GetModuleHandleW(wide("kernel32.dll").as_ptr()), c"AllocConsoleWithOptions".as_ptr().cast());
        if f.is_null() {
            return false;
        }
        let f: extern "system" fn(*const Options, *mut i32) -> i32 = std::mem::transmute(f);
        let mut got = 0;
        f(&Options { mode: NO_WINDOW, use_show_window: 0, show_window: 0 }, &mut got) >= 0 && got != 0
    }
}

/// Two handles to this process's console input, made when there is no console: one for the server's stdin, one the
/// manager types into (ConsoleKeys).
pub fn console_input() -> std::io::Result<(File, ConsoleKeys)> {
    let mut h = open_conin();
    if h == INVALID_HANDLE {
        // SAFETY: plain calls; the new console's window is hidden (the manager shows the server's output itself).
        unsafe {
            // attached to a console without input (Wine started without a terminal): leave it for one of our own
            if !alloc_unseen() {
                if AllocConsole() == 0 && (FreeConsole() == 0 || AllocConsole() == 0) {
                    return Err(std::io::Error::last_os_error());
                }
                let w = GetConsoleWindow();
                if !w.is_null() {
                    ShowWindow(w, 0);
                }
            }
        }
        h = open_conin();
        if h == INVALID_HANDLE {
            return Err(std::io::Error::last_os_error());
        }
    }
    let keys = open_conin();
    if keys == INVALID_HANDLE {
        let e = std::io::Error::last_os_error();
        // SAFETY: ours, opened above.
        unsafe { CloseHandle(h) };
        return Err(e);
    }
    // SAFETY: a handle opened here, owned by the File from now on.
    Ok((unsafe { File::from_raw_handle(h) }, ConsoleKeys(keys as usize)))
}

/// Types what is written into the console's input: each character as a key press, \n as Enter.
pub struct ConsoleKeys(usize);

impl ConsoleKeys {
    fn send(&self, buf: &[u8]) -> std::io::Result<()> {
        let mut recs = Vec::new();
        for ch in String::from_utf8_lossy(buf).encode_utf16() {
            if ch == '\r' as u16 {
                continue;
            }
            let (ch, vk) = if ch == '\n' as u16 {
                ('\r' as u16, VK_RETURN)
            } else {
                // SAFETY: a plain lookup; -1 (no key for it) leaves the key code 0, the character still goes.
                let v = unsafe { VkKeyScanW(ch) };
                (ch, if v == -1 { 0 } else { (v & 0xff) as u16 })
            };
            for down in [1, 0] {
                recs.push(KeyRecord { event_type: KEY_EVENT, _pad: 0, key_down: down, repeat: 1, vk, scan: 0, ch, control: 0 });
            }
        }
        let mut at = 0;
        while at < recs.len() {
            let mut n = 0u32;
            // SAFETY: the handle is ours (open until drop); the records live through the call.
            if unsafe { WriteConsoleInputW(self.0 as Handle, recs[at..].as_ptr(), (recs.len() - at) as u32, &mut n) } == 0 {
                return Err(std::io::Error::last_os_error());
            }
            at += n.max(1) as usize;
        }
        Ok(())
    }
}

impl Drop for ConsoleKeys {
    fn drop(&mut self) {
        // SAFETY: ours, closed once.
        unsafe { CloseHandle(self.0 as Handle) };
    }
}

impl tokio::io::AsyncWrite for ConsoleKeys {
    fn poll_write(self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>, buf: &[u8]) -> std::task::Poll<std::io::Result<usize>> {
        std::task::Poll::Ready(self.send(buf).map(|_| buf.len()))
    }
    fn poll_flush(self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }
    fn poll_shutdown(self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }
}
