//! Library indexing.
//!
//! An index run never mutates the previous collection: it scans the music
//! directories, reads every audio file's tags in parallel, then assembles a
//! brand-new [`MusicCollection`] from those tags. Every id is derived from
//! content (file path, artist name, album name + album artist), so running the
//! indexer twice over the same files yields the same collection — no
//! duplicates, and files that disappeared from disk disappear from the library.
//!
//! The previous collection is only consulted to reuse album covers (and their
//! k-means palettes, the expensive part) when the cover on disk is still newer
//! than the track it was extracted from.

use std::{
    collections::HashSet,
    fs,
    io::Write,
    panic::AssertUnwindSafe,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, SystemTime},
};

use super::{
    Utils,
    di::Di,
    kmeans,
    track::{Album, Artist, Cover, Genre, Id, IdKey, MusicCollection, Song, Timestamp},
};
use lofty::{
    config::{ParseOptions, ParsingMode},
    error::FileParseError,
    file::{AudioFile, FileType, TaggedFile, TaggedFileExt},
    picture::{MimeType, Picture, PictureType},
    probe::Probe,
    tag::{Accessor, ItemKey, Tag},
};

pub const UNKNOWN_ARTIST: &str = "@UNKNOWN@";

/// Picture types to look for, in order of preference.
const COVER_PREFERENCE: [PictureType; 4] = [
    PictureType::CoverFront,
    PictureType::Media,
    PictureType::Other,
    PictureType::CoverBack,
];

/// How many files are read between two progress messages sent to the UI.
const PROGRESS_EVERY: usize = 8;

pub fn song_id(path: &Path) -> Id {
    Id::from_bytes(path.as_os_str().as_encoded_bytes())
}

/// What two spellings of one name have in common: tags write the same
/// artist as "Tory Lanez" on one file and "TORY LANEZ" on the next.
fn name_key(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub fn artist_id(name: &str) -> Id {
    Id::from_bytes(format!("artist\0{}", name_key(name)))
}

pub fn album_id(name: &str, album_artist: &str) -> Id {
    Id::from_bytes(format!(
        "album\0{}\0{}",
        name_key(name),
        name_key(album_artist)
    ))
}

/// Genres are written in more ways than names: "Hip-Hop", "hip hop" and
/// "HipHop" are one, and so are "R&B" and "RnB".
pub fn genre_id(name: &str) -> Id {
    let key: String = name
        .to_lowercase()
        .replace('&', " n ")
        .split(|c: char| !c.is_alphanumeric())
        .map(|word| if word == "and" { "n" } else { word })
        .collect();
    Id::from_bytes(format!("genre\0{key}"))
}

/// A genre as it is shown: one written without any capital gets them.
fn genre_name(raw: &str) -> String {
    if raw.chars().any(char::is_uppercase) {
        return raw.to_string();
    }
    let mut starts = true;
    raw.chars()
        .flat_map(|c| {
            let shown: Vec<char> = if starts {
                c.to_uppercase().collect()
            } else {
                vec![c]
            };
            starts = !c.is_alphanumeric() && c != '\'';
            shown
        })
        .collect()
}

/// Of two spellings of a name, the one to show: mixed case over all caps or
/// all lowercase, which tags often use for shouting or laziness.
fn better_spelling(current: &str, other: &str) -> bool {
    let mixed = |s: &str| s.chars().any(char::is_uppercase) && s.chars().any(char::is_lowercase);
    mixed(other) && !mixed(current)
}

/// Builds a fresh collection from every audio file under `roots`. Folders may
/// overlap (one inside another, or reached through a symlink): each file is
/// indexed once.
///
/// `previous` is only used to reuse cover art that is still up to date.
/// `on_progress` is called from worker threads every few files read.
pub fn build_collection(
    roots: &[PathBuf],
    previous: &MusicCollection,
    on_progress: impl Fn(&Path) + Sync,
) -> MusicCollection {
    let files = scan_audio_files(roots);
    log::info!(
        "indexing {} audio files from {} folder(s)",
        files.len(),
        roots.len()
    );

    let done = AtomicUsize::new(0);
    let metas = par_map(&files, |path| {
        let meta = read_track_meta(path);
        let n = done.fetch_add(1, Ordering::Relaxed) + 1;
        if n.is_multiple_of(PROGRESS_EVERY) || n == files.len() {
            on_progress(path);
        }
        meta
    });

    let metas: Vec<TrackMeta> = metas.into_iter().flatten().collect();
    let protected = protected_artist_names(&metas);

    let mut builder = Builder::new();
    for mut meta in metas {
        if !meta.artists_exact {
            meta.artists = resolve_artists(&meta.artists, &protected);
        }
        // "A feat. B" as album artist: the album belongs to A.
        if let Some(album_artist) = meta.album_artist.take() {
            let main = resolve_artists(std::slice::from_ref(&album_artist), &protected)
                .into_iter()
                .next();
            meta.album_artist = Some(main.unwrap_or(album_artist));
        }
        builder.add_track(meta);
    }
    builder.finish(previous)
}

/// Recursively lists audio files under `roots`, sorted for a deterministic
/// result. Follows symlinks but never visits the same directory, or lists the
/// same file, twice.
fn scan_audio_files(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut seen_files = HashSet::new();
    let mut visited = HashSet::new();
    // Reversed so the first configured folder is scanned first and wins
    // when the same file is reachable through two paths.
    let mut stack: Vec<PathBuf> = roots.iter().rev().cloned().collect();

    while let Some(dir) = stack.pop() {
        let Ok(canonical) = fs::canonicalize(&dir) else {
            continue;
        };
        if !visited.insert(canonical) {
            continue;
        }

        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) => {
                log::warn!("cannot read {}: {e}", dir.display());
                continue;
            }
        };

        for entry in entries.flatten() {
            let path = entry.path();
            // `fs::metadata` follows symlinks.
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() && is_audio(&path) {
                let canonical = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
                if seen_files.insert(canonical) {
                    files.push(path);
                }
            }
        }
    }

    files.sort();
    files
}

