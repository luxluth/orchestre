//! User configuration, stored as a small hand-editable text file:
//!
//! ```text
//! # ~/.config/orchestre/orchestre.conf
//! music_dir = /home/me/Music
//! music_dir = /mnt/nas/Albums
//! tuning_432 = false
//! level_loudness = true
//! accent_from_cover = true
//! theme = system
//! ```
//!
//! One `key = value` per line; `#` starts a comment. A key may repeat when
//! its setting is a list.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Folders whose audio files make up the library.
    pub music_dirs: Vec<PathBuf>,
    /// Play everything retuned from A4 = 440 Hz to 432 Hz (slowed down by
    /// 432/440, about 1.8%).
    pub tuning_432: bool,
    /// Automatic gain control: quiet and loud tracks are brought to a
    /// similar level as they play.
    pub level_loudness: bool,
    /// The player and the visualizer take the playing cover's color; off,
    /// they keep one color whatever plays.
    pub accent_from_cover: bool,
    pub theme: ThemeChoice,
}

/// Light or dark, or as the system says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeChoice {
    pub const ALL: [ThemeChoice; 3] = [ThemeChoice::System, ThemeChoice::Light, ThemeChoice::Dark];

    pub fn name(self) -> &'static str {
        match self {
            ThemeChoice::System => "System",
            ThemeChoice::Light => "Light",
            ThemeChoice::Dark => "Dark",
        }
    }

    fn key(self) -> &'static str {
        match self {
            ThemeChoice::System => "system",
            ThemeChoice::Light => "light",
            ThemeChoice::Dark => "dark",
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            music_dirs: Vec::new(),
            tuning_432: false,
            level_loudness: true,
            accent_from_cover: true,
            theme: ThemeChoice::System,
        }
    }
}

impl Config {
    pub fn path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".config"))
            .join("orchestre")
            .join("orchestre.conf")
    }

    /// Loads the config, or the default one if the file is missing.
    pub fn load() -> Config {
        let path = Self::path();
        match fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Config::default(),
            Err(e) => {
                log::warn!("cannot read {}: {e}", path.display());
                Config::default()
            }
        }
    }

    pub fn save(&self) -> io::Result<()> {
        let path = Self::path();
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("conf.tmp");
        fs::write(&tmp, self.serialize())?;
        fs::rename(&tmp, &path)
    }

    fn parse(text: &str) -> Config {
        let mut config = Config::default();
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                log::warn!("orchestre.conf:{}: expected `key = value`", n + 1);
                continue;
            };
            match (key.trim(), value.trim()) {
                ("music_dir", dir) if !dir.is_empty() => {
                    config.add_music_dir(PathBuf::from(dir));
                }
                ("tuning_432", value) => {
                    if let Some(on) = boolean(value, "tuning_432", n) {
                        config.tuning_432 = on;
                    }
                }
                ("level_loudness", value) => {
                    if let Some(on) = boolean(value, "level_loudness", n) {
                        config.level_loudness = on;
                    }
                }
                ("theme", value) => match ThemeChoice::ALL.into_iter().find(|t| t.key() == value) {
                    Some(theme) => config.theme = theme,
                    None => log::warn!(
                        "orchestre.conf:{}: theme must be `system`, `light` or `dark`",
                        n + 1
                    ),
                },
                ("accent_from_cover", value) => {
                    if let Some(on) = boolean(value, "accent_from_cover", n) {
                        config.accent_from_cover = on;
                    }
                }
                (key, _) => log::warn!("orchestre.conf:{}: unknown key `{key}`", n + 1),
            }
        }
        config
    }

    fn serialize(&self) -> String {
        let mut out = String::from("# Orchestre configuration\n");
        for dir in &self.music_dirs {
            out.push_str(&format!("music_dir = {}\n", dir.display()));
        }
        out.push_str("\n# Retune playback from 440 Hz to 432 Hz.\n");
        out.push_str(&format!("tuning_432 = {}\n", self.tuning_432));
        out.push_str("\n# Bring quiet and loud tracks to a similar level.\n");
        out.push_str(&format!("level_loudness = {}\n", self.level_loudness));
        out.push_str("\n# Color the player and the visualizer after the playing cover.\n");
        out.push_str(&format!("accent_from_cover = {}\n", self.accent_from_cover));
        out.push_str("\n# `system`, `light` or `dark`.\n");
        out.push_str(&format!("theme = {}\n", self.theme.key()));
        out
    }

    /// Adds a folder; returns `false` if it was already configured.
    pub fn add_music_dir(&mut self, dir: PathBuf) -> bool {
        if self.music_dirs.iter().any(|d| same_dir(d, &dir)) {
            return false;
        }
        self.music_dirs.push(dir);
        true
    }
}

/// `true` or `false`; anything else is reported, and the default kept.
fn boolean(value: &str, key: &str, line: usize) -> Option<bool> {
    match value {
        "true" => Some(true),
        "false" => Some(false),
        _ => {
            log::warn!(
                "orchestre.conf:{}: {key} must be `true` or `false`",
                line + 1
            );
            None
        }
    }
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tuning_432_is_off_unless_set() {
        assert!(!Config::default().tuning_432);
        assert!(!Config::parse("music_dir = /x\n").tuning_432);
        assert!(Config::parse("tuning_432 = true\n").tuning_432);
        assert!(
            !Config::parse("tuning_432 = nope\n").tuning_432,
            "invalid keeps default"
        );
    }

    #[test]
    fn theme_follows_the_system_unless_set() {
        assert_eq!(Config::default().theme, ThemeChoice::System);
        assert_eq!(Config::parse("theme = dark\n").theme, ThemeChoice::Dark);
        assert_eq!(Config::parse("theme = blue\n").theme, ThemeChoice::System);
    }

    #[test]
    fn round_trip() {
        let mut config = Config::default();
        config.tuning_432 = true;
        config.accent_from_cover = false;
        config.level_loudness = false;
        config.theme = ThemeChoice::Light;
        config.add_music_dir("/music/a b".into());
        config.add_music_dir("/music/c=d".into());
        assert!(!config.add_music_dir("/music/a b".into()));
        assert_eq!(Config::parse(&config.serialize()), config);
    }

    #[test]
    fn parse_skips_comments_and_junk() {
        let config = Config::parse("# hi\n\nmusic_dir = /x\nnonsense\ncolor = red\nmusic_dir=/y\n");
        assert_eq!(
            config.music_dirs,
            [PathBuf::from("/x"), PathBuf::from("/y")]
        );
    }
}
