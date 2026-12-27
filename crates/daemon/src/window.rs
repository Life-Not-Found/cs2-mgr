//! The manager in a window of its own instead of a browser tab: the same page from the same address, drawn by the
//! system's web view (WebView2 on Windows, WebKitGTK on Linux) through wry and tao. Only in builds with the `window`
//! feature. Closing the window closes the manager it started; a window opened on a manager that already runs only shows
//! it. The window lives on the main thread, the manager on its own.

use crate::{api::AppState, config::Config, open};
use std::{
    path::{Path, PathBuf},
    sync::{mpsc, Arc},
    time::Duration,
};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    window::{Icon, Theme, Window, WindowBuilder},
};
use wry::{NewWindowResponse, WebContext, WebView, WebViewBuilder};

const TITLE: &str = "CS2//MGR";
/// How long the page gets to answer that the window may close, and the manager to finish.
const ANSWER: Duration = Duration::from_secs(3);
const FINISH: Duration = Duration::from_secs(20);

enum Say {
    /// A message from the page (window.ipc.postMessage).
    Page(String),
    /// Come to the front: the manager was started again. Holds Wayland's permission to take the focus, if it came.
    Show(Option<String>),
    /// The manager ended, with what went wrong.
    Ended(Result<(), String>),
    /// The page or the manager had its time (`ANSWER`, `FINISH`); the number says which try to close that was.
    TimeUp(u32),
}

/// The window opens unless told otherwise, or when there is no screen (a server, SSH).
pub fn wanted(args: &[String]) -> bool {
    let has = |names: &[&str]| args.iter().any(|a| names.contains(&a.as_str()));
    if has(&["--browser", "--headless", "--stop", "--version", "-V", "--help", "-h"]) {
        return false;
    }
    let set = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
    cfg!(any(windows, target_os = "macos")) || set("WAYLAND_DISPLAY") || set("DISPLAY")
}

/// Runs the manager in its window. Returns only when there is no display to put one on.
pub fn main() {
    #[cfg(target_os = "linux")]
    {
        // NVIDIA's driver and WebKitGTK disagree about explicit sync on Wayland: a blank window or an exit at the start.
        if Path::new("/proc/driver/nvidia/version").exists() && std::env::var_os("__NV_DISABLE_EXPLICIT_SYNC").is_none() {
            std::env::set_var("__NV_DISABLE_EXPLICIT_SYNC", "1");
        }
        // The desktop finds the window's name and icon by this (cs2-mgr.desktop).
        gtk::glib::set_prgname(Some("cs2-mgr"));
        if gtk::init().is_err() {
            return;
        }
    }
    std::process::exit(match start() {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    })
}

