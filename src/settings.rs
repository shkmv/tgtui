//! The settings screen and `config.json`, which keeps its choices.

use crate::{
    App, DefaultTerminal, Draft, K, Mod, Result, clean, clipboard, event,
    i18n::{self, Lang, t},
    pasted, summary,
    theme::{POLL, Watch},
};
use serde_json::{Value, json};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};
use tokio::time::Instant;
use unicode_segmentation::UnicodeSegmentation;

pub type Config = serde_json::Map<String, Value>;

/// Servers with an OpenAI-compatible API. Any other one is set by its URL.
const PROVIDERS: [(&str, &str); 7] = [
    ("Ollama", "http://127.0.0.1:11434/v1"),
    ("OpenAI", "https://api.openai.com/v1"),
    ("Anthropic", "https://api.anthropic.com/v1"),
    (
        "Gemini",
        "https://generativelanguage.googleapis.com/v1beta/openai",
    ),
    ("DeepSeek", "https://api.deepseek.com"),
    ("Mistral", "https://api.mistral.ai/v1"),
    ("OpenRouter", "https://openrouter.ai/api/v1"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Row {
    Lang,
    Sound,
    Dense,
    Provider,
    Url,
    Model,
    Key,
}

/// In the order of `Text::settings_rows`.
const ROWS: [Row; 7] = [
    Row::Lang,
    Row::Sound,
    Row::Dense,
    Row::Provider,
    Row::Url,
    Row::Model,
    Row::Key,
];

pub fn var(name: &str) -> Option<String> {
    env::var(name).ok()
}

pub fn path() -> Result<PathBuf> {
    let dir = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map_or_else(
            || env::var("HOME").map(|h| Path::new(&h).join(".config")),
            Ok,
        )?;
    Ok(dir.join("tgtui/config.json"))
}

/// The saved settings, none for a missing or blank file.
pub fn read(path: &Path) -> Result<Config> {
    let named = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    match fs::read(path) {
        Ok(bytes) if bytes.trim_ascii().is_empty() => Ok(Config::new()),
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).map_err(|e| named(&e))?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Config::new()),
        Err(e) => Err(named(&e).into()),
    }
}

/// The saved string `name`, empty when there is none.
fn text<'a>(config: &'a Config, name: &str) -> &'a str {
    config.get(name).and_then(Value::as_str).unwrap_or_default()
}

/// The chosen interface language, or `None` to follow the locale.
pub fn lang(config: &Config) -> Option<&str> {
    Some(text(config, "lang")).filter(|l| !l.trim().is_empty())
}

/// On unless turned off by `TGTUI_SOUND=0` or, without the variable, by the settings.
pub fn sound(var: Option<String>, config: &Config) -> bool {
    var.map_or(config.get("sound") != Some(&Value::Bool(false)), |v| {
        v.trim() != "0"
    })
}

fn url(config: &Config) -> &str {
    text(config, "ai_url").trim_end_matches('/')
}

/// Every server to choose from: off, the known ones, then the user's own.
fn servers(config: &Config) -> Vec<String> {
    let known = PROVIDERS.map(|(_, url)| url);
    let saved = config.get("ai_saved").and_then(Value::as_object);
    let mut own: Vec<_> = (saved.into_iter().flatten())
        .map(|(url, _)| url.as_str())
        .chain([url(config)])
        .filter(|url| !url.is_empty() && !known.contains(url))
        .collect();
    own.sort_unstable();
    own.dedup();
    let all = [""].into_iter().chain(known).chain(own);
    all.map(String::from).collect()
}