fn is_audio(path: &Path) -> bool {
    mime_guess::from_path(path)
        .first()
        .is_some_and(|m| m.type_() == mime_guess::mime::AUDIO)
}

/// Everything the library needs from one file. Picture bytes are deliberately
/// not kept: an album's cover is embedded in every one of its tracks.
struct TrackMeta {
    path: PathBuf,
    modified: Option<SystemTime>,
    created_at: u64,

    title: Option<String>,
    /// Raw artist credits: one entry per tag value, split only on `;`/NUL.
    /// Soft separators (`, `, `feat.`, …) are resolved once the whole
    /// library is read (see [`resolve_artists`]).
    artists: Vec<String>,
    /// Whether `artists` came from an explicit multi-artist tag (`ARTISTS`),
    /// whose values are exact and must not be split further.
    artists_exact: bool,
    album: Option<String>,
    album_artist: Option<String>,
    genres: Vec<String>,
    date: Option<Timestamp>,
    track: Option<u32>,
    track_total: Option<u32>,
    disc: Option<u32>,
    disc_total: Option<u32>,
    lyrics: Option<String>,
    encoder: Option<String>,

    duration: Duration,
    bitrate: u32,
    has_cover: bool,
}

/// Reads a file's tags. Returns `None` for unreadable files instead of
/// aborting the whole run; a panic inside the tag parser is contained too.
fn read_track_meta(path: &Path) -> Option<TrackMeta> {
    match std::panic::catch_unwind(AssertUnwindSafe(|| read_track_meta_inner(path))) {
        Ok(Ok(meta)) => Some(meta),
        Ok(Err(e)) => {
            log::warn!("skipping {}: {e}", path.display());
            None
        }
        Err(_) => {
            log::error!("tag parser panicked on {}, skipping", path.display());
            None
        }
    }
}

fn read_track_meta_inner(path: &Path) -> Result<TrackMeta, FileParseError> {
    let tagged_file = open_tagged(path)?;
    let properties = tagged_file.properties();

    let (modified, created_at) = match fs::metadata(path) {
        Ok(m) => {
            let modified = m.modified().ok();
            let created = m.created().ok().or(modified);
            let secs = created
                .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            (modified, secs)
        }
        Err(_) => (None, 0),
    };

    let empty = Tag::new(lofty::tag::TagType::Id3v2);
    let tag = tagged_file
        .primary_tag()
        .or_else(|| tagged_file.first_tag())
        .unwrap_or(&empty);

    let non_empty = |s: &str| {
        let s = s.trim();
        (!s.is_empty()).then(|| s.to_string())
    };

    // A dedicated multi-artist tag (written by e.g. MusicBrainz Picard) is
    // exact; otherwise fall back to the usual artist field.
    let exact: Vec<String> = tag
        .get_strings(ItemKey::TrackArtists)
        .flat_map(split_hard)
        .collect();
    let artists_exact = !exact.is_empty();
    let artists = if artists_exact {
        exact
    } else {
        tag.get_strings(ItemKey::TrackArtist)
            .flat_map(split_hard)
            .collect()
    };

    let mut genres: Vec<String> = Vec::new();
    for raw in tag.get_strings(ItemKey::Genre) {
        genres.extend(split_genres(raw));
    }

    Ok(TrackMeta {
        path: path.to_path_buf(),
        modified,
        created_at,

        title: tag.title().as_deref().and_then(non_empty),
        artists: dedup(artists),
        artists_exact,
        album: tag.album().as_deref().and_then(non_empty),
        album_artist: tag.get_string(ItemKey::AlbumArtist).and_then(non_empty),
        genres,
        date: tag.date().map(Timestamp::from_lofty),
        // "0/12" is how some formats say there is no number.
        track: tag.track().filter(|n| *n > 0),
        track_total: tag.track_total(),
        disc: tag.disk().filter(|n| *n > 0),
        disc_total: tag.disk_total(),
        lyrics: lyrics_in(tag).map(str::to_string),
        encoder: tag.get_string(ItemKey::EncoderSettings).map(str::to_string),

        duration: properties.duration(),
        bitrate: properties.audio_bitrate().unwrap_or(0),
        has_cover: pick_cover(tag).is_some(),
    })
}