fn start() -> Result<(), String> {
    let events = EventLoopBuilder::<Say>::with_user_event().build();
    let to = events.create_proxy();
    let cfg = match Config::load() {
        Ok(c) => c,
        Err(e) => return show_error(events, &e),
    };
    let mut own = None;
    if open::running(&cfg) {
        if open::show(&cfg) {
            return Ok(());
        }
    } else {
        match manager(&cfg, &to) {
            Ok(m) => own = Some(m),
            // Started twice at once: the other one has the address by now, and the window.
            Err(_) if open::running(&cfg) && open::show(&cfg) => return Ok(()),
            Err(e) => return show_error(events, &e),
        }
    }
    #[cfg(target_os = "linux")]
    desktop_entry(&cfg.data_dir);
    let file = cfg.data_dir.join("window.json");
    let size = Size::read(&file);
    let window = match new_window(&events, &size) {
        Ok(w) => w,
        Err(e) => return no_view(&cfg, own, &e),
    };
    let mut context = WebContext::new(Some(cfg.data_dir.join("window")));
    let view = match page(&window, &mut context, &cfg, own.is_some(), size.back(), &to) {
        Ok(v) => v,
        Err(e) => {
            drop(window);
            return no_view(&cfg, own, &e);
        }
    };
    let (mut tries, mut waiting, mut finishing) = (0u32, false, false);
    events.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        let _ = &context;
        // Closes the window for the user at once; the manager may need a moment more.
        let finish = |tries: &mut u32, finishing: &mut bool, flow: &mut ControlFlow| {
            Size::of(&window, &file).write(&file);
            window.set_visible(false);
            match &own {
                Some(m) => {
                    *finishing = true;
                    *tries += 1;
                    m.state.quit.notify_one();
                    time_up(&to, *tries, FINISH);
                }
                None => *flow = ControlFlow::Exit,
            }
        };
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } if !finishing => {
                // The page saves what is still on its way and asks when something would be lost. Closing it a second time
                // while it says nothing at all closes it for sure.
                tries += 1;
                if waiting || view.evaluate_script("window.cs2mClose ? cs2mClose() : window.ipc.postMessage('close')").is_err() {
                    return finish(&mut tries, &mut finishing, flow);
                }
                waiting = true;
                time_up(&to, tries, ANSWER);
            }
            Event::UserEvent(Say::TimeUp(n)) if n == tries => {
                if finishing {
                    *flow = ControlFlow::Exit;
                } else if waiting {
                    finish(&mut tries, &mut finishing, flow);
                }
            }
            Event::UserEvent(Say::Page(m)) => match m.split_once('\n').unwrap_or((&m, "")) {
                ("close", _) if !finishing => finish(&mut tries, &mut finishing, flow),
                // It shows a question: no hurry any more.
                ("asking", _) => waiting = false,
                // The frame and what shows before the page does follow the page's theme.
                ("theme", rest) => {
                    let (kind, bg) = rest.split_once('\n').unwrap_or((rest, ""));
                    let size = Size { light: kind == "light", bg: bg.into(), ..Size::of(&window, &file) };
                    window.set_theme(Some(size.theme()));
                    let _ = view.set_background_color(size.back());
                    size.write(&file);
                }
                ("save", rest) => {
                    let (name, text) = rest.split_once('\n').unwrap_or((rest, ""));
                    let (path, error) = match save(name, text) {
                        Ok(p) => (p.display().to_string(), String::new()),
                        Err(e) => (String::new(), e),
                    };
                    let _ = view.evaluate_script(&format!("cs2mSaved({}, {})", serde_json::json!(path), serde_json::json!(error)));
                }
                _ => {}
            },
            Event::UserEvent(Say::Show(token)) if !finishing => to_front(&window, token),
            // --stop, Ctrl-C or an update. The new version opens a window of its own.
            Event::UserEvent(Say::Ended(r)) => {
                if !finishing {
                    Size::of(&window, &file).write(&file);
                }
                if let Err(e) = &r {
                    eprintln!("error: {e}");
                }
                *flow = ControlFlow::ExitWithCode(r.is_err() as i32);
            }
            _ => {}
        }
    })
}

fn time_up(to: &EventLoopProxy<Say>, n: u32, after: Duration) {
    let to = to.clone();
    std::thread::spawn(move || {
        std::thread::sleep(after);
        let _ = to.send_event(Say::TimeUp(n));
    });
}

/// The manager on its own thread.
struct Manager {
    state: Arc<AppState>,
    /// What it ended with, once it has.
    ended: mpsc::Receiver<Result<(), String>>,
}

/// Starts the manager and waits until it listens.
fn manager(cfg: &Config, to: &EventLoopProxy<Say>) -> Result<Manager, String> {
    let (end, ended) = mpsc::channel();
    let (tx, rx) = mpsc::channel();
    let (cfg, to) = (cfg.clone(), to.clone());
    std::thread::spawn(move || {
        let up = {
            let to = to.clone();
            move |state: &Arc<AppState>| {
                *state.show.lock().unwrap() = Some(Box::new(move |token| { let _ = to.send_event(Say::Show(token)); }));
                let _ = tx.send(state.clone());
            }
        };
        let r = crate::runtime().block_on(crate::run(cfg, up));
        let _ = end.send(r.clone());
        let _ = to.send_event(Say::Ended(r));
    });
    // No answer: `up` was dropped without a call, so it ended before it listened.
    match rx.recv() {
        Ok(state) => Ok(Manager { state, ended }),
        Err(_) => Err(ended.recv().ok().and_then(Result::err).unwrap_or_else(|| "the manager closed while it was starting".into())),
    }
}

