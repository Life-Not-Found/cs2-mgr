//! GET /api/desktop: the colours of the desktop the manager runs on, for the page's "System" theme.
//! KDE: kdeglobals. Other Linux desktops: the colours GTK apps are given (gtk.css), then the desktop portal (dark or
//! light, accent). Windows: the registry. Only reads.
use serde::Serialize;

/// What is not known stays out: the page fills it from its own dark or light colours.
#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct Colors {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dark: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ink: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
}

fn hex(r: u8, g: u8, b: u8) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

#[cfg(not(windows))]
pub use linux::read;
#[cfg(windows)]
pub use windows::read;

#[cfg_attr(windows, allow(dead_code))]
mod linux {
    use super::{hex, Colors};
    use std::path::{Path, PathBuf};

    fn dir(var: &str, home: &str) -> PathBuf {
        std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(home))
    }

    pub fn read() -> Colors {
        let config = dir("XDG_CONFIG_HOME", ".config");
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_lowercase();
        let mut c = Colors::default();
        if desktop.contains("kde") {
            let own = std::fs::read_to_string(config.join("kdeglobals")).unwrap_or_default();
            c = kde(&own);
            if c.bg.is_none() {
                // A scheme that was never changed is only named there.
                let scheme = value(&own, "General", "ColorScheme").and_then(|n| scheme_file(&n)).map(|t| kde(&t)).unwrap_or_default();
                c = Colors { accent: c.accent.or(scheme.accent), bg: scheme.bg, ink: scheme.ink, dark: None };
            }
        } else {
            for f in ["gtk-4.0/gtk.css", "gtk-3.0/gtk.css"] {
                if c.bg.is_none() {
                    c = std::fs::read_to_string(config.join(f)).map(|t| gtk(&t)).unwrap_or_default();
                }
            }
        }
        if c.bg.is_none() || c.accent.is_none() {
            let p = portal().unwrap_or_default();
            if c.bg.is_none() {
                c.dark = p.dark;
                if desktop.contains("gnome") {
                    // libadwaita's window colours: GNOME has no setting for them.
                    let (bg, ink) = if p.dark == Some(true) { ("#222226", "#ffffff") } else { ("#fafafb", "#323237") };
                    (c.bg, c.ink) = (Some(bg.into()), Some(ink.into()));
                }
            }
            c.accent = c.accent.or(p.accent);
        }
        c
    }

    fn scheme_file(name: &str) -> Option<String> {
        let share = std::env::var("XDG_DATA_DIRS").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        std::iter::once(dir("XDG_DATA_HOME", ".local/share")).chain(share.split(':').map(PathBuf::from)).find_map(|d| std::fs::read_to_string(d.join("color-schemes").join(Path::new(name).file_name()?).with_extension("colors")).ok())
    }

    /// `key` in `[group]` of a KDE settings file.
    fn value(text: &str, group: &str, key: &str) -> Option<String> {
        let mut inside = false;
        for l in text.lines().map(str::trim) {
            if l.starts_with('[') {
                inside = l.strip_prefix('[').and_then(|l| l.strip_suffix(']')) == Some(group);
            } else if inside {
                if let Some((k, v)) = l.split_once('=') {
                    if k.trim() == key {
                        return Some(v.trim().to_string());
                    }
                }
            }
        }
        None
    }

    /// `36,39,58`, `36,39,58,255` or `#24273a`.
    fn color(v: &str) -> Option<String> {
        let v = v.trim();
        if let Some(h) = v.strip_prefix('#') {
            if !h.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            return match h.len() {
                3 => Some(format!("#{}", h.chars().flat_map(|c| [c, c]).collect::<String>()).to_lowercase()),
                6 | 8 => Some(format!("#{}", &h[..6]).to_lowercase()),
                _ => None,
            };
        }
        let n: Vec<u8> = v.split(',').take(3).map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
        (n.len() == 3).then(|| hex(n[0], n[1], n[2]))
    }

    pub(super) fn kde(text: &str) -> Colors {
        let get = |g: &str, k: &str| value(text, g, k).and_then(|v| color(&v));
        Colors {
            dark: None,
            bg: get("Colors:Window", "BackgroundNormal"),
            ink: get("Colors:Window", "ForegroundNormal"),
            accent: get("General", "AccentColor").or_else(|| get("Colors:Selection", "BackgroundNormal")).or_else(|| get("Colors:Window", "DecorationFocus")),
        }
    }

    /// `@define-color window_bg_color #24273a;`: how themes give GTK apps their colours.
    pub(super) fn gtk(text: &str) -> Colors {
        let get = |names: &[&str]| {
            names.iter().find_map(|n| {
                text.lines().filter_map(|l| l.trim().strip_prefix("@define-color")?.trim().strip_prefix(n)).find(|r| r.starts_with(char::is_whitespace)).and_then(|r| {
                    let v = r.trim().trim_end_matches(';').trim();
                    color(v.strip_prefix("rgb(").and_then(|v| v.strip_suffix(')')).unwrap_or(v))
                })
            })
        };
        Colors { dark: None, bg: get(&["window_bg_color", "theme_bg_color"]), ink: get(&["window_fg_color", "theme_fg_color"]), accent: get(&["accent_color", "accent_bg_color", "theme_selected_bg_color"]) }
    }

    /// The portal's answer through whichever D-Bus tool there is.
    fn portal() -> Option<Colors> {
        const APPEARANCE: &str = "org.freedesktop.appearance";
        let (name, path, iface) = ("org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.Settings");
        let run = |tool: &str, args: &[&str]| {
            let o = std::process::Command::new(tool).args(args).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok()?;
            o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
        };
        run("busctl", &["--user", "--timeout=2", "call", name, path, iface, "ReadAll", "as", "1", APPEARANCE])
            .or_else(|| run("gdbus", &["call", "--session", "--timeout", "2", "--dest", name, "--object-path", path, "--method", &format!("{iface}.ReadAll"), &format!("['{APPEARANCE}']")]))
            .map(|t| appearance(&t))
    }

    /// busctl: `"color-scheme" u 1 "accent-color" (ddd) 0.5 0.6 0.9`, gdbus: `'color-scheme': <uint32 1>, 'accent-color': <(0.5, 0.6, 0.9)>`.
    pub(super) fn appearance(text: &str) -> Colors {
        let numbers = |key: &str, n: usize| -> Option<Vec<f64>> {
            let rest = text.split_once(key)?.1.replace("uint32", "");
            let v: Vec<f64> = rest.split(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | 'e'))).filter_map(|p| p.parse().ok()).take(n).collect();
            (v.len() == n).then_some(v)
        };
        Colors {
            dark: numbers("color-scheme", 1).and_then(|v| match v[0] as i32 {
                1 => Some(true),
                2 => Some(false),
                _ => None,
            }),
            // Out of range = no accent chosen.
            accent: numbers("accent-color", 3).filter(|v| v.iter().all(|x| (0.0..=1.0).contains(x))).map(|v| {
                let b = |x: f64| (x * 255.0).round() as u8;
                hex(b(v[0]), b(v[1]), b(v[2]))
            }),
            ..Default::default()
        }
    }
}