/// Opens a file leniently: the default `BestAttempt` mode still rejects many
/// real-world MP3s that play fine.
pub fn open_tagged(path: &Path) -> Result<TaggedFile, FileParseError> {
    Probe::open(path)?.options(lenient()).read()
}

/// As [`open_tagged`], for a file whose name does not tell its type.
pub fn read_tagged(file: fs::File, kind: FileType) -> Result<TaggedFile, FileParseError> {
    Probe::with_file_type(std::io::BufReader::new(file), kind)
        .options(lenient())
        .read()
}

/// How a file is read: the way that puts up with the most.
pub fn lenient() -> ParseOptions {
    ParseOptions::new().parsing_mode(ParsingMode::Relaxed)
}

/// Artist names that contain a soft separator but are one artist.
const KNOWN_ARTISTS: &[&str] = &[
    "AC/DC",
    "Tyler, The Creator",
    "Earth, Wind & Fire",
    "Crosby, Stills & Nash",
    "Crosby, Stills, Nash & Young",
    "Emerson, Lake & Palmer",
    "Blood, Sweat & Tears",
    "Peter, Paul and Mary",
    "Now, Now",
    "Me, Myself and I",
    "Up, Bustle and Out",
];

/// Separators that always mean "several artists".
fn split_hard(raw: &str) -> Vec<String> {
    raw.split([';', '\0'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// Separators that mean "several artists", matched case-insensitively.
/// The featuring ones always do; the others ([`AMBIGUOUS_SEPARATORS`]) also
/// appear inside single names ("Tyler, The Creator", "AC/DC").
const SOFT_SEPARATORS: &[&str] = &[
    ", ",
    " / ",
    "/",
    " feat. ",
    " feat ",
    " ft. ",
    " ft ",
    " featuring ",
];
const FEATURING_SEPARATORS: &[&str] = &[" feat. ", " feat ", " ft. ", " ft ", " featuring "];

fn has_featuring(name: &str) -> bool {
    let lower = name.to_lowercase();
    FEATURING_SEPARATORS.iter().any(|sep| lower.contains(sep))
}

fn dedup(names: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(names.len());
    for name in names {
        if !out.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            out.push(name);
        }
    }
    out
}

fn protection_key(name: &str) -> String {
    name.trim().to_lowercase()
}

/// Names that must not be split: every album artist in the library (album
/// artist tags hold the main artist, so "Tyler, The Creator" shows up there
/// whole) plus [`KNOWN_ARTISTS`]. Names with a "feat." are never one artist,
/// even as an album artist (singles often have one).
fn protected_artist_names(metas: &[TrackMeta]) -> HashSet<String> {
    metas
        .iter()
        .filter_map(|m| m.album_artist.as_deref())
        .filter(|name| !has_featuring(name))
        .chain(KNOWN_ARTISTS.iter().copied())
        .map(protection_key)
        .collect()
}

/// Cuts `raw` at every soft separator: the parts, and the separator text
/// found between consecutive parts.
fn split_soft(raw: &str) -> (Vec<&str>, Vec<&str>) {
    let lower = raw.to_lowercase();
    // Byte offsets match only if lowercasing kept the length; otherwise
    // (rare non-ASCII cases) do not split at all.
    if lower.len() != raw.len() {
        return (vec![raw], vec![]);
    }

    let (mut parts, mut seps) = (Vec::new(), Vec::new());
    let mut start = 0;
    let mut i = 0;
    while i < raw.len() {
        if !raw.is_char_boundary(i) {
            i += 1;
            continue;
        }
        let hit = SOFT_SEPARATORS
            .iter()
            .find(|sep| lower[i..].starts_with(*sep));
        match hit {
            Some(sep) => {
                parts.push(&raw[start..i]);
                seps.push(&raw[i..i + sep.len()]);
                i += sep.len();
                start = i;
            }
            _ => i += 1,
        }
    }
    parts.push(&raw[start..]);
    (parts, seps)
}

/// Turns raw artist credits into artist names, splitting on soft
/// separators except inside protected names. The longest run of parts that
/// forms a protected name wins: "Tyler, The Creator, Lola Young" gives
/// "Tyler, The Creator" and "Lola Young".
fn resolve_artists(raw: &[String], protected: &HashSet<String>) -> Vec<String> {
    let mut names = Vec::new();
    for credit in raw {
        let (parts, seps) = split_soft(credit);
        let mut i = 0;
        while i < parts.len() {
            let mut end = i + 1;
            for j in (i + 2..=parts.len()).rev() {
                let mut joined = String::from(parts[i]);
                for k in i + 1..j {
                    joined.push_str(seps[k - 1]);
                    joined.push_str(parts[k]);
                }
                if protected.contains(&protection_key(&joined)) {
                    end = j;
                    break;
                }
            }
            let mut name = String::from(parts[i]);
            for k in i + 1..end {
                name.push_str(seps[k - 1]);
                name.push_str(parts[k]);
            }
            let name = name.trim();
            if !name.is_empty() {
                names.push(name.to_string());
            }
            i = end;
        }
    }
    dedup(names)
}

/// Splits a genre field on the usual separators. Spaces are kept, so
/// "Hip Hop" stays a single genre.
pub fn split_genres(raw: &str) -> impl Iterator<Item = String> + '_ {
    raw.split([';', '/', ',', '\0'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// An MP3 has its lyrics under the second name only.
pub fn lyrics_in(tag: &Tag) -> Option<&str> {
    let text = |key| tag.get_string(key).filter(|text| !text.trim().is_empty());
    text(ItemKey::Lyrics).or_else(|| text(ItemKey::UnsyncLyrics))
}

fn pick_cover(tag: &Tag) -> Option<&Picture> {
    cover_among(tag.pictures()).map(|at| &tag.pictures()[at])
}

/// Where the cover is among the pictures of a file.
pub fn cover_among(pictures: &[Picture]) -> Option<usize> {
    COVER_PREFERENCE
        .iter()
        .find_map(|kind| pictures.iter().position(|p| p.pic_type() == *kind))
}

struct Builder {
    collection: MusicCollection,
    /// Albums that have a cover, with the track to extract it from.
    cover_sources: Vec<(Id, PathBuf, Option<SystemTime>)>,
}

impl Builder {
    fn new() -> Self {
        let mut builder = Self {
            collection: MusicCollection::new(),
            cover_sources: Vec::new(),
        };
        builder.artist(UNKNOWN_ARTIST);
        builder
    }

    fn artist(&mut self, name: &str) -> Id {
        let id = artist_id(name);
        match self.collection.artists.get_mut(&id) {
            Some(artist) => {
                if better_spelling(&artist.name, name) {
                    artist.name = name.to_string();
                }
            }
            None => {
                self.collection.artists.insert(
                    id,
                    Artist {
                        id,
                        name: name.to_string(),
                    },
                );
            }
        }
        id
    }

    fn genre(&mut self, raw: &str) -> Id {
        let id = genre_id(raw);
        let name = genre_name(raw);
        let genre = self.collection.genres.entry(id).or_insert_with(|| Genre {
            id,
            name: name.clone(),
        });
        if better_spelling(&genre.name, &name) {
            genre.name = name;
        }
        id
    }

    fn add_track(&mut self, meta: TrackMeta) {
        let id = song_id(&meta.path);

        let title = meta.title.clone().unwrap_or_else(|| {
            meta.path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        });

        let artists: Vec<Id> = meta.artists.iter().map(|a| self.artist(a)).collect();

        let mut genres: Vec<Id> = Vec::with_capacity(meta.genres.len());
        for raw in &meta.genres {
            let genre = self.genre(raw);
            if !genres.contains(&genre) {
                genres.push(genre);
            }
        }

        let mut song = Song::new(id, meta.path.clone());
        song.title = title;
        song.artists = artists;
        song.track = meta.track.unwrap_or(0);
        song.disc = meta.disc.unwrap_or(1);
        song.embedded_lyrics = meta.lyrics.clone();
        song.duration = meta.duration;
        song.bitrate = meta.bitrate;
        song.encoder = meta.encoder.clone().unwrap_or_default();
        song.created_at = meta.created_at;

        if let Some(album_name) = meta.album.as_deref() {
            let album = self.add_to_album(album_name, &meta, id);
            song.album = Some(album);
            let album = self.collection.albums.get_mut(&album).unwrap();
            for genre in &genres {
                if !album.genres.contains(genre) {
                    album.genres.push(*genre);
                }
            }
        }
        song.genres = genres;

        self.collection.songs.insert(id, song);
    }

    /// Files `song` under its album, creating the album on first sight. Album
    /// fields missing on the first track are filled from later ones.
    fn add_to_album(&mut self, name: &str, meta: &TrackMeta, song: Id) -> Id {
        let album_artist_name = meta
            .album_artist
            .as_deref()
            .or(meta.artists.first().map(String::as_str))
            .unwrap_or(UNKNOWN_ARTIST)
            .to_string();
        let id = album_id(name, &album_artist_name);
        let artist = self.artist(&album_artist_name);

        self.collection.albums.entry(id).or_insert_with(|| {
            let mut album = Album::new(id);
            album.name = name.to_string();
            album.artist = Some(artist);
            album
        });

        let album = self.collection.albums.get_mut(&id).unwrap();
        if better_spelling(&album.name, name) {
            album.name = name.to_string();
        }
        album.songs.push(song);
        album.date = album.date.or(meta.date);
        album.songs_count = album.songs_count.max(meta.track_total.unwrap_or(0));
        album.disc_total = album.disc_total.max(meta.disc_total.unwrap_or(1));

        if album.cover.is_none() && meta.has_cover {
            // Placeholder until the cover is actually extracted in `finish`.
            album.cover = Some(id);
            self.cover_sources
                .push((id, meta.path.clone(), meta.modified));
        }

        id
    }

    fn finish(mut self, previous: &MusicCollection) -> MusicCollection {
        // A file whose tags are changed is a new one to the disk: it came into
        // the library when it was first seen.
        for (id, song) in &mut self.collection.songs {
            if let Some(known) = previous.songs.get(id) {
                song.created_at = song.created_at.min(known.created_at);
            }
        }

        // Track order inside each album: disc, then track number, then title.
        let songs = &self.collection.songs;
        for album in self.collection.albums.values_mut() {
            album.songs.sort_by(|a, b| {
                let (a, b) = (&songs[a], &songs[b]);
                (a.disc, a.track, &a.title).cmp(&(b.disc, b.track, &b.title))
            });
            album.songs_count = album.songs_count.max(album.songs.len() as u32);
        }

        let covers = par_map(&self.cover_sources, |(album, source, modified)| {
            resolve_cover(*album, source, *modified, previous)
        });

        for ((album_id, _, _), cover) in self.cover_sources.iter().zip(covers) {
            match cover {
                Some(cover) => {
                    self.collection.covers.insert(*album_id, cover);
                }
                None => {
                    if let Some(album) = self.collection.albums.get_mut(album_id) {
                        album.cover = None;
                    }
                }
            }
        }

        prune_cover_store(&self.collection);
        self.collection
    }
}

/// Returns the album's cover, reusing the previous run's file and palette
/// when it is newer than the source track; otherwise extracts it again.
fn resolve_cover(
    album: Id,
    source: &Path,
    source_modified: Option<SystemTime>,
    previous: &MusicCollection,
) -> Option<Cover> {
    if let Some(old) = previous.covers.get(&album) {
        let cover_modified = fs::metadata(old.get_path()).and_then(|m| m.modified()).ok();
        let fresh = match (cover_modified, source_modified) {
            (Some(cover), Some(source)) => cover >= source,
            _ => false,
        };
        if fresh && !old.swatches.is_empty() {
            return Some(old.clone());
        }
    }

    let result = std::panic::catch_unwind(AssertUnwindSafe(|| extract_cover(album, source)));
    match result {
        Ok(Ok(cover)) => cover,
        Ok(Err(e)) => {
            log::warn!("cover extraction failed for {}: {e}", source.display());
            None
        }
        Err(_) => {
            log::error!("cover extraction panicked on {}", source.display());
            None
        }
    }
}

fn extract_cover(album: Id, source: &Path) -> Result<Option<Cover>, Box<dyn std::error::Error>> {
    let tagged_file = open_tagged(source)?;
    let Some(picture) = tagged_file
        .primary_tag()
        .and_then(pick_cover)
        .or_else(|| tagged_file.tags().iter().find_map(pick_cover))
    else {
        return Ok(None);
    };

    let data = picture.data();
    let mime = match picture.mime_type() {
        Some(mime) => mime.clone(),
        None => match image::guess_format(data) {
            Ok(image::ImageFormat::Jpeg) => MimeType::Jpeg,
            Ok(image::ImageFormat::Gif) => MimeType::Gif,
            Ok(image::ImageFormat::Bmp) => MimeType::Bmp,
            Ok(image::ImageFormat::Tiff) => MimeType::Tiff,
            _ => MimeType::Png,
        },
    };

    let mut cover = Cover::new(album, &mime, data);
    let path = cover.get_path();
    fs::File::create(&path)?.write_all(data)?;
    cover.swatches = kmeans::extract_album_palette(&path, 5).unwrap_or_default();
    Ok(Some(cover))
}

/// Deletes cover files no album points to anymore (removed albums, or a cover
/// whose format changed). The default `__unresolved` cover is kept.
fn prune_cover_store(collection: &MusicCollection) {
    let keep: HashSet<PathBuf> = collection.covers.values().map(Cover::get_path).collect();
    let Ok(entries) = fs::read_dir(Utils::covers_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_default = entry
            .file_name()
            .to_string_lossy()
            .starts_with("__unresolved");
        if !is_default
            && path.is_file()
            && !keep.contains(&path)
            && let Err(e) = fs::remove_file(&path)
        {
            log::warn!("cannot remove stale cover {}: {e}", path.display());
        }
    }
}

/// Builds the search index over song titles, album names and artist names.
/// It is derived data, never stored in the cache.
pub fn build_search_index(collection: &MusicCollection) -> Di<IdKey> {
    let mut index = Di::new();
    for (id, artist) in &collection.artists {
        if artist.name != UNKNOWN_ARTIST {
            index.insert(&artist.name, IdKey::ArtistName(*id));
        }
    }
    for (id, album) in &collection.albums {
        index.insert(&album.name, IdKey::AlbumName(*id));
    }
    for (id, song) in &collection.songs {
        index.insert(&song.title, IdKey::SongTitle(*id));
    }
    index.finalize();
    index
}

/// Maps `f` over `items` on all cores, keeping the input order.
fn par_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    if items.is_empty() {
        return Vec::new();
    }
    let workers = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(items.len());
    let next = AtomicUsize::new(0);

    let mut results: Vec<Option<R>> = (0..items.len()).map(|_| None).collect();
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut local = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= items.len() {
                            break local;
                        }
                        local.push((i, f(&items[i])));
                    }
                })
            })
            .collect();

        for handle in handles {
            for (i, r) in handle.join().expect("indexing worker panicked") {
                results[i] = Some(r);
            }
        }
    });

    results
        .into_iter()
        .map(|r| r.expect("every item is processed once"))
        .collect()
}

