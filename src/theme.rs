//! Colors that follow the active Omarchy theme while the client runs.

use ratatui::style::Color;
use std::{cell::Cell, collections::HashMap, env, fs, io, path::PathBuf, time::Duration};
use tokio::time::Instant;

pub const POLL: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub base: Color,
    pub panel: Color,
    pub out: Color,
    pub active: Color,
    pub blue: Color,
    pub warning: Color,
    pub amber: Color,
    pub mint: Color,
    pub text: Color,
    pub dim: Color,
    /// Fills of the chat tags, readable under `base` text.
    pub tags: [Color; 8],
}

const TAGS: [Color; 8] = [
    Color::Rgb(255, 138, 128),
    Color::Rgb(255, 171, 94),
    Color::Rgb(232, 212, 77),
    Color::Rgb(142, 219, 106),
    Color::Rgb(84, 214, 196),
    Color::Rgb(110, 181, 255),
    Color::Rgb(177, 151, 255),
    Color::Rgb(255, 138, 206),
];

impl Palette {
    pub const ORIGINAL: Self = Self {
        base: Color::Rgb(16, 25, 34),
        panel: Color::Rgb(23, 37, 49),
        out: Color::Rgb(28, 61, 79),
        active: Color::Rgb(37, 77, 103),
        blue: Color::Rgb(112, 201, 255),
        warning: Color::Rgb(255, 135, 128),
        amber: Color::Rgb(255, 191, 105),
        mint: Color::Rgb(120, 229, 193),
        text: Color::Rgb(228, 238, 247),
        dim: Color::Rgb(160, 182, 200),
        tags: TAGS,
    };

    /// Surfaces lean toward the accent, and every ink keeps a readable contrast on
    /// every surface, so badges with `base` text on a colored fill stay readable too.
    fn derive(
        bg: Color,
        fg: Color,
        accent: Color,
        red: Color,
        green: Color,
        yellow: Color,
    ) -> Self {
        let out = readable(mix(bg, accent, 0.2), bg, &[fg], 4.5);
        let active = readable(mix(bg, accent, 0.32), bg, &[fg], 4.5);
        let panel = mix(bg, fg, 0.05);
        let surfaces = [bg, panel, out, active];
        let ink = |c| readable(c, fg, &surfaces, 3.0);
        Self {
            base: bg,
            panel,
            out,
            active,
            blue: ink(accent),
            warning: ink(red),
            amber: ink(yellow),
            mint: ink(green),
            text: fg,
            dim: ink(mix(fg, bg, 0.4)),
            tags: TAGS.map(|c| readable(c, fg, &[bg], 4.5)),
        }
    }
}

// The UI is drawn only from the main task, which `block_on` keeps on the main thread.
thread_local! {
    static CURRENT: Cell<Palette> = const { Cell::new(Palette::ORIGINAL) };
}

pub fn current() -> Palette {
    CURRENT.get()
}

/// Rereads the theme files at most once per `POLL`.
pub struct Watch {
    dirs: Vec<PathBuf>,
    /// Sources after the last one that loaded are stale, so a switch that briefly removes
    /// the current directory does not fall back to them.
    limit: usize,
    next: Instant,
}