fn new_window(events: &tao::event_loop::EventLoop<Say>, size: &Size) -> Result<Window, String> {
    let room = room(events);
    let (width, height, maximized) = size.on(room);
    let b = WindowBuilder::new()
        .with_title(TITLE)
        .with_inner_size(LogicalSize::new(width, height))
        .with_min_inner_size(LogicalSize::new(720.0, 480.0))
        .with_maximized(maximized)
        .with_theme(Some(size.theme()))
        .with_window_icon(icon(32));
    #[cfg(windows)]
    let b = tao::platform::windows::WindowBuilderExtWindows::with_taskbar_icon(b, icon(256));
    // Windows puts a new window a little further down and right each time: a tight fit would end behind the taskbar.
    #[cfg(windows)]
    let b = match room {
        Some((w, h)) if (width, height) != (size.width, size.height) => {
            b.with_position(tao::dpi::LogicalPosition::new(((w - width) / 2.0 - 8.0).max(0.0), ((h - height - 40.0) / 2.0).max(0.0)))
        }
        _ => b,
    };
    b.build(events).map_err(|e| format!("could not open a window: {e}"))
}

/// The screen without its taskbar or panels, in the units of the window's size. None = not known.
#[cfg(windows)]
fn room(events: &tao::event_loop::EventLoop<Say>) -> Option<(f64, f64)> {
    #[link(name = "user32")]
    extern "system" {
        fn SystemParametersInfoW(action: u32, param: u32, out: *mut std::ffi::c_void, ini: u32) -> i32;
    }
    const SPI_GETWORKAREA: u32 = 0x30;
    let mut r = [0i32; 4]; // left, top, right, bottom
    // SAFETY: the call writes one RECT, four 32-bit numbers.
    let ok = unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, r.as_mut_ptr().cast(), 0) } != 0;
    let scale = events.primary_monitor().map_or(1.0, |m| m.scale_factor());
    ok.then(|| (f64::from(r[2] - r[0]) / scale, f64::from(r[3] - r[1]) / scale))
}

/// The same; of several screens the largest, since Wayland does not say which one the window will be on.
#[cfg(target_os = "linux")]
fn room(_: &tao::event_loop::EventLoop<Say>) -> Option<(f64, f64)> {
    use gtk::prelude::MonitorExt;
    let d = gtk::gdk::Display::default()?;
    let areas = (0..d.n_monitors()).filter_map(|i| d.monitor(i)).map(|m| m.workarea());
    areas.map(|a| (f64::from(a.width()), f64::from(a.height()))).max_by(|a, b| (a.0 * a.1).total_cmp(&(b.0 * b.1)))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn room(_: &tao::event_loop::EventLoop<Say>) -> Option<(f64, f64)> {
    None
}

/// The manager's page in the window. Links to anything but the manager open where they belong: the browser, Steam.
fn page(window: &Window, context: &mut WebContext, cfg: &Config, mine: bool, back: (u8, u8, u8, u8), to: &EventLoopProxy<Say>) -> Result<WebView, String> {
    let (home, to) = (open::base(cfg), to.clone());
    let about = serde_json::json!({ "mine": mine, "stopsServer": mine && cfg!(windows) });
    let b = WebViewBuilder::new_with_web_context(context)
        .with_background_color(back)
        .with_clipboard(true)
        .with_hotkeys_zoom(true)
        .with_initialization_script(format!("window.cs2mWin = {about};"))
        .with_ipc_handler(move |r| { let _ = to.send_event(Say::Page(r.into_body())); })
        .with_navigation_handler(move |url| {
            let own = is_ours(&home, &url);
            if !own {
                open::external(&url);
            }
            own
        })
        .with_new_window_req_handler(|url, _| {
            open::external(&url);
            NewWindowResponse::Deny
        })
        .with_url(open::address(cfg));
    build(b, window)
}

/// The manager's own pages, and the empty one a web view starts with.
fn is_ours(home: &str, url: &str) -> bool {
    url == "about:blank" || url.strip_prefix(home).is_some_and(|r| r.is_empty() || r.starts_with(['/', '?', '#']))
}

fn build(b: WebViewBuilder, window: &Window) -> Result<WebView, String> {
    #[cfg(target_os = "linux")]
    let v = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        b.build_gtk(window.default_vbox().ok_or("the window has no room for a page")?)
    };
    #[cfg(not(target_os = "linux"))]
    let v = b.build(window);
    let v = v.map_err(|e| e.to_string())?;
    #[cfg(target_os = "linux")]
    full_frame_rate(&v, window);
    Ok(v)
}