/// Makes `to` the current server. The model and key of the old one are put aside under its
/// URL and come back only with it, so a key never goes to another server.
fn switch(config: &mut Config, to: &str) {
    let old = url(config).to_string();
    if old == to {
        return;
    }
    let mut saved = match config.remove("ai_saved") {
        Some(Value::Object(saved)) => saved,
        _ => Config::new(),
    };
    let (model, key) = (config.remove("ai_model"), config.remove("ai_key"));
    // An own server stays in the list even before it has a model or a key.
    let own = !old.is_empty() && PROVIDERS.iter().all(|p| p.1 != old);
    if own || model.is_some() || key.is_some() {
        saved.insert(old, json!({"ai_model": model, "ai_key": key}));
    }
    if let Some(Value::Object(server)) = saved.remove(to) {
        for name in ["ai_model", "ai_key"] {
            set(config, name, text(&server, name));
        }
    }
    set(config, "ai_url", to);
    if !saved.is_empty() {
        config.insert("ai_saved".into(), saved.into());
    }
}

/// Erases the current server with its model and key.
fn forget(config: &mut Config) {
    let old = url(config).to_string();
    for name in ["ai_url", "ai_model", "ai_key"] {
        config.remove(name);
    }
    if let Some(Value::Object(saved)) = config.get_mut("ai_saved") {
        saved.remove(&old);
    }
}

/// Saves `value` under `name`, an empty one removes it.
fn set(config: &mut Config, name: &str, value: &str) {
    if value.is_empty() {
        config.remove(name);
    } else {
        config.insert(name.into(), value.into());
    }
}

struct Settings {
    path: PathBuf,
    /// Reads an environment variable.
    var: fn(&str) -> Option<String>,
    config: Config,
    row: usize,
    /// The new value of the selected row while it is being typed.
    edit: Option<Draft>,
    /// An error, shown instead of the description of the row.
    notice: String,
}

impl Settings {
    fn new(path: PathBuf, var: fn(&str) -> Option<String>) -> Result<Self> {
        Ok(Self {
            config: read(&path)?,
            path,
            var,
            row: 0,
            edit: None,
            notice: String::new(),
        })
    }

    /// Applies `edit` to the file as it is now. A change that cannot be saved is dropped.
    fn change(&mut self, edit: impl FnOnce(&mut Config)) -> Result<()> {
        let mut config = read(&self.path)?;
        // A model or a key typed for one server must not be saved for another.
        if url(&config) != url(&self.config) {
            self.config = config;
            self.edit = None;
            return Err(t().server_changed.into());
        }
        edit(&mut config);
        // A config kept elsewhere stays a symlink.
        let path = fs::canonicalize(&self.path).unwrap_or_else(|_| self.path.clone());
        summary::save(&path, &serde_json::to_string_pretty(&config)?)?;
        self.config = config;
        Ok(())
    }

