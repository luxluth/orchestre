use std::{collections::HashMap, fmt::Debug, path::PathBuf, time::Duration};

use bincode::{Decode, Encode};
use lofty::picture::MimeType;

use crate::orchestra::kmeans::{self, Swatch};

use super::Utils;

#[derive(PartialEq, Eq, Clone, Copy, Hash, Default, Decode, Encode)]
pub struct Digest(pub [u8; 16]);

impl Debug for Digest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", md5::Digest(self.0))
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy, Hash, Default, Decode, Encode)]
pub enum Id {
    Digest(Digest),
    #[default]
    Unresolved,
}

impl Id {
    /// A stable id derived from content (md5 of `data`).
    pub fn from_bytes<T: AsRef<[u8]>>(data: T) -> Id {
        Id::Digest(Digest(md5::compute(data).0))
    }

    pub fn from_digest(bytes: [u8; 16]) -> Id {
        Id::Digest(Digest(bytes))
    }

    pub fn digest(&self) -> Option<md5::Digest> {
        match self {
            Id::Digest(Digest(data)) => Some(md5::Digest(*data)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Decode, Encode)]
pub struct Artist {
    pub id: Id,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Decode, Encode)]
pub struct Genre {
    pub id: Id,
    pub name: String,
}

#[derive(Debug, Decode, Encode, Clone, PartialEq, Eq)]
pub struct Song {
    pub id: Id,
    pub title: String,
    pub file_path: PathBuf,
    pub artists: Vec<Id>,
    pub genres: Vec<Id>,
    pub track: u32,
    pub disc: u32,
    pub embedded_lyrics: Option<String>,
    pub album: Option<Id>,
    pub duration: Duration,
    pub bitrate: u32,
    pub encoder: String,

    pub created_at: u64,
}

impl Song {
    pub fn new(id: Id, file_path: PathBuf) -> Self {
        Self {
            id,
            title: String::new(),
            file_path,
            artists: vec![],
            genres: vec![],
            track: 0,
            disc: 1,
            embedded_lyrics: None,
            album: None,
            duration: Duration::default(),
            bitrate: 0,
            encoder: String::new(),
            created_at: 0,
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Default, Encode, Decode)]
pub struct Timestamp {
    pub year: u16,
    pub month: Option<u8>,
    pub day: Option<u8>,
    pub hour: Option<u8>,
    pub minute: Option<u8>,
    pub second: Option<u8>,
}

impl Timestamp {
    pub fn from_lofty(time: lofty::tag::items::Timestamp) -> Self {
        Self {
            year: time.year,
            month: time.month,
            day: time.day,
            hour: time.hour,
            minute: time.minute,
            second: time.second,
        }
    }
}

impl PartialOrd for Timestamp {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Timestamp {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.year
            .cmp(&other.year)
            .then(self.month.cmp(&other.month))
            .then(self.day.cmp(&other.day))
            .then(self.hour.cmp(&other.hour))
            .then(self.minute.cmp(&other.minute))
            .then(self.second.cmp(&other.second))
    }
}

impl std::fmt::Display for Timestamp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:04}", self.year)?;

        if let Some(month) = self.month {
            write!(f, "-{:02}", month)?;

            if let Some(day) = self.day {
                write!(f, "-{:02}", day)?;

                if let Some(hour) = self.hour {
                    write!(f, "T{:02}", hour)?;

                    if let Some(minute) = self.minute {
                        write!(f, ":{:02}", minute)?;

                        if let Some(second) = self.second {
                            write!(f, ":{:02}", second)?;
                        }
                    }
                }
            }
        }

        Ok(())
    }
}

#[derive(Debug, Decode, Encode, Clone, PartialEq, Eq)]
pub struct Album {
    pub id: Id,
    pub name: String,
    /// Those of its songs, each once.
    pub genres: Vec<Id>,
    pub artist: Option<Id>,
    pub date: Option<Timestamp>,
    pub songs: Vec<Id>,
    pub disc_total: u32,
    pub songs_count: u32,
    pub cover: Option<Id>,
}

impl Album {
    pub fn new(id: Id) -> Self {
        Self {
            id,
            name: String::new(),
            genres: vec![],
            artist: None,
            date: None,
            songs: vec![],
            disc_total: 0,
            songs_count: 0,
            cover: None,
        }
    }
}

#[derive(Default, Debug, Decode, Encode, Clone, PartialEq)]
pub struct Cover {
    pub id: Id,
    /// What follows the id in the name of its file: another picture has
    /// another name, or the one already loaded would go on being shown.
    pub suffix: String,
    pub swatches: Vec<Swatch>,
}

impl Cover {
    pub fn new(id: Id, mime: &MimeType, data: &[u8]) -> Cover {
        let ext = match mime {
            MimeType::Jpeg => "jpeg",
            MimeType::Tiff => "tiff",
            MimeType::Bmp => "bmp",
            MimeType::Gif => "gif",
            MimeType::Unknown(ext) => ext,
            _ => "png",
        };
        Cover {
            id,
            suffix: format!("-{:x}.{ext}", md5::compute(data)),
            swatches: Vec::new(),
        }
    }

    /// The color that stands for it, if its palette is known.
    pub fn accent(&self) -> Option<mtk::Color> {
        kmeans::accent(&self.swatches)
    }

    /// The color to set it on, if its palette is known.
    pub fn backdrop(&self) -> Option<mtk::Color> {
        kmeans::backdrop(&self.swatches)
    }

    pub fn get_path(&self) -> PathBuf {
        match self.id {
            Id::Unresolved => Utils::covers_dir().join(format!("__unresolved{}", self.suffix)),
            _ => {
                Utils::covers_dir().join(format!("{:x}{}", self.id.digest().unwrap(), self.suffix))
            }
        }
    }
}

#[derive(Default, Decode, Encode, Debug, Clone)]
pub struct MusicCollection {
    pub artists: HashMap<Id, Artist>,
    pub albums: HashMap<Id, Album>,
    pub songs: HashMap<Id, Song>,
    pub covers: HashMap<Id, Cover>,
    pub genres: HashMap<Id, Genre>,
}
impl MusicCollection {
    pub fn new() -> Self {
        MusicCollection::default()
    }

    /// Whether both collections hold the same library.
    pub fn same_library(&self, other: &MusicCollection) -> bool {
        self.songs == other.songs
            && self.albums == other.albums
            && self.artists == other.artists
            && self.covers == other.covers
            && self.genres == other.genres
    }
}

#[derive(Default, Decode, Encode, Debug, Clone, Copy)]
pub enum IdKey {
    SongTitle(Id),
    ArtistName(Id),
    AlbumName(Id),

    #[default]
    Unknown,
}