#[cfg(windows)]
mod windows {
    use super::{hex, Colors};
    use std::ffi::c_void;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(key: isize, sub: *const u16, name: *const u16, flags: u32, kind: *mut u32, data: *mut c_void, size: *mut u32) -> i32;
    }
    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
    const RRF_RT_REG_DWORD: u32 = 0x10;

    fn dword(sub: &str, name: &str) -> Option<u32> {
        let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (sub, name, mut v, mut size) = (w(sub), w(name), 0u32, 4u32);
        // SAFETY: both names end in 0, and `size` is the size of `v`.
        let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, sub.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), (&mut v as *mut u32).cast(), &mut size) };
        (r == 0).then_some(v)
    }

    pub fn read() -> Colors {
        let light = dword(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "AppsUseLightTheme") != Some(0);
        // Windows 11's window colours; the setting is only "light" or "dark".
        let (bg, ink) = if light { ("#f3f3f3", "#1a1a1a") } else { ("#202020", "#ffffff") };
        // 0xAABBGGRR
        let accent = dword(r"Software\Microsoft\Windows\DWM", "AccentColor").map(|v| hex(v as u8, (v >> 8) as u8, (v >> 16) as u8));
        Colors { dark: Some(!light), bg: Some(bg.into()), ink: Some(ink.into()), accent }
    }
}

#[cfg(test)]
mod tests {
    use super::linux::*;
    use super::*;

    fn c(dark: Option<bool>, bg: Option<&str>, ink: Option<&str>, accent: Option<&str>) -> Colors {
        let s = |v: Option<&str>| v.map(String::from);
        Colors { dark, bg: s(bg), ink: s(ink), accent: s(accent) }
    }

    #[test]
    fn kde_colours() {
        let t = "[Colors:Selection]\nBackgroundNormal=138,173,244\n\n[Colors:Window]\nBackgroundAlternate=30,32,48\nBackgroundNormal=36,39,58\nForegroundNormal=202,211,245\n[Colors:Window][Inactive]\nBackgroundNormal=1,1,1\n[General]\nColorScheme=untitled\n";
        assert_eq!(kde(t), c(None, Some("#24273a"), Some("#cad3f5"), Some("#8aadf4")));
        assert_eq!(kde(&t.replace("ColorScheme=untitled", "AccentColor=233,100,58")).accent.as_deref(), Some("#e9643a"), "an accent the user picked wins");
        assert_eq!(kde("[General]\nColorScheme=BreezeDark\nAccentColor=#3daee9\n"), c(None, None, None, Some("#3daee9")));
        assert_eq!(kde("[Colors:Window]\nBackgroundNormal=300,1\n"), Colors::default());
    }

    #[test]
    fn gtk_colours() {
        let t = "@define-color accent_color #8aadf4;\n@define-color accent_bg_color #111111;\n  @define-color window_bg_color rgb(36, 39, 58);\n@define-color window_fg_color #CAD3F5;\n";
        assert_eq!(gtk(t), c(None, Some("#24273a"), Some("#cad3f5"), Some("#8aadf4")));
        assert_eq!(gtk("@define-color window_bg_color @view_bg_color;\n@define-color window_bg_color_backdrop #fff;\n"), Colors::default());
    }

    #[test]
    fn portal_answers() {
        let busctl = r#"a{sa{sv}} 1 "org.freedesktop.appearance" 4 "contrast" u 0 "color-scheme" u 1 "reduced-motion" u 0 "accent-color" (ddd) 0.541176 0.678431 0.956863"#;
        assert_eq!(appearance(busctl), c(Some(true), None, None, Some("#8aadf4")));
        let gdbus = "({'org.freedesktop.appearance': {'color-scheme': <uint32 2>, 'accent-color': <(0.0, 0.5, 1.0)>}},)";
        assert_eq!(appearance(gdbus), c(Some(false), None, None, Some("#0080ff")));
        assert_eq!(appearance("({'org.freedesktop.appearance': {'color-scheme': <uint32 0>, 'accent-color': <(-1.0, -1.0, -1.0)>}},)"), Colors::default());
    }
}
