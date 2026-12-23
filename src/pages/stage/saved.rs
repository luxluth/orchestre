//! The stage's arrangement, kept between runs in `layout.conf`, next to
//! `orchestre.conf`. The app writes it as the stage changes:
//!
//! ```text
//! # ~/.config/orchestre/layout.conf
//! column = 5
//! isle = now playing, 4
//! isle = queue, 2
//! column = 7
//! isle = albums, 3, year
//! isle = album 3f2a…e1, 3
//! ```
//!
//! A column is a width out of 12, followed by its isles from the top, each
//! with its height out of 6 and, for a lens, how it orders the library.

use std::{fs, io, path::PathBuf};

use crate::orchestra::{config::Config, track::Id};

use super::{
    Isle, IsleKind,
    layout::{COLS, Column, IsleId, Layout, ROWS, Slot},
};

pub fn path() -> PathBuf {
    Config::path().with_file_name("layout.conf")
}

/// The saved stage, if there is one and it holds together.
pub fn load() -> Option<(Layout, Vec<Isle>)> {
    let path = path();
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(e) => {
            log::warn!("cannot read {}: {e}", path.display());
            return None;
        }
    };
    let stage = parse(&text);
    if stage.is_none() {
        log::warn!(
            "{} does not fit the stage: using the default",
            path.display()
        );
    }
    stage
}

pub fn save(layout: &Layout, isles: &[Isle]) -> io::Result<()> {
    let path = path();
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("conf.tmp");
    fs::write(&tmp, serialize(layout, isles))?;
    fs::rename(&tmp, &path)
}

pub fn serialize(layout: &Layout, isles: &[Isle]) -> String {
    let mut out = String::from(
        "# Orchestre's stage, written by the app as you arrange it.\n\
         # A column is a width out of 12; its isles share 6 rows.\n",
    );
    for col in &layout.cols {
        out.push_str(&format!("column = {}\n", col.w));
        for slot in &col.slots {
            let Some(isle) = isles.iter().find(|i| i.id == slot.id) else {
                continue;
            };
            out.push_str(&format!("isle = {}, {}", kind_name(isle.kind), slot.h));
            if let Some(by) = isle.kind.orders().get(isle.by as usize) {
                out.push_str(&format!(", {by}"));
            }
            out.push('\n');
        }
    }
    out
}

pub fn parse(text: &str) -> Option<(Layout, Vec<Isle>)> {
    let mut cols: Vec<Column> = Vec::new();
    let mut isles = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line.split_once('=')?;
        match key.trim() {
            "column" => cols.push(Column {
                w: value.trim().parse().ok()?,
                slots: Vec::new(),
            }),
            "isle" => {
                let mut parts = value.split(',').map(str::trim);
                let kind = parse_kind(parts.next()?)?;
                let h = parts.next()?.parse().ok()?;
                let by = parts
                    .next()
                    .and_then(|by| kind.orders().iter().position(|o| *o == by))
                    .unwrap_or(0) as u8;
                let id = IsleId(isles.len() as u32 + 1);
                cols.last_mut()?.slots.push(Slot { id, h });
                isles.push(Isle { id, kind, by });
            }
            _ => {}
        }
    }
    let fits = !cols.is_empty()
        && cols.iter().map(|c| c.w as u32).sum::<u32>() == COLS as u32
        && cols.iter().all(|c| {
            c.w > 0
                && !c.slots.is_empty()
                && c.slots.iter().all(|s| s.h > 0)
                && c.slots.iter().map(|s| s.h as u32).sum::<u32>() == ROWS as u32
        });
    fits.then_some((Layout { cols }, isles))
}

fn kind_name(kind: IsleKind) -> String {
    match kind {
        IsleKind::NowPlaying => "now playing".into(),
        IsleKind::Lyrics => "lyrics".into(),
        IsleKind::Queue => "queue".into(),
        IsleKind::Visualizer => "visualizer".into(),
        IsleKind::Albums => "albums".into(),
        IsleKind::Tracks => "tracks".into(),
        IsleKind::Artists => "artists".into(),
        IsleKind::Genres => "genres".into(),
        IsleKind::Album(id) => format!("album {}", hex(id)),
        IsleKind::Artist(id) => format!("artist {}", hex(id)),
        IsleKind::Genre(id) => format!("genre {}", hex(id)),
    }
}

fn parse_kind(name: &str) -> Option<IsleKind> {
    Some(match name {
        "now playing" => IsleKind::NowPlaying,
        "lyrics" => IsleKind::Lyrics,
        "queue" => IsleKind::Queue,
        "visualizer" => IsleKind::Visualizer,
        "albums" => IsleKind::Albums,
        "tracks" => IsleKind::Tracks,
        "artists" => IsleKind::Artists,
        "genres" => IsleKind::Genres,
        _ => {
            let (kind, id) = name.split_once(' ')?;
            let id = unhex(id.trim())?;
            match kind {
                "album" => IsleKind::Album(id),
                "artist" => IsleKind::Artist(id),
                "genre" => IsleKind::Genre(id),
                _ => return None,
            }
        }
    })
}

fn hex(id: Id) -> String {
    id.digest()
        .map(|d| d.0.iter().map(|b| format!("{b:02x}")).collect())
        .unwrap_or_default()
}

fn unhex(s: &str) -> Option<Id> {
    if s.len() != 32 || !s.is_ascii() {
        return None;
    }
    let mut bytes = [0u8; 16];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(Id::from_digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::stage::first_stage;

    #[test]
    fn the_first_stage_comes_back_whole() {
        let (first, first_isles) = first_stage();
        let text = serialize(&first, &first_isles);
        let (layout, isles) = parse(&text).unwrap();
        assert_eq!(serialize(&layout, &isles), text);
        assert_eq!(layout, first);
    }

    #[test]
    fn details_and_orders_are_kept() {
        let album = Id::from_bytes("album");
        let text = format!(
            "column = 12\nisle = albums, 2, year\nisle = album {0}, 2\nisle = genre {0}, 2\n",
            hex(album)
        );
        let (_, isles) = parse(&text).unwrap();
        assert_eq!(isles[0].kind, IsleKind::Albums);
        assert_eq!(isles[0].by, 1);
        assert_eq!(isles[1].kind, IsleKind::Album(album));
        assert_eq!(isles[2].kind, IsleKind::Genre(album));
    }

    #[test]
    fn a_stage_that_does_not_fit_is_refused() {
        // Widths short of 12, heights short of 6, a stray isle, an unknown kind.
        assert!(parse("column = 6\nisle = queue, 6\n").is_none());
        assert!(parse("column = 12\nisle = queue, 5\n").is_none());
        assert!(parse("isle = queue, 6\ncolumn = 12\n").is_none());
        assert!(parse("column = 12\nisle = jukebox, 6\n").is_none());
    }
}