/// As many frames as the screen shows, like a browser. Two things hold a page at 60 a second on faster screens:
/// - WebKit itself, near 60 whatever the screen does. The switch is only in WebKitGTK's list of features (2.42 and
///   later), which the Rust bindings leave out.
/// - GTK 3 on Wayland: painting with GL it never asks the desktop when a frame was shown, and waits a fixed 1/60 s
///   between paints instead. That wait is only set while its clock is not held, so the clock is held from each paint
///   until shortly after it (as GTK does while it waits for the desktop). WebKit paints when the screen refreshes, so it
///   sets the pace.
#[cfg(target_os = "linux")]
fn full_frame_rate(view: &WebView, window: &Window) {
    use gtk::prelude::*;
    use gtk::glib::object::ObjectType;
    use std::ffi::{c_char, c_void, CStr};
    extern "C" {
        fn webkit_web_view_get_settings(view: *mut c_void) -> *mut c_void;
        fn webkit_settings_get_all_features() -> *mut c_void;
        fn webkit_settings_set_feature_enabled(settings: *mut c_void, feature: *mut c_void, on: i32);
        fn webkit_feature_list_get_length(list: *mut c_void) -> usize;
        fn webkit_feature_list_get(list: *mut c_void, i: usize) -> *mut c_void;
        fn webkit_feature_list_unref(list: *mut c_void);
        fn webkit_feature_get_identifier(feature: *mut c_void) -> *const c_char;
        fn gdk_window_freeze_toplevel_updates_libgtk_only(window: *mut c_void);
        fn gdk_window_thaw_toplevel_updates_libgtk_only(window: *mut c_void);
    }
    let web = wry::WebViewExtUnix::webview(view);
    // SAFETY: the view is alive; the settings belong to it, the features to the list, which is ours until the unref.
    unsafe {
        let settings = webkit_web_view_get_settings(web.as_ptr().cast());
        let list = webkit_settings_get_all_features();
        for i in 0..webkit_feature_list_get_length(list) {
            let f = webkit_feature_list_get(list, i);
            if CStr::from_ptr(webkit_feature_get_identifier(f)).to_bytes().starts_with(b"PreferPageRenderingUpdatesNear60FPS") {
                webkit_settings_set_feature_enabled(settings, f, 0);
            }
        }
        webkit_feature_list_unref(list);
    }
    let window = tao::platform::unix::WindowExtUnix::gtk_window(window);
    // GTK fills the window behind the page on the CPU before every frame: 8 ms of each on a 4K screen, for nothing.
    window.set_app_paintable(true);
    let Some(surface) = window.window() else { return };
    if !surface.display().backend().is_wayland() {
        return;
    }
    let Some(clock) = surface.frame_clock() else { return };
    clock.connect_after_paint(move |_| {
        let surface = surface.clone();
        // SAFETY: a live window (the closure below holds it); every freeze gets its one thaw.
        unsafe { gdk_window_freeze_toplevel_updates_libgtk_only(surface.as_ptr().cast()) };
        // Not at once: something GTK animates itself would paint without a pause.
        gtk::glib::timeout_add_local_once(Duration::from_millis(2), move || {
            if !surface.is_destroyed() {
                // SAFETY: as above.
                unsafe { gdk_window_thaw_toplevel_updates_libgtk_only(surface.as_ptr().cast()) };
            }
        });
    });
}

