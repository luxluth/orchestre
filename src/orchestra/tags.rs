//! Changes the tags of music files.
//!
//! A file is never changed in place: its copy is, then the copy is read back,
//! and takes the file's place only if it holds what was asked, all the rest
//! of what the file held, and as much sound. Whatever goes wrong on the way,
//! the file is as it was.

use std::{
    error::Error,
    fs::{self, File, OpenOptions},
    io::Seek,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use lofty::{
    TextEncoding,
    config::WriteOptions,
    error::FileParseError,
    file::{AudioFile, FileType, TaggedFile, TaggedFileExt},
    id3::v2::{Frame, FrameId, Id3v2Tag, TextInformationFrame, UnsynchronizedTextFrame},
    mpeg::MpegFile,
    picture::Picture,
    tag::{
        Accessor, ItemKey, ItemValue, Tag, TagExt, TagItem,
        items::{Timestamp, UNKNOWN_LANGUAGE},
    },
};
use uuid::Uuid;

use super::indexer::{cover_among, lenient, lyrics_in, open_tagged, read_tagged, split_genres};

/// What to change: a field that is `None` stays as it is, and an empty one is
/// taken out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Edit {
    pub title: Option<String>,
    pub artists: Option<Vec<String>>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub genres: Option<Vec<String>>,
    /// Zero for no year, and likewise for the numbers.
    pub year: Option<u16>,
    pub track: Option<u32>,
    pub disc: Option<u32>,
    pub cover: Option<CoverEdit>,
    pub lyrics: Option<NewLyrics>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CoverEdit {
    /// This one, in place of the one the library shows.
    Put(Arc<Picture>),
    /// None: every picture the library would show goes.
    Remove,
}

impl CoverEdit {
    fn apply(&self, pictures: &mut Vec<Picture>) {
        match self {
            CoverEdit::Put(cover) => match cover_among(pictures) {
                Some(at) => pictures[at] = Picture::clone(cover),
                None => pictures.push(Picture::clone(cover)),
            },
            CoverEdit::Remove => {
                while let Some(at) = cover_among(pictures) {
                    pictures.remove(at);
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NewLyrics {
    /// The lyrics file they go in, rather than the tags.
    pub file: Option<PathBuf>,
    pub text: String,
}

/// What a file says of itself. A field it does not have is empty, or zero.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tags {
    pub title: String,
    pub artists: Vec<String>,
    pub album: String,
    pub album_artist: String,
    pub genres: Vec<String>,
    pub year: u16,
    pub track: u32,
    pub disc: u32,
    pub lyrics: String,
    pub has_cover: bool,
}

/// The tags of the file at `path`, for all but its artists: only the library
/// can tell them from one another.
pub fn read(path: &Path) -> Result<Tags, Box<dyn Error + Send + Sync>> {
    let tag = main_tag(&open_tagged(path)?);
    let text = |key| tag.get_string(key).unwrap_or_default().trim().to_string();
    Ok(Tags {
        title: text(ItemKey::TrackTitle),
        artists: Vec::new(),
        album: text(ItemKey::AlbumTitle),
        album_artist: text(ItemKey::AlbumArtist),
        genres: tag
            .get_strings(ItemKey::Genre)
            .flat_map(split_genres)
            .collect(),
        year: tag.date().map_or(0, |date| date.year),
        track: tag.track().unwrap_or(0),
        disc: tag.disk().unwrap_or(0),
        lyrics: lyrics_in(&tag).unwrap_or_default().to_string(),
        has_cover: cover_among(tag.pictures()).is_some(),
    })
}

/// What went wrong at the bottom of it: the errors above only say where.
pub fn reason(error: &(dyn Error + 'static)) -> String {
    let mut error = error;
    while let Some(source) = error.source() {
        error = source;
    }
    error.to_string()
}

/// Changes the tags of the file at `path`, and the lyrics file beside it.
pub fn write(path: &Path, edit: &Edit) -> Result<(), Box<dyn Error + Send + Sync>> {
    let mut edit = edit.clone();
    if let Some(NewLyrics {
        file: Some(file),
        text,
    }) = &edit.lyrics
    {
        let file = fs::canonicalize(file)?;
        let copy = Copy::of(&file)?;
        fs::write(&copy.0, text)?;
        // Windows only flushes a file that is open for writing.
        OpenOptions::new().write(true).open(&copy.0)?.sync_all()?;
        copy.take_the_place_of(&file)?;
        edit.lyrics = None;
    }
    if edit == Edit::default() {
        return Ok(());
    }
    write_tags(path, &edit)
}

fn write_tags(path: &Path, edit: &Edit) -> Result<(), Box<dyn Error + Send + Sync>> {
    // A link stays one: it is the file it leads to that changes.
    let path = fs::canonicalize(path)?;
    let before = open_tagged(&path)?;

    let copy = Copy::of(&path)?;
    let mut file = OpenOptions::new().read(true).write(true).open(&copy.0)?;
    let options = WriteOptions::default();
    if before.file_type() == FileType::Mpeg {
        let mut tag = mp3_tag(&mut file, &before)?;
        edit.apply(&mut tag);
        file.rewind()?;
        tag.save_to(&mut file, options)?;
    } else {
        let mut tag = main_tag(&before);
        edit.apply(&mut tag);
        tag.save_to(&mut file, options)?;
    }
    file.sync_all()?;
    drop(file);

    check(&copy.0, &before, edit)?;
    copy.take_the_place_of(&path)?;
    Ok(())
}

/// The tag the library reads from a file, or a new one if it has none.
fn main_tag(file: &TaggedFile) -> Tag {
    let kind = file.primary_tag_type();
    if let Some(tag) = file.primary_tag() {
        return tag.clone();
    }
    // Tagged in a way that is not its format's own, as an old MP3 can be:
    // what it says goes on in the format's own.
    match file.first_tag() {
        Some(tag) => {
            let mut tag = tag.clone();
            tag.re_map(kind);
            tag
        }
        None => Tag::new(kind),
    }
}

/// The tag of an MP3 as it is in the file: [`Tag`], made for all the formats,
/// does not give back all that one of these can hold.
fn mp3_tag(file: &mut File, read: &TaggedFile) -> Result<Id3v2Tag, FileParseError> {
    let mp3 = MpegFile::read_from(file, lenient())?;
    let mut tag = match mp3.id3v2() {
        Some(tag) => tag.clone(),
        None => main_tag(read).into(),
    };

    // Lyrics whose language was left blank cannot be written back: "XXX" is
    // how an MP3 says it is not known.
    let lyrics = FrameId::Valid("USLT".into());
    for mut frame in tag.remove(&lyrics).collect::<Vec<_>>() {
        if let Frame::UnsynchronizedText(text) = &mut frame
            && !text.language.iter().all(u8::is_ascii_alphabetic)
        {
            text.language = UNKNOWN_LANGUAGE;
        }
        tag.insert(frame);
    }
    Ok(tag)
}

/// Reads the copy back: it must say what was asked, have kept all the rest,
/// and last as long.
fn check(
    copy: &Path,
    before: &TaggedFile,
    edit: &Edit,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let after = read_tagged(File::open(copy)?, before.file_type())?;
    let [old, new] = [before, &after].map(|file| file.properties().duration());
    if new.abs_diff(old) > Duration::from_millis(50) {
        return Err("the file came out with another length".into());
    }
    let tag = after.primary_tag().ok_or("the tags were not written")?;
    if let Some(field) = edit.missing_from(tag) {
        return Err(format!("the {field} could not be written").into());
    }

    let old = main_tag(before);
    let kept = match &edit.cover {
        None => tag.pictures() == old.pictures(),
        // An M4A does not say what each is of: only the pictures count.
        Some(cover) => {
            let mut asked = old.pictures().to_vec();
            cover.apply(&mut asked);
            let asked = asked.iter().map(Picture::data);
            tag.pictures().iter().map(Picture::data).eq(asked)
        }
    };
    if !kept {
        return Err("the pictures would be lost".into());
    }
    let edited = edit.keys();
    let lost = old.items().find(|item| {
        let empty = item
            .value()
            .text()
            .is_some_and(|text| text.trim().is_empty());
        let kept = || tag.get_items(item.key()).any(|i| i.value() == item.value());
        !empty && !edited.contains(&item.key()) && !kept()
    });
    match lost {
        Some(item) => Err(format!("{:?} would be lost", item.key()).into()),
        None => Ok(()),
    }
}

/// A tag whose fields can hold several values.
trait Fields: Accessor {
    /// Puts these values, but for the empty ones, in place of all those of
    /// `key`.
    fn set_all(&mut self, key: ItemKey, values: &[String]);

    fn edit_cover(&mut self, cover: &CoverEdit);

    /// Takes them out if `text` is empty.
    fn set_lyrics(&mut self, text: &str);
}

impl Fields for Tag {
    fn set_all(&mut self, key: ItemKey, values: &[String]) {
        self.remove_key(key);
        for value in values.iter().filter(|v| !v.is_empty()) {
            self.push(TagItem::new(key, ItemValue::Text(value.clone())));
        }
    }

    fn edit_cover(&mut self, cover: &CoverEdit) {
        let mut pictures = self.pictures().to_vec();
        cover.apply(&mut pictures);
        while !self.pictures().is_empty() {
            self.remove_picture(0);
        }
        for picture in pictures {
            self.push_picture(picture);
        }
    }

    fn set_lyrics(&mut self, text: &str) {
        self.remove_key(ItemKey::UnsyncLyrics);
        self.set_all(ItemKey::Lyrics, &[text.to_string()]);
    }
}

impl Fields for Id3v2Tag {
    fn set_all(&mut self, key: ItemKey, values: &[String]) {
        // Where the field is, then the other names it is found under.
        let (id, names): (_, &[&str]) = match key {
            ItemKey::TrackTitle => ("TIT2", &[]),
            ItemKey::AlbumTitle => ("TALB", &[]),
            ItemKey::AlbumArtist => ("TPE2", &["ALBUMARTIST", "ALBUM ARTIST"]),
            ItemKey::TrackArtist => ("TPE1", &[]),
            ItemKey::TrackArtists => ("TXXX", &["ARTISTS"]),
            ItemKey::Genre => ("TCON", &[]),
            _ => unreachable!("{key:?} is not a field that can be edited"),
        };
        for name in names {
            self.remove_user_text(name);
        }
        let values: Vec<&str> = values
            .iter()
            .map(String::as_str)
            .filter(|v| !v.is_empty())
            .collect();
        // This is how an MP3 tells one value from the next.
        let value = values.join("\0");
        if id == "TXXX" {
            if !value.is_empty() {
                self.insert_user_text(names[0].into(), value);
            }
            return;
        }
        self.remove(&FrameId::Valid(id.into())).for_each(drop);
        if !value.is_empty() {
            self.insert(Frame::Text(TextInformationFrame::new(
                FrameId::Valid(id.into()),
                TextEncoding::UTF8,
                value,
            )));
        }
    }

    fn edit_cover(&mut self, cover: &CoverEdit) {
        let id = FrameId::Valid("APIC".into());
        let mut pictures: Vec<Picture> = self
            .remove(&id)
            .filter_map(|frame| match frame {
                Frame::Picture(frame) => Some(frame.picture.into_owned()),
                _ => None,
            })
            .collect();
        cover.apply(&mut pictures);
        for picture in pictures {
            self.insert_picture(picture);
        }
    }

    fn set_lyrics(&mut self, text: &str) {
        let id = FrameId::Valid("USLT".into());
        let mut frames: Vec<_> = self.remove(&id).collect();
        if text.is_empty() {
            return;
        }
        // The first is the one shown; the others can be translations.
        match frames.first_mut() {
            Some(Frame::UnsynchronizedText(first)) => {
                first.encoding = TextEncoding::UTF8;
                first.content = text.to_string().into();
            }
            _ => frames.push(Frame::UnsynchronizedText(UnsynchronizedTextFrame::new(
                TextEncoding::UTF8,
                UNKNOWN_LANGUAGE,
                String::new(),
                text.to_string(),
            ))),
        }
        for frame in frames {
            self.insert(frame);
        }
    }
}

impl Edit {
    fn apply(&self, tag: &mut impl Fields) {
        let mut text = |key, value: &Option<String>| {
            if let Some(value) = value {
                tag.set_all(key, std::slice::from_ref(value));
            }
        };
        text(ItemKey::TrackTitle, &self.title);
        text(ItemKey::AlbumTitle, &self.album);
        text(ItemKey::AlbumArtist, &self.album_artist);

        if let Some(artists) = &self.artists {
            // One line for the players that show it as it is, and each name
            // apart, for those that tell the artists from one another.
            tag.set_all(ItemKey::TrackArtist, &[artists.join(", ")]);
            tag.set_all(ItemKey::TrackArtists, artists);
        }
        if let Some(genres) = &self.genres {
            tag.set_all(ItemKey::Genre, genres);
        }
        if let Some(year) = self.year {
            // An MP3 would keep the old date beside the new one.
            tag.remove_date();
            if year > 0 {
                tag.set_date(Timestamp {
                    year,
                    ..Default::default()
                });
            }
        }
        match self.track {
            Some(0) => tag.remove_track(),
            Some(n) => tag.set_track(n),
            None => {}
        }
        match self.disc {
            Some(0) => tag.remove_disk(),
            Some(n) => tag.set_disk(n),
            None => {}
        }
        if let Some(cover) = &self.cover {
            tag.edit_cover(cover);
        }
        if let Some(lyrics) = &self.lyrics {
            tag.set_lyrics(&lyrics.text);
        }
    }

    /// What it may change in a tag. A number goes with its total.
    fn keys(&self) -> Vec<ItemKey> {
        let mut keys = Vec::new();
        let mut add = |edited: bool, of: &[ItemKey]| {
            if edited {
                keys.extend_from_slice(of);
            }
        };
        add(self.title.is_some(), &[ItemKey::TrackTitle]);
        add(
            self.artists.is_some(),
            &[ItemKey::TrackArtist, ItemKey::TrackArtists],
        );
        add(self.album.is_some(), &[ItemKey::AlbumTitle]);
        add(self.album_artist.is_some(), &[ItemKey::AlbumArtist]);
        add(self.genres.is_some(), &[ItemKey::Genre]);
        add(
            self.year.is_some(),
            &[ItemKey::RecordingDate, ItemKey::Year],
        );
        add(
            self.track.is_some(),
            &[ItemKey::TrackNumber, ItemKey::TrackTotal],
        );
        add(
            self.disc.is_some(),
            &[ItemKey::DiscNumber, ItemKey::DiscTotal],
        );
        add(
            self.lyrics.is_some(),
            &[ItemKey::Lyrics, ItemKey::UnsyncLyrics],
        );
        keys
    }

    /// The first field that `tag` does not hold as asked, by its name.
    fn missing_from(&self, tag: &Tag) -> Option<&'static str> {
        let holds = |key, values: &[String]| {
            let asked = values.iter().map(String::as_str).filter(|v| !v.is_empty());
            tag.get_strings(key).eq(asked)
        };
        let text = |key, value: &Option<String>| {
            value
                .as_ref()
                .is_none_or(|v| holds(key, std::slice::from_ref(v)))
        };
        let list = |key, values: &Option<Vec<String>>| {
            values.as_ref().is_none_or(|values| holds(key, values))
        };
        let number = |asked: Option<u32>, held: Option<u32>| {
            asked.is_none_or(|asked| asked == held.unwrap_or(0))
        };
        let year = tag.date().map(|d| d.year as u32);
        let lyrics = self
            .lyrics
            .as_ref()
            .is_none_or(|asked| asked.text == lyrics_in(tag).unwrap_or_default());
        [
            (text(ItemKey::TrackTitle, &self.title), "title"),
            (text(ItemKey::AlbumTitle, &self.album), "album"),
            (
                text(ItemKey::AlbumArtist, &self.album_artist),
                "album artist",
            ),
            (list(ItemKey::TrackArtists, &self.artists), "artists"),
            (list(ItemKey::Genre, &self.genres), "genres"),
            (number(self.year.map(u32::from), year), "year"),
            (number(self.track, tag.track()), "track number"),
            (number(self.disc, tag.disk()), "disc number"),
            (lyrics, "lyrics"),
        ]
        .into_iter()
        .find_map(|(held, field)| (!held).then_some(field))
    }
}

/// A copy of a file, beside it, removed unless it takes its place.
struct Copy(PathBuf);

impl Copy {
    fn of(path: &Path) -> std::io::Result<Copy> {
        // Not a name a scan takes for music.
        let name = format!(".orchestre-{}.tmp", Uuid::new_v4().simple());
        let copy = Copy(path.with_file_name(name));
        fs::copy(path, &copy.0)?;
        Ok(copy)
    }

    /// In one step: there is always a whole file at `path`. A player that has
    /// the old one open goes on with it.
    fn take_the_place_of(self, path: &Path) -> std::io::Result<()> {
        fs::rename(&self.0, path)
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        // Already gone when it took the file's place.
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests;