/// Serializes the tests that index: they share a cover store, in a temporary
/// folder, and would prune each other's covers.
#[cfg(test)]
pub(crate) fn cache_env_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spellings_prefer_mixed_case() {
        assert!(better_spelling("TORY LANEZ", "Tory Lanez"));
        assert!(better_spelling("tory lanez", "Tory Lanez"));
        assert!(!better_spelling("Tory Lanez", "TORY LANEZ"));
        // Names written in capitals on purpose stay as they are.
        assert!(!better_spelling("ABBA", "ABBA"));
    }

    #[test]
    fn ids_are_stable() {
        assert_eq!(artist_id("Björk"), artist_id("Björk"));
        assert_eq!(artist_id("Tory Lanez"), artist_id("TORY  LANEZ"));
        assert_eq!(
            album_id("I LIKE", "Tory Lanez"),
            album_id("I Like", "TORY LANEZ")
        );
        assert_ne!(artist_id("a"), artist_id("b"));
        assert_ne!(album_id("ab", "c"), album_id("a", "bc"));
        assert_eq!(
            song_id(Path::new("/music/a.flac")),
            song_id(Path::new("/music/a.flac"))
        );
    }

    #[test]
    fn genre_splitting() {
        let g: Vec<_> = split_genres("Hip Hop; Jazz/Soul,,").collect();
        assert_eq!(g, ["Hip Hop", "Jazz", "Soul"]);
    }

    #[test]
    fn genres_are_one_however_they_are_written() {
        for (a, b) in [
            ("Hip-Hop", "hip hop"),
            ("HipHop", "Hip Hop"),
            ("R&B", "RnB"),
            ("Drum and Bass", "Drum & Bass"),
            ("K-Pop", "k-pop"),
        ] {
            assert_eq!(genre_id(a), genre_id(b), "{a} and {b}");
        }
        for (a, b) in [("K-Pop", "Pop"), ("Rock", "K-Rock"), ("Rap", "R&B")] {
            assert_ne!(genre_id(a), genre_id(b), "{a} and {b}");
        }
        assert_eq!(genre_name("j-pop"), "J-Pop");
        assert_eq!(genre_name("city pop"), "City Pop");
        assert_eq!(genre_name("children's"), "Children's");
        assert_eq!(genre_name("R&B"), "R&B");
    }

    #[test]
    fn an_album_has_the_genres_of_its_songs() {
        let mut builder = Builder::new();
        for (path, genres) in [
            ("a", vec!["hip hop", "Jazz"]),
            ("b", vec!["Hip-Hop", "HIP HOP"]),
            ("c", vec![]),
        ] {
            builder.add_track(TrackMeta {
                album: Some("Album".into()),
                genres: genres.into_iter().map(String::from).collect(),
                ..TrackMeta::nameless(path)
            });
        }
        let c = &builder.collection;
        let (hip_hop, jazz) = (genre_id("Hip Hop"), genre_id("Jazz"));
        let genres_of = |path: &str| c.songs[&song_id(Path::new(path))].genres.clone();
        assert_eq!(genres_of("a"), [hip_hop, jazz]);
        assert_eq!(genres_of("b"), [hip_hop]);
        assert_eq!(genres_of("c"), []);
        assert_eq!(c.albums.values().next().unwrap().genres, [hip_hop, jazz]);
        assert_eq!(c.genres.len(), 2);
    }

    #[test]
    fn a_track_keeps_the_date_it_came_in() {
        let library = |created_at, previous: &MusicCollection| {
            let mut builder = Builder::new();
            builder.add_track(TrackMeta {
                created_at,
                ..TrackMeta::nameless("a")
            });
            builder.finish(previous)
        };
        let _env = cache_env_lock();
        let first = library(100, &MusicCollection::new());
        let edited = library(200, &first);
        assert_eq!(edited.songs[&song_id(Path::new("a"))].created_at, 100);
    }

    impl TrackMeta {
        /// A file without any tag.
        fn nameless(path: &str) -> TrackMeta {
            TrackMeta {
                path: path.into(),
                modified: None,
                created_at: 0,
                title: None,
                artists: vec![],
                artists_exact: false,
                album: None,
                album_artist: None,
                genres: vec![],
                date: None,
                track: None,
                track_total: None,
                disc: None,
                disc_total: None,
                lyrics: None,
                encoder: None,
                duration: Duration::ZERO,
                bitrate: 0,
                has_cover: false,
            }
        }
    }

    fn resolve(raw: &str, album_artists: &[&str]) -> Vec<String> {
        let protected: HashSet<String> = album_artists
            .iter()
            .copied()
            .filter(|name| !has_featuring(name))
            .chain(KNOWN_ARTISTS.iter().copied())
            .map(protection_key)
            .collect();
        resolve_artists(&split_hard(raw), &protected)
    }

    #[test]
    fn artist_splitting() {
        assert_eq!(resolve("A / B", &[]), ["A", "B"]);
        assert_eq!(resolve("A; B;", &[]), ["A", "B"]);
        assert_eq!(resolve("Solo", &[]), ["Solo"]);
        assert_eq!(
            resolve("Kanye West, Ant Clemons", &["Kanye West"]),
            ["Kanye West", "Ant Clemons"]
        );
        assert_eq!(
            resolve("Crush feat. Dynamicduo", &[]),
            ["Crush", "Dynamicduo"]
        );
        assert_eq!(resolve("Cumulus. feat. Ruoma", &[]), ["Cumulus.", "Ruoma"]);
        assert_eq!(resolve("A FT. B", &[]), ["A", "B"]);
        assert_eq!(resolve("A, B, a", &[]), ["A", "B"], "deduplicated");
    }

    #[test]
    fn artist_names_with_separators_are_kept() {
        assert_eq!(resolve("Tyler, The Creator", &[]), ["Tyler, The Creator"]);
        assert_eq!(
            resolve("Tyler, The Creator, Lola Young", &[]),
            ["Tyler, The Creator", "Lola Young"]
        );
        assert_eq!(resolve("AC/DC", &[]), ["AC/DC"]);
        assert_eq!(
            resolve("Earth, Wind & Fire feat. X", &[]),
            ["Earth, Wind & Fire", "X"]
        );
        for band in [
            "Kool & The Gang",
            "She & Him",
            "The Mamas & The Papas",
            "Lil Nas X",
        ] {
            assert_eq!(resolve(band, &[]), [band]);
        }
        assert_eq!(resolve("Røyksopp, Robyn", &[]), ["Røyksopp", "Robyn"]);
        assert_eq!(
            resolve("米津玄師 feat. 菅田将暉", &[]),
            ["米津玄師", "菅田将暉"]
        );
        assert_eq!(
            resolve("İzel, B", &[]),
            ["İzel, B"],
            "lowercasing changes the length: no split"
        );
        // "feat." is never part of a name, even when it is an album artist.
        assert_eq!(
            resolve("Cumulus. feat. Ruoma", &["Cumulus. feat. Ruoma"]).len(),
            2
        );
        // Learned from the library: an album artist is one artist.
        assert_eq!(
            resolve("Hall, Oates, Guest", &["Hall, Oates"]),
            ["Hall, Oates", "Guest"]
        );
    }

    /// Indexes a real music folder twice and checks the second run is
    /// identical to the first. Reads `ORCHESTRE_TEST_MUSIC` (default
    /// `~/Music`) without modifying it; the cache goes to a temp dir.
    ///
    /// `cargo test -- --ignored reindex_is_idempotent --nocapture`
    #[test]
    #[ignore]
    fn reindex_is_idempotent() {
        let _env = cache_env_lock();
        let _ = env_logger::builder().is_test(true).try_init();
        let cache = std::env::temp_dir().join(format!("orchestre-test-{}", std::process::id()));

        let root = std::env::var_os("ORCHESTRE_TEST_MUSIC")
            .map(PathBuf::from)
            .unwrap_or_else(|| dirs::home_dir().unwrap().join("Music"));
        // The same folder listed twice must not index anything twice.
        let roots = [root.clone(), root.clone()];

        let t = std::time::Instant::now();
        let first = build_collection(&roots[..1], &MusicCollection::new(), |_| {});
        let cold = t.elapsed();
        let t = std::time::Instant::now();
        let second = build_collection(&roots, &first, |_| {});
        let warm = t.elapsed();
        eprintln!(
            "{} songs, {} albums, {} artists, {} covers; cold {cold:?}, warm {warm:?}",
            second.songs.len(),
            second.albums.len(),
            second.artists.len(),
            second.covers.len()
        );

        assert!(
            !first.songs.is_empty(),
            "no audio found under {}",
            root.display()
        );
        assert_eq!(first.songs.len(), second.songs.len());
        assert_eq!(first.artists.len(), second.artists.len());
        assert_eq!(first.albums.len(), second.albums.len());

        let mut filed = 0;
        for (id, album) in &second.albums {
            let unique: HashSet<_> = album.songs.iter().collect();
            assert_eq!(
                unique.len(),
                album.songs.len(),
                "duplicate song in {}",
                album.name
            );
            assert_eq!(album.songs, first.albums[id].songs);
            assert!(second.artists.contains_key(&album.artist.unwrap()));
            filed += album.songs.len();
        }
        let with_album = second.songs.values().filter(|s| s.album.is_some()).count();
        assert_eq!(filed, with_album);
        for song in second.songs.values() {
            assert!(song.artists.iter().all(|a| second.artists.contains_key(a)));
        }

        assert!(
            second.same_library(&first),
            "an unchanged rescan must be a no-op"
        );

        let encoded = bincode::encode_to_vec(&second, bincode::config::standard()).unwrap();
        eprintln!("encoded cache: {} KiB", encoded.len() / 1024);

        let index = build_search_index(&second);
        let some_title = &second.songs.values().next().unwrap().title;
        let hits = index.search(some_title, 5);
        assert!(
            hits.iter().any(|(keys, _)| keys.iter().any(
                |k| matches!(k, IdKey::SongTitle(id) if &second.songs[id].title == some_title)
            )),
            "searching a title must find that song"
        );

        // Deleting a file must be noticed. Done on copies inside the temp dir.
        let copies = cache.join("music");
        fs::create_dir_all(&copies).unwrap();
        for song in first.songs.values().take(3) {
            fs::copy(
                &song.file_path,
                copies.join(song.file_path.file_name().unwrap()),
            )
            .unwrap();
        }
        let before = build_collection(&[copies.clone()], &MusicCollection::new(), |_| {});
        let victim = fs::read_dir(&copies)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        fs::remove_file(&victim).unwrap();
        let after = build_collection(&[copies.clone()], &before, |_| {});
        assert_eq!(before.songs.len(), 3);
        assert_eq!(after.songs.len(), 2);
        assert!(!after.same_library(&before));

        let _ = fs::remove_dir_all(&cache);
    }

    #[test]
    fn par_map_keeps_order() {
        let input: Vec<u32> = (0..1000).collect();
        let out = par_map(&input, |x| x * 2);
        assert_eq!(out, input.iter().map(|x| x * 2).collect::<Vec<_>>());
    }
}
