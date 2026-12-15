//! User configuration, stored as a small hand-editable text file:
//!
//! ```text
//! # ~/.config/orchestre/orchestre.conf
//! music_dir = /home/me/Music
//! music_dir = /mnt/nas/Albums
//! tuning_432 = true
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
}

impl Default for Config {
    fn default() -> Self {
        Self {
            music_dirs: Vec::new(),
            tuning_432: true,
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
                ("tuning_432", value) => match value {
                    "true" => config.tuning_432 = true,
                    "false" => config.tuning_432 = false,
                    _ => log::warn!(
                        "orchestre.conf:{}: tuning_432 must be `true` or `false`",
                        n + 1
                    ),
                },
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
    fn tuning_432_defaults_to_on() {
        assert!(Config::default().tuning_432);
        assert!(Config::parse("music_dir = /x\n").tuning_432);
        assert!(!Config::parse("tuning_432 = false\n").tuning_432);
        assert!(
            Config::parse("tuning_432 = nope\n").tuning_432,
            "invalid keeps default"
        );
    }

    #[test]
    fn round_trip() {
        let mut config = Config::default();
        config.tuning_432 = false;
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
