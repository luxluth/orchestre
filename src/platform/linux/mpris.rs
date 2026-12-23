use std::{
    collections::HashMap,
    path::Path,
    time::{Duration, Instant},
};

use tokio::sync::mpsc as tokio_mpsc;
use zbus::{ObjectPath, OwnedVariant, Variant, interface, object_server::SignalEmitter};

use crate::{
    orchestra::{Orchestra, audio::LoopMode, track::Id},
    platform::PlatformMessage,
};

pub struct MprisRoot {
    pub identity: String,
    pub desktop_entry: String,
}

#[interface(name = "org.mpris.MediaPlayer2")]
impl MprisRoot {
    fn raise(&self) {}
    fn quit(&self) {}

    #[zbus(property)]
    fn can_quit(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn can_raise(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn identity(&self) -> &str {
        &self.identity
    }

    #[zbus(property)]
    fn desktop_entry(&self) -> &str {
        &self.desktop_entry
    }

    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        vec!["file".to_string()]
    }

    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        vec!["audio/mpeg".to_string(), "audio/flac".to_string()]
    }
}

pub struct MprisPlayer {
    pub tx: tokio_mpsc::UnboundedSender<PlatformMessage>,
    pub song_id: Option<Id>,
    pub playback_status: &'static str,
    pub position_us: i64,
    pub position_updated_at: Instant,
    pub volume: f64,
    pub shuffle: bool,
    pub loop_status: &'static str,
    pub metadata: HashMap<String, OwnedVariant>,
}

impl MprisPlayer {
    fn current_position_us(&self) -> i64 {
        if self.playback_status == "Playing" {
            self.position_us + self.position_updated_at.elapsed().as_micros() as i64
        } else {
            self.position_us
        }
    }

    /// Updates the stored position and returns `Some(pos_us)` if a `Seeked` signal should be emitted.
    pub fn sync_position(&mut self, elapsed: Duration, same_track: bool) -> Option<i64> {
        let expected = self.current_position_us();
        let next = elapsed.as_micros() as i64;
        let jumped = (next - expected).abs() > 1_500_000;

        self.position_us = next;
        self.position_updated_at = Instant::now();

        (jumped && same_track).then_some(next)
    }
}

#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl MprisPlayer {
    fn play(&self) {
        let _ = self.tx.send(PlatformMessage::Play);
    }

    fn pause(&self) {
        let _ = self.tx.send(PlatformMessage::Pause);
    }

    fn play_pause(&self) {
        let _ = self.tx.send(PlatformMessage::PlayPause);
    }

    fn next(&self) {
        let _ = self.tx.send(PlatformMessage::Next);
    }

    fn previous(&self) {
        let _ = self.tx.send(PlatformMessage::Previous);
    }

    fn seek(&self, offset: i64) {
        let target_us = self.current_position_us().saturating_add(offset).max(0) as u64;
        let _ = self
            .tx
            .send(PlatformMessage::Seek(Duration::from_micros(target_us)));
    }

    fn set_position(&self, track_id: ObjectPath<'_>, position: i64) {
        // MPRIS spec: ignore if track_id does not match the currently playing track
        if track_id.as_str() != track_object_path(self.song_id) {
            return;
        }
        if position >= 0 {
            let _ = self.tx.send(PlatformMessage::Seek(Duration::from_micros(
                position as u64,
            )));
        }
    }

    #[zbus(property)]
    fn set_volume(&mut self, volume: f64) {
        let clamped = volume.clamp(0.0, 1.0);
        self.volume = clamped;
        let _ = self.tx.send(PlatformMessage::SetVolume(clamped as f32));
    }

    #[zbus(property)]
    fn set_shuffle(&mut self, shuffle: bool) {
        self.shuffle = shuffle;
        let _ = self.tx.send(PlatformMessage::Shuffle(shuffle));
    }

    #[zbus(property)]
    fn set_loop_status(&mut self, status: &str) {
        let next = match status {
            "None" => Some((LoopMode::Off, "None")),
            "Track" => Some((LoopMode::Track, "Track")),
            "Playlist" => Some((LoopMode::Queue, "Playlist")),
            _ => None,
        };

        if let Some((mode, static_status)) = next {
            self.loop_status = static_status;
            let _ = self.tx.send(PlatformMessage::SetLoopMode(mode));
        }
    }

    #[zbus(signal)]
    pub async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> &str {
        self.playback_status
    }

    #[zbus(property)]
    fn loop_status(&self) -> &str {
        self.loop_status
    }

    #[zbus(property)]
    fn shuffle(&self) -> bool {
        self.shuffle
    }

    #[zbus(property)]
    fn volume(&self) -> f64 {
        self.volume
    }

    #[zbus(property)]
    fn position(&self) -> i64 {
        self.current_position_us()
    }

    #[zbus(property)]
    fn metadata(&self) -> &HashMap<String, OwnedVariant> {
        &self.metadata
    }

    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_seek(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
}