    /// The variable that overrides `row`.
    fn forced(&self, row: Row) -> Option<&'static str> {
        let name = match row {
            Row::Lang => "TGTUI_LANG",
            Row::Sound => "TGTUI_SOUND",
            Row::Dense => return None,
            Row::Provider | Row::Url | Row::Model | Row::Key => "TGTUI_AI_URL",
        };
        // A blank language is skipped like in `Lang::detect`, the others count when set.
        (self.var)(name)
            .filter(|v| row != Row::Lang || !v.trim().is_empty())
            .map(|_| name)
    }

    fn value(&self, row: Row, app: &App) -> String {
        if let Some(name) = self.forced(row) {
            return format!("{} {name}", t().set_by);
        }
        let switch = |on| if on { t().on } else { t().off };
        let shown = |s: &str| if s.is_empty() { t().not_set } else { s }.to_string();
        let url = url(&self.config);
        match row {
            Row::Lang => match lang(&self.config).map(Lang::parse) {
                None => t().auto.into(),
                Some(Lang::Ru) => "Русский".into(),
                Some(Lang::En) => "English".into(),
            },
            Row::Sound => switch(app.bell.enabled).into(),
            Row::Dense => switch(app.dense).into(),
            Row::Provider if url.is_empty() => t().off.into(),
            Row::Provider => (PROVIDERS.iter())
                .find(|p| p.1 == url)
                .map_or(t().own_server, |p| p.0)
                .into(),
            Row::Url => shown(url),
            Row::Model => shown(text(&self.config, "ai_model")),
            Row::Key if text(&self.config, "ai_key").is_empty() => t().not_set.into(),
            Row::Key => "••••••••".into(),
        }
    }

    /// Takes the next or previous choice of the row, or starts typing its value.
    fn step(&mut self, app: &mut App, back: bool) -> Result<()> {
        let row = ROWS[self.row];
        if let Some(name) = self.forced(row) {
            return Err(format!("{} {name}", t().set_by).into());
        }
        let next = |at: usize, len: usize| (at + if back { len - 1 } else { 1 }) % len;
        match row {
            Row::Lang => {
                let at = match lang(&self.config).map(Lang::parse) {
                    None => 0,
                    Some(Lang::Ru) => 1,
                    Some(Lang::En) => 2,
                };
                let to = ["", "ru", "en"][next(at, 3)];
                self.change(|c| set(c, "lang", to))?;
                i18n::init(lang(&self.config));
                app.update_folders();
                // Loaded messages carry labels in the old language until the list reloads.
                app.stale = true;
            }
            Row::Sound => {
                let on = !app.bell.enabled;
                self.change(|c| {
                    c.insert("sound".into(), on.into());
                })?;
                app.bell.enabled = on;
            }
            Row::Dense => app.toggle_dense()?,
            Row::Provider => {
                let servers = servers(&self.config);
                let current = url(&self.config);
                let at = servers.iter().position(|s| s == current).unwrap_or(0);
                let to = &servers[next(at, servers.len())];
                self.change(|c| switch(c, to))?;
            }
            Row::Url | Row::Model | Row::Key if back => {}
            Row::Model | Row::Key if url(&self.config).is_empty() => {
                return Err(t().pick_provider.into());
            }
            Row::Url | Row::Model | Row::Key => {
                let mut draft = Draft::default();
                draft.insert(match row {
                    Row::Url => url(&self.config),
                    Row::Model => text(&self.config, "ai_model"),
                    _ => text(&self.config, "ai_key"),
                });
                self.edit = Some(draft);
            }
        }
        Ok(())
    }

    fn commit(&mut self, value: &str) -> Result<()> {
        let value = value.trim();
        match ROWS[self.row] {
            Row::Url => {
                let to = value.trim_end_matches('/');
                if !to.is_empty() {
                    summary::endpoint(to)?;
                }
                self.change(|c| {
                    if to.is_empty() {
                        forget(c)
                    } else {
                        switch(c, to)
                    }
                })
            }
            Row::Key => self.change(|c| set(c, "ai_key", value)),
            _ => self.change(|c| set(c, "ai_model", value)),
        }
    }

    /// Returns true when the screen should close.
    fn key(&mut self, app: &mut App, key: K, ctrl: bool) -> Result<bool> {
        self.notice.clear();
        if let Some(draft) = &mut self.edit {
            match key {
                K::Esc => self.edit = None,
                K::Enter => {
                    let value = draft.text.clone();
                    self.commit(&value)?;
                    self.edit = None
                }
                K::Char('v' | 'м') if ctrl => {
                    if let clipboard::Content::Text(text) = clipboard::paste()? {
                        self.paste(&text)
                    }
                }
                K::Char('u' | 'г') if ctrl => *draft = Draft::default(),
                K::Char(_) if ctrl => {}
                _ => draft.key(key),
            }
            return Ok(false);
        }
        match key {
            K::Char(_) if ctrl => {}
            K::Esc | K::Char('q' | 'й') => return Ok(true),
            K::Down | K::Tab | K::Char('j' | 'о') => self.row = (self.row + 1) % ROWS.len(),
            K::Up | K::BackTab | K::Char('k' | 'л') => {
                self.row = (self.row + ROWS.len() - 1) % ROWS.len()
            }
            K::Enter | K::Right | K::Char(' ' | 'l' | 'д') => self.step(app, false)?,
            K::Left | K::Char('h' | 'р') => self.step(app, true)?,
            _ => {}
        }
        Ok(false)
    }

    fn paste(&mut self, text: &str) {
        if let Some(draft) = &mut self.edit {
            draft.insert(clean(&pasted(text)).trim())
        }
    }

    fn draw(&self, f: &mut ratatui::Frame, app: &App) {
        let rows = ROWS.map(|row| self.value(row, app));
        // A key is never readable on screen, not even while typed.
        let edit = self.edit.as_ref().map(|draft| {
            let shown = |s: &str| {
                if ROWS[self.row] == Row::Key {
                    "•".repeat(s.graphemes(true).count())
                } else {
                    s.to_string()
                }
            };
            let (before, after) = draft.text.split_at(draft.cursor);
            let mut copy = Draft::default();
            copy.insert(&shown(before));
            copy.text += &shown(after);
            copy
        });
        crate::ui::settings(f, &rows, self.row, edit.as_ref(), &self.notice)
    }
}