impl Watch {
    pub fn from_env() -> Self {
        let home = |dir| env::var_os("HOME").map(|h| PathBuf::from(h).join(dir));
        let xdg = |var| {
            env::var_os(var)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        // Omarchy writes the theme to ~/.local/state; ~/.config is where older releases kept it.
        let mut dirs: Vec<_> = [
            home(".local/state"),
            xdg("XDG_STATE_HOME"),
            home(".config"),
            xdg("XDG_CONFIG_HOME"),
        ]
        .into_iter()
        .flatten()
        .map(|d| d.join("omarchy/current/theme"))
        .collect();
        dirs.dedup();
        Self {
            limit: dirs.len(),
            dirs,
            next: Instant::now(),
        }
    }

    /// True when the palette changed. A missing or broken file keeps the last good palette,
    /// so a theme switch caught halfway does not flash.
    pub fn tick(&mut self, now: Instant) -> bool {
        if now < self.next {
            return false;
        }
        self.next = now + POLL;
        let Some((i, p)) = load(&self.dirs[..self.limit]) else {
            return false;
        };
        self.limit = i + 1;
        let changed = p != CURRENT.get();
        CURRENT.set(p);
        changed
    }
}

/// The first existing file decides, so a broken current theme never falls through to an older one.
fn load(dirs: &[PathBuf]) -> Option<(usize, Palette)> {
    for (i, path) in dirs
        .iter()
        .enumerate()
        .flat_map(|(i, d)| [d.join("colors.toml"), d.join("alacritty.toml")].map(|p| (i, p)))
    {
        match fs::read_to_string(path) {
            Ok(text) => return parse(&text).map(|p| (i, p)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    None
}

/// Reads flat `colors.toml` keys or the legacy `alacritty.toml` color tables.
fn parse(text: &str) -> Option<Palette> {
    let mut colors = HashMap::new();
    let mut prefix = Some("");
    for line in text.lines().map(str::trim) {
        if let Some(section) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            prefix = match section.trim() {
                "colors.primary" | "colors.normal" => Some(""),
                "colors.bright" => Some("bright_"),
                _ => None,
            };
        } else if let (Some(prefix), Some((key, value))) = (prefix, line.split_once('='))
            && let Some(color) = hex(value)
        {
            colors.insert(format!("{prefix}{}", key.trim()), color);
        }
    }
    let get = |keys: &[&str]| keys.iter().find_map(|k| colors.get(*k).copied());
    let original = Palette::ORIGINAL;
    let fg = get(&["foreground", "fg", "color7"])?;
    // An accent equal to the text would make the focus invisible.
    let accent = get(&["accent"]).filter(|a| *a != fg);
    Some(Palette::derive(
        get(&["background", "bg", "color0"])?,
        fg,
        accent
            .or_else(|| get(&["blue", "color4"]))
            .unwrap_or(original.blue),
        get(&["red", "color1"]).unwrap_or(original.warning),
        get(&["green", "color2"]).unwrap_or(original.mint),
        get(&["yellow", "color3"]).unwrap_or(original.amber),
    ))
}

/// A quoted `#rrggbb` or `0xrrggbb`, optionally followed by a comment.
fn hex(value: &str) -> Option<Color> {
    let value = value.trim();
    let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let (inner, _) = value[1..].split_once(quote)?;
    let digits = inner
        .strip_prefix('#')
        .or_else(|| inner.strip_prefix("0x"))?;
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(digits, 16).ok()?;
    Some(Color::Rgb((n >> 16) as u8, (n >> 8) as u8, n as u8))
}

fn rgb(c: Color) -> [f32; 3] {
    match c {
        Color::Rgb(r, g, b) => [r, g, b].map(f32::from),
        _ => [0.0; 3],
    }
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    let (a, b) = (rgb(a), rgb(b));
    let c = |i: usize| (a[i] + (b[i] - a[i]) * t).round() as u8;
    Color::Rgb(c(0), c(1), c(2))
}

fn luminance(c: Color) -> f32 {
    let [r, g, b] = rgb(c).map(|v| {
        let v = v / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// WCAG contrast ratio.
fn contrast(a: Color, b: Color) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The smallest step of `c` toward `to` that reaches `min` contrast against every color in `on`.
fn readable(c: Color, to: Color, on: &[Color], min: f32) -> Color {
    (0..=10)
        .map(|i| mix(c, to, i as f32 / 10.0))
        .find(|m| on.iter().all(|o| contrast(*m, *o) >= min))
        .unwrap_or(to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::unix::fs::symlink, path::Path};

    const DARK: &str = r##"mode = "dark"

accent = "#89b4fa"
selection = "#45475a"
background = "#1e1e2e"
foreground = "#cdd6f4"
red = "#f38ba8"
yellow = "#f9e2af"
green = "#a6e3a1"
blue = "#89b4fa"
hyprland_active_border = "rgba(8a8588ee) rgba(e2dddcee)"
"##;

    // Pale yellow and green that are unreadable on white unless darkened.
    const LIGHT: &str = r##"background = '#ffffff' # paper
foreground = '#333333'
accent = '#1e66f5'
color1 = '#d20f39'
color2 = '#b8f0a0'
color3 = '#ffe680'
"##;

    fn readable_on_surfaces(p: &Palette) {
        let surfaces = [p.base, p.panel, p.out, p.active];
        for s in surfaces {
            assert!(contrast(p.text, s) >= 4.5, "{s:?}");
            for ink in [p.blue, p.warning, p.amber, p.mint, p.dim] {
                assert!(contrast(ink, s) >= 3.0, "{ink:?} on {s:?}");
            }
        }
        for (i, tag) in p.tags.iter().enumerate() {
            assert!(contrast(p.base, *tag) >= 4.5, "{tag:?}");
            assert!(!p.tags[..i].contains(tag), "{tag:?} repeats");
        }
    }

    #[test]
    fn dark_theme() {
        let p = parse(DARK).unwrap();
        assert_eq!(p.base, Color::Rgb(0x1e, 0x1e, 0x2e));
        assert_eq!(p.text, Color::Rgb(0xcd, 0xd6, 0xf4));
        assert_eq!(p.blue, Color::Rgb(0x89, 0xb4, 0xfa));
        assert!(luminance(p.active) > luminance(p.base));
        readable_on_surfaces(&p);
    }

    #[test]
    fn light_theme() {
        let p = parse(LIGHT).unwrap();
        assert_eq!(p.base, Color::Rgb(255, 255, 255));
        assert!(luminance(p.active) < luminance(p.base));
        assert_ne!(p.amber, Color::Rgb(0xff, 0xe6, 0x80));
        readable_on_surfaces(&p);
    }

    #[test]
    fn legacy_alacritty() {
        let p = parse(
            r#"[colors.primary]
background = "0x101010"
foreground = "0xe0e0e0"

[colors.selection]
background = "0xff0000"

[colors.normal]
blue = "0x5599ff"
"#,
        )
        .unwrap();
        assert_eq!(p.base, Color::Rgb(16, 16, 16));
        assert_eq!(p.blue, Color::Rgb(0x55, 0x99, 0xff));
    }

    #[test]
    fn malformed() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("background = \"#1e1e2e\""), None);
        for bad in [
            "\"#12345\"",
            "\"#12345g\"",
            "#123456",
            "\"red\"",
            "\"#123456",
        ] {
            assert_eq!(hex(bad), None, "{bad}");
        }
        assert_eq!(hex(" \"#0A0b0C\" # note"), Some(Color::Rgb(10, 11, 12)));
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn follows_theme_switches() {
        let root = env::temp_dir().join(format!("tgtui-theme-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        write(&root.join("themes/dark/colors.toml"), DARK);
        write(&root.join("themes/light/colors.toml"), LIGHT);
        let link = root.join("current/theme");
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        CURRENT.set(Palette::ORIGINAL);
        let start = Instant::now();
        let mut watch = Watch {
            dirs: vec![root.join("missing"), link.clone()],
            limit: 2,
            next: start,
        };

        // No theme yet keeps the original colors.
        assert!(!watch.tick(start));
        assert_eq!(current(), Palette::ORIGINAL);

        symlink(root.join("themes/dark"), &link).unwrap();
        let at = |s: u32| start + POLL * s;
        assert!(watch.tick(at(1)));
        assert_eq!(current(), parse(DARK).unwrap());
        assert!(!watch.tick(at(2)), "unchanged theme");

        // Omarchy swaps the symlink, the file behind the same path changes.
        symlink(root.join("themes/light"), root.join("current/next")).unwrap();
        fs::rename(root.join("current/next"), &link).unwrap();
        assert!(
            !watch.tick(at(2) + POLL / 2),
            "polls at most once per second"
        );
        assert!(watch.tick(at(3)));
        assert_eq!(current(), parse(LIGHT).unwrap());

        // A half-written file or a moment without the link keeps the last good palette.
        fs::write(root.join("themes/light/colors.toml"), "background = \"#ff").unwrap();
        assert!(!watch.tick(at(4)));
        fs::remove_file(&link).unwrap();
        assert!(!watch.tick(at(5)));
        assert_eq!(current(), parse(LIGHT).unwrap());

        CURRENT.set(Palette::ORIGINAL);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn aliases_and_accent_like_text() {
        let p =
            parse("bg = \"#101010\"\nfg = \"#e0e0e0\"\naccent = \"#e0e0e0\"\ncolor4 = \"#5599ff\"")
                .unwrap();
        assert_eq!(p.base, Color::Rgb(16, 16, 16));
        assert_eq!(p.blue, Color::Rgb(0x55, 0x99, 0xff));
        let p = parse("color0 = \"#101010\"\ncolor7 = \"#e0e0e0\"").unwrap();
        assert_eq!(p.text, Color::Rgb(0xe0, 0xe0, 0xe0));
    }

    #[test]
    fn directory_swap_ignores_stale_config() {
        let root = env::temp_dir().join(format!("tgtui-swap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (state, config) = (root.join("state/theme"), root.join("config/theme"));
        write(&config.join("colors.toml"), DARK);
        CURRENT.set(Palette::ORIGINAL);
        let start = Instant::now();
        let at = |s: u32| start + POLL * s;
        let mut watch = Watch {
            dirs: vec![state.clone(), config],
            limit: 2,
            next: start,
        };

        // A legacy config is used only until the state directory appears.
        assert!(watch.tick(at(0)));
        assert_eq!(current(), parse(DARK).unwrap());
        write(&state.join("colors.toml"), LIGHT);
        assert!(watch.tick(at(1)));
        assert_eq!(current(), parse(LIGHT).unwrap());

        // Omarchy runs `rm -rf` on the theme directory and then moves the new one in.
        fs::remove_dir_all(&state).unwrap();
        assert!(!watch.tick(at(2)), "stale config must not win");
        assert_eq!(current(), parse(LIGHT).unwrap());
        let next = DARK.replace("#1e1e2e", "#000000");
        write(&root.join("next/colors.toml"), &next);
        fs::rename(root.join("next"), &state).unwrap();
        assert!(watch.tick(at(3)));
        assert_eq!(current(), parse(&next).unwrap());

        CURRENT.set(Palette::ORIGINAL);
        fs::remove_dir_all(&root).unwrap();
    }
}