fn to_front(window: &Window, token: Option<String>) {
    window.set_minimized(false);
    #[cfg(target_os = "linux")]
    if let Some(t) = token {
        gtk::prelude::GtkWindowExt::set_startup_id(tao::platform::unix::WindowExtUnix::gtk_window(window), &t);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = token;
    window.set_focus();
}

/// There is no terminal to read what went wrong in: a window says it.
fn show_error(events: tao::event_loop::EventLoop<Say>, error: &str) -> Result<(), String> {
    eprintln!("error: {error}");
    let text = error.replace('&', "&amp;").replace('<', "&lt;");
    let html = format!(
        "<!DOCTYPE html><meta charset=utf-8><style>body{{margin:0;padding:32px;background:#0b0d0f;color:#dfe4ea;font:15px/1.5 system-ui,sans-serif}}\
         h1{{font-size:18px;color:#f5a524;margin:0 0 12px}}p{{white-space:pre-wrap;overflow-wrap:anywhere;user-select:text}}</style>\
         <h1>CS2//MGR could not start</h1><p>{text}</p>"
    );
    let window = new_window(&events, &Size { width: 720.0, height: 480.0, ..Size::default() })?;
    // Its own folder: the data folder may be what is wrong.
    let mut context = WebContext::new(Some(std::env::temp_dir().join("cs2-mgr-window")));
    let view = match build(WebViewBuilder::new_with_web_context(&mut context).with_html(html), &window) {
        Ok(v) => v,
        Err(_) => {
            message(&format!("CS2//MGR could not start.\n\n{error}"));
            return Err(error.into());
        }
    };
    events.run(move |event, _, flow| {
        let _ = (&window, &view, &context);
        *flow = match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => ControlFlow::ExitWithCode(1),
            _ => ControlFlow::Wait,
        };
    })
}

/// No web view on this PC: the page goes to the browser, and the manager runs until it is told to stop.
fn no_view(cfg: &Config, own: Option<Manager>, why: &str) -> Result<(), String> {
    eprintln!("no window ({why}); opening the page in the browser");
    open::page(cfg);
    let Some(Manager { state, ended }) = own else { return Ok(()) };
    *state.show.lock().unwrap() = None; // started again, it opens the page in the browser again
    if cfg!(windows) {
        // On its own thread: --stop or an update must not wait for somebody to press OK.
        std::thread::spawn(move || {
            if message("CS2//MGR is open in your browser: its own window needs Microsoft's WebView2 Runtime, which this PC does not have.\n\nOK closes CS2//MGR, and the game server with it.") {
                state.quit.notify_one();
            }
        });
    }
    ended.recv().unwrap_or(Ok(()))
}

/// Shows a text until it is answered; false when that did not work.
#[cfg(windows)]
fn message(text: &str) -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(owner: isize, text: *const u16, title: *const u16, kind: u32) -> i32;
    }
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    // SAFETY: two zero-terminated strings that live through the call, and no owner window.
    unsafe { MessageBoxW(0, wide(text).as_ptr(), wide(TITLE).as_ptr(), 0x40) != 0 }
}

#[cfg(not(windows))]
fn message(text: &str) -> bool {
    eprintln!("{text}");
    true
}

/// Writes a file the page made into the Downloads folder, beside one that has its name already.
fn save(name: &str, text: &str) -> Result<PathBuf, String> {
    let dirs = directories::UserDirs::new().ok_or("no home folder")?;
    let dir = dirs.download_dir().unwrap_or_else(|| dirs.home_dir());
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    save_in(dir, name, text)
}