fn track_object_path(song_id: Option<Id>) -> String {
    match song_id.and_then(|id| id.digest()) {
        Some(d) => format!("/org/mpris/MediaPlayer2/track/{d:x}"),
        None => "/org/mpris/MediaPlayer2/TrackList/NoTrack".to_string(),
    }
}

fn path_to_file_url(path: &Path) -> String {
    // Percent-encode characters that break file:// URIs in desktop widgets
    let mut out = String::from("file://");
    for byte in path.to_string_lossy().bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            b => {
                use std::fmt::Write;
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}

pub fn build_metadata(
    song_id: Option<Id>,
    orchestra: Option<&Orchestra>,
) -> HashMap<String, OwnedVariant> {
    let mut map = HashMap::new();

    let (Some(song_id), Some(orch)) = (song_id, orchestra) else {
        return map;
    };
    let Some(song) = orch.collection.songs.get(&song_id) else {
        return map;
    };

    let insert = |map: &mut HashMap<String, OwnedVariant>, key: &str, val: Variant<'_>| {
        if let Ok(owned) = OwnedVariant::try_from(val) {
            map.insert(key.to_string(), owned);
        }
    };

    // mpris:trackid is required by the spec and must be a valid D-Bus object path
    let track_path = match song.id.digest() {
        Some(d) => format!("/org/mpris/MediaPlayer2/track/{d:x}"),
        None => "/org/mpris/MediaPlayer2/TrackList/NoTrack".to_string(),
    };
    if let Ok(obj_path) = ObjectPath::try_from(track_path) {
        insert(&mut map, "mpris:trackid", Variant::from(obj_path));
    }

    insert(
        &mut map,
        "mpris:length",
        Variant::from(song.duration.as_micros() as i64),
    );
    insert(&mut map, "xesam:title", Variant::from(song.title.clone()));
    insert(
        &mut map,
        "xesam:url",
        Variant::from(path_to_file_url(&song.file_path)),
    );
    if song.track > 0 {
        insert(
            &mut map,
            "xesam:trackNumber",
            Variant::from(song.track as i32),
        );
    }
    if song.disc > 0 {
        insert(
            &mut map,
            "xesam:discNumber",
            Variant::from(song.disc as i32),
        );
    }

    let artists: Vec<String> = song
        .artists
        .iter()
        .filter_map(|id| orch.collection.artists.get(id))
        .map(|a| a.name.clone())
        .collect();
    if !artists.is_empty() {
        insert(&mut map, "xesam:artist", Variant::from(artists));
    }

    if let Some(album) = song.album.and_then(|id| orch.collection.albums.get(&id)) {
        if !album.name.is_empty() {
            insert(&mut map, "xesam:album", Variant::from(album.name.clone()));
        }

        if let Some(artist) = album.artist.and_then(|id| orch.collection.artists.get(&id)) {
            insert(
                &mut map,
                "xesam:albumArtist",
                Variant::from(vec![artist.name.clone()]),
            );
        }

        if !album.genres.is_empty() {
            let genres: Vec<String> = album
                .genres
                .iter()
                .filter_map(|id| orch.get_genre(id))
                .map(|g| g.name.clone())
                .collect();
            insert(&mut map, "xesam:genre", Variant::from(genres));
        }

        if let Some(date) = album.date {
            insert(
                &mut map,
                "xesam:contentCreated",
                Variant::from(date.to_string()),
            );
        }

        if let Some(cover) = album.cover.and_then(|id| orch.collection.covers.get(&id)) {
            insert(
                &mut map,
                "mpris:artUrl",
                Variant::from(path_to_file_url(&cover.get_path())),
            );
        }
    }

    map
}