pub fn open(terminal: &mut DefaultTerminal, app: &mut App, watch: &mut Watch) -> Result<()> {
    let mut settings = Settings::new(path()?, var)?;
    loop {
        terminal.draw(|f| settings.draw(f, app))?;
        // Redraws once a second while idle, in the current theme colors.
        if !event::poll(POLL)? {
            watch.tick(Instant::now());
            continue;
        }
        match event::read()? {
            event::Event::Paste(text) => settings.paste(&text),
            event::Event::Key(key) if key.kind != event::KeyEventKind::Release => {
                if crate::ctrl_c(&key) {
                    return Ok(());
                }
                match settings.key(app, key.code, key.modifiers.contains(Mod::CONTROL)) {
                    Ok(true) => return Ok(()),
                    Ok(false) => {}
                    Err(e) => settings.notice = e.to_string(),
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn press(settings: &mut Settings, app: &mut App, row: Row, keys: &[K]) -> Result<()> {
        settings.row = ROWS.iter().position(|r| *r == row).unwrap();
        for key in keys {
            settings.key(app, *key, false)?;
        }
        Ok(())
    }

    fn screen(settings: &Settings, app: &App, w: u16, h: u16) -> String {
        let backend = ratatui::backend::TestBackend::new(w, h);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal.draw(|f| settings.draw(f, app)).unwrap();
        let cells = &terminal.backend().buffer().content;
        cells.iter().map(|c| c.symbol()).collect()
    }

    #[test]
    fn keys_stay_with_their_server() {
        let mut config = Config::new();
        let set_up = json!({"ai_url": "https://a.test/v1/", "ai_model": "m", "ai_key": "k"});
        config.extend(set_up.as_object().unwrap().clone());
        switch(&mut config, "https://api.openai.com/v1");
        assert_eq!(url(&config), "https://api.openai.com/v1");
        assert!(!config.contains_key("ai_key") && !config.contains_key("ai_model"));
        // The own server stays in the list while another one is used.
        assert_eq!(servers(&config).last().unwrap(), "https://a.test/v1");
        set(&mut config, "ai_key", "o");
        switch(&mut config, "");
        assert!(url(&config).is_empty() && !config.contains_key("ai_key"));
        switch(&mut config, "https://a.test/v1");
        assert_eq!(
            (text(&config, "ai_model"), text(&config, "ai_key")),
            ("m", "k")
        );
        switch(&mut config, "https://api.openai.com/v1");
        assert_eq!(text(&config, "ai_key"), "o");
    }

    #[test]
    fn changes_are_saved_privately_and_keep_the_rest() {
        let root = env::temp_dir().join(format!("tgtui-settings-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let (real, link) = (root.join("real.json"), root.join("config.json"));
        fs::write(&real, r#"{"other":[1]}"#).unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o644)).unwrap();
        symlink(&real, &link).unwrap();
        let mut app = App::default();
        app.bell.enabled = true;
        let mut s = Settings::new(link.clone(), |_| None).unwrap();

        press(&mut s, &mut app, Row::Sound, &[K::Enter]).unwrap();
        assert!(!app.bell.enabled && !sound(None, &s.config));
        assert!(sound(Some("1".into()), &s.config));
        // Without a server there is nothing to give a model or a key to.
        assert!(press(&mut s, &mut app, Row::Key, &[K::Enter]).is_err());
        press(&mut s, &mut app, Row::Provider, &[K::Right]).unwrap();
        assert_eq!(url(&s.config), PROVIDERS[0].1);
        press(&mut s, &mut app, Row::Key, &[K::Enter]).unwrap();
        s.paste(" secret\n");
        assert!(!screen(&s, &app, 80, 24).contains("secret"));
        press(&mut s, &mut app, Row::Key, &[K::Enter]).unwrap();
        assert!(!screen(&s, &app, 80, 24).contains("secret"));

        // An insecure address keeps the input open and the file as it was.
        press(&mut s, &mut app, Row::Url, &[K::Enter]).unwrap();
        s.key(&mut app, K::Char('u'), true).unwrap();
        s.paste("http://example.org");
        assert!(press(&mut s, &mut app, Row::Url, &[K::Enter]).is_err() && s.edit.is_some());
        let saved = read(&link).unwrap();
        assert_eq!(saved, s.config);
        assert_eq!(text(&saved, "ai_key"), "secret");
        assert_eq!(saved["other"], json!([1]));
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        let mode = fs::metadata(&real).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);

        // An erased address takes its key with it.
        s.key(&mut app, K::Char('u'), true).unwrap();
        press(&mut s, &mut app, Row::Url, &[K::Enter]).unwrap();
        assert!(!fs::read_to_string(&real).unwrap().contains("secret"));

        // An own server without a model outlives a switch, but not an erased address.
        press(&mut s, &mut app, Row::Url, &[K::Enter]).unwrap();
        s.paste("https://own.test/v1/");
        press(&mut s, &mut app, Row::Url, &[K::Enter]).unwrap();
        press(&mut s, &mut app, Row::Provider, &[K::Right, K::Left]).unwrap();
        assert_eq!(url(&s.config), "https://own.test/v1");

        // A key typed while the file got another server goes to neither.
        press(&mut s, &mut app, Row::Key, &[K::Enter]).unwrap();
        s.paste("typed");
        fs::write(&real, r#"{"ai_url":"https://b.test"}"#).unwrap();
        assert!(press(&mut s, &mut app, Row::Key, &[K::Enter]).is_err() && s.edit.is_none());
        assert_eq!(url(&s.config), "https://b.test");
        assert!(!fs::read_to_string(&real).unwrap().contains("typed"));
        press(&mut s, &mut app, Row::Url, &[K::Enter]).unwrap();
        s.key(&mut app, K::Char('u'), true).unwrap();
        press(&mut s, &mut app, Row::Url, &[K::Enter]).unwrap();
        assert!(!servers(&s.config).contains(&"https://b.test".to_string()));

        // The environment wins over the file.
        s.var = |name| (name == "TGTUI_SOUND").then(|| "1".into());
        assert!(press(&mut s, &mut app, Row::Sound, &[K::Enter]).is_err());
        s.var = |_| None;

        // A broken file is reported, not overwritten.
        fs::write(&real, "{").unwrap();
        assert!(press(&mut s, &mut app, Row::Sound, &[K::Enter]).is_err() && !app.bell.enabled);
        assert_eq!(fs::read_to_string(&real).unwrap(), "{");
        fs::write(&real, "\n").unwrap();
        assert!(read(&link).unwrap().is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn every_row_shows_in_any_window() {
        let app = App::default();
        let mut s = Settings::new(PathBuf::from("/nonexistent/config.json"), |_| None).unwrap();
        for lang in [Lang::En, Lang::Ru] {
            let _lang = i18n::scoped(lang);
            for row in 0..ROWS.len() {
                s.row = row;
                assert!(screen(&s, &app, 60, 10).contains(t().settings_rows[row].0));
                for (w, h) in [(1, 1), (16, 5), (200, 60)] {
                    screen(&s, &app, w, h);
                }
            }
        }
    }
}
