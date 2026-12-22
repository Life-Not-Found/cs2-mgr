//! Windows: run the server in a pseudo console (ConPTY, Windows 10 1809 and newer). CS2's Windows server reads its
//! console input only from a real console: with a pipe for stdin it logs
//! "CTextConsoleWin::GetLine: !GetNumberOfConsoleInputEvents" every frame and never sees a command, `quit` included.
//! In a pseudo console what we write arrives as typed keys and its output comes back through a pipe, like a pty on
//! Linux. CreatePseudoConsole is looked up at run time, so the manager still starts on older Windows (and falls back
//! to pipes there).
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