fn save_in(dir: &Path, name: &str, text: &str) -> Result<PathBuf, String> {
    let name: String = name.chars().map(|c| if c.is_control() || r#"/\:*?"<>|"#.contains(c) { '_' } else { c }).collect();
    let name = name.trim_matches(['.', ' ']);
    let (stem, ext) = name.split_once('.').unwrap_or((name, "json"));
    for n in 1..1000 {
        let path = dir.join(if n == 1 { format!("{stem}.{ext}") } else { format!("{stem} ({n}).{ext}") });
        match std::fs::File::options().write(true).create_new(true).open(&path) {
            Ok(mut f) => return std::io::Write::write_all(&mut f, text.as_bytes()).map(|_| path.clone()).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
    }
    Err(format!("{} is full of files called {name}", dir.display()))
}

/// The window's size, kept in window.json.
#[derive(serde::Serialize, serde::Deserialize, Debug, PartialEq)]
#[serde(default)]
struct Size {
    width: f64,
    height: f64,
    maximized: bool,
    /// The page's theme, as it last said: the next window starts in it instead of flashing dark.
    light: bool,
    bg: String,
}

impl Default for Size {
    fn default() -> Self {
        Size { width: 1440.0, height: 900.0, maximized: false, light: false, bg: String::new() }
    }
}

impl Size {
    fn read(file: &Path) -> Size {
        let s: Size = std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        if (300.0..20000.0).contains(&s.width) && (200.0..20000.0).contains(&s.height) { s } else { Size::default() }
    }

    /// Width, height and maximized on a screen with this much room. A window that does not fit would have its edges off
    /// the screen or behind the taskbar: it starts maximized, with a size that fits to go back to.
    fn on(&self, room: Option<(f64, f64)>) -> (f64, f64, bool) {
        const FRAME: (f64, f64) = (16.0, 40.0);
        match room.filter(|r| r.0 > 0.0 && r.1 > 0.0) {
            Some((w, h)) if self.width + FRAME.0 > w || self.height + FRAME.1 > h => {
                (self.width.min((w * 0.9).round()), self.height.min((h * 0.85).round()), true)
            }
            _ => (self.width, self.height, self.maximized),
        }
    }

    /// A maximized window keeps the size it goes back to.
    fn of(window: &Window, file: &Path) -> Size {
        if window.is_maximized() {
            return Size { maximized: true, ..Size::read(file) };
        }
        // Without the frame GTK draws itself on some Wayland desktops: with it the window would grow at every start.
        #[cfg(target_os = "linux")]
        let (width, height) = {
            let (w, h) = gtk::prelude::GtkWindowExt::size(tao::platform::unix::WindowExtUnix::gtk_window(window));
            (w as f64, h as f64)
        };
        #[cfg(not(target_os = "linux"))]
        let (width, height) = {
            let s = window.inner_size().to_logical::<f64>(window.scale_factor());
            (s.width, s.height)
        };
        Size { width, height, maximized: false, ..Size::read(file) }
    }

    fn theme(&self) -> Theme {
        if self.light { Theme::Light } else { Theme::Dark }
    }

    /// The colour behind the page.
    fn back(&self) -> (u8, u8, u8, u8) {
        let part = |i: usize| self.bg.strip_prefix('#').filter(|h| h.len() == 6).and_then(|h| h.get(i..i + 2)).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (part(0), part(2), part(4)) {
            (Some(r), Some(g), Some(b)) => (r, g, b, 255),
            _ => (11, 13, 15, 255),
        }
    }

    fn write(&self, file: &Path) {
        let _ = std::fs::write(file, serde_json::to_vec(self).unwrap_or_default());
    }
}

/// On Wayland a window has no icon of its own: the desktop looks for <app id>.desktop and shows its own logo without one.
/// A package brings that file. For a program that was only downloaded or built, this writes one for the user: it is not
/// in the start menu (NoDisplay), and goes away again once a package has brought the real one.
#[cfg(target_os = "linux")]
fn desktop_entry(data_dir: &Path) {
    const MARK: &str = "X-CS2-MGR-Generated=true";
    let set = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
    let Some(own) = set("XDG_DATA_HOME").map(PathBuf::from).or_else(|| set("HOME").map(|h| Path::new(&h).join(".local/share"))) else { return };
    let own = own.join("applications/cs2-mgr.desktop");
    let old = std::fs::read_to_string(&own).ok();
    if old.as_ref().is_some_and(|t| !t.contains(MARK)) {
        return; // the user's own
    }
    let dirs = set("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    // The Nix package puts its own store folder in the list, for this program only: the desktop does not see that one.
    if std::env::split_paths(&dirs).any(|d| !d.starts_with("/nix/store") && d.join("applications/cs2-mgr.desktop").exists()) {
        if old.is_some() {
            let _ = std::fs::remove_file(&own);
        }
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let exe = match exe.with_file_name("cs2-mgr") {
        started_by if exe.ends_with(".cs2-mgr-wrapped") && started_by.exists() => started_by,
        _ => exe,
    };
    let icon = data_dir.join("window/icon.svg");
    let icon = std::path::absolute(&icon).unwrap_or(icon);
    let text = entry_text(&exe, &icon, MARK);
    let write = |file: &Path, text: &str| {
        if std::fs::read_to_string(file).is_ok_and(|t| t == text) {
            return Ok(());
        }
        std::fs::create_dir_all(file.parent().unwrap_or(Path::new("/")))?;
        std::fs::write(file, text)
    };
    if let Err(e) = write(&icon, include_str!("../ui/icon.svg")).and_then(|_| write(&own, &text)) {
        eprintln!("no icon for the window: {e}");
    }
}

#[cfg(target_os = "linux")]
fn entry_text(exe: &Path, icon: &Path, mark: &str) -> String {
    // Quoted as the desktop entry format wants it: once for the command line, once for the file.
    let mut cmd = String::new();
    for c in exe.to_string_lossy().chars() {
        match c {
            '"' | '`' | '$' => cmd.extend(['\\', '\\', c]),
            '\\' => cmd.push_str("\\\\\\\\"),
            '%' => cmd.push_str("%%"),
            c => cmd.push(c),
        }
    }
    let icon = icon.to_string_lossy().replace('\\', "\\\\");
    format!("[Desktop Entry]\nType=Application\nName=CS2//MGR\nExec=\"{cmd}\"\nIcon={icon}\nStartupWMClass=cs2-mgr\nNoDisplay=true\n{mark}\n")
}

/// ui/icon.svg as pixels: a frame with four ticks and a dot, on a 32 x 32 grid.
fn icon(px: u32) -> Option<Icon> {
    let rgba = (0..px * px).flat_map(|i| {
        let at = |n: u32| (n as f32 + 0.5) * 32.0 / px as f32 - 16.0;
        let (x, y) = (at(i % px).abs(), at(i / px).abs());
        let (near, far) = (x.min(y), x.max(y));
        let lit = (6.5..9.5).contains(&far) || (near < 1.5 && (8.0..15.0).contains(&far)) || far < 2.0;
        if lit { [0xf5, 0xa5, 0x24, 255] } else { [0x0b, 0x0d, 0x0f, 255] }
    });
    Icon::from_rgba(rgba.collect(), px, px).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn the_desktop_entry_quotes_its_program() {
        let t = entry_text(Path::new("/opt/my games/50%$x/cs2-mgr"), Path::new("/d/icon.svg"), "X-Mark=true");
        assert!(t.contains("\nExec=\"/opt/my games/50%%\\\\$x/cs2-mgr\"\n"), "{t}");
        assert!(t.contains("\nIcon=/d/icon.svg\n") && t.contains("\nX-Mark=true\n"), "{t}");
    }

    #[test]
    fn a_window_bigger_than_the_screen_starts_maximized() {
        let s = Size::default();
        assert_eq!(s.on(Some((2560.0, 1392.0))), (1440.0, 900.0, false));
        assert_eq!(s.on(Some((1280.0, 752.0))), (1152.0, 639.0, true));
        assert_eq!(s.on(Some((1920.0, 900.0))), (1440.0, 765.0, true));
        assert_eq!(s.on(None), (1440.0, 900.0, false));
        assert_eq!(Size { maximized: true, ..Size::default() }.on(Some((2560.0, 1392.0))), (1440.0, 900.0, true));
    }

    #[test]
    fn only_the_manager_opens_in_the_window() {
        let home = "http://127.0.0.1:7878";
        for url in ["http://127.0.0.1:7878", "http://127.0.0.1:7878/", "http://127.0.0.1:7878/?token=x", "about:blank"] {
            assert!(is_ours(home, url), "{url}");
        }
        for url in ["http://127.0.0.1:78781/", "http://127.0.0.1:7878.example.com/", "https://github.com/", "steam://connect/1.2.3.4:27015"] {
            assert!(!is_ours(home, url), "{url}");
        }
    }

    #[test]
    fn saved_files_get_a_free_name_inside_the_folder() {
        let dir = std::env::temp_dir().join(format!("cs2m-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let name = |n: &str| save_in(&dir, n, "{}").unwrap().strip_prefix(&dir).unwrap().to_str().unwrap().to_string();
        assert_eq!(name("Surf.cs2m-gamemode.json"), "Surf.cs2m-gamemode.json");
        assert_eq!(name("Surf.cs2m-gamemode.json"), "Surf (2).cs2m-gamemode.json");
        assert_eq!(name("../../up.json"), "_.._up.json");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn flags_decide_where_the_page_goes() {
        let w = |a: &[&str]| wanted(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert!(!w(&["--browser"]) && !w(&["--headless"]) && !w(&["--version"]) && !w(&["--stop"]));
        let screen = ["WAYLAND_DISPLAY", "DISPLAY"].iter().any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()));
        assert_eq!(w(&[]), cfg!(any(windows, target_os = "macos")) || screen);
    }
}
