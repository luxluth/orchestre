//! The media panel of Windows, on its lock screen and by its volume, and the
//! media keys: "system media transport controls".

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use mtk::windowing::WindowHandle;
use windows::{
    Foundation::TypedEventHandler,
    Media::{
        AutoRepeatModeChangeRequestedEventArgs, MediaPlaybackAutoRepeatMode, MediaPlaybackStatus,
        MediaPlaybackType, Playback::MediaPlayer, PlaybackPositionChangeRequestedEventArgs,
        ShuffleEnabledChangeRequestedEventArgs, SystemMediaTransportControls,
        SystemMediaTransportControlsButton, SystemMediaTransportControlsButtonPressedEventArgs,
        SystemMediaTransportControlsTimelineProperties,
    },
    Storage::{StorageFile, Streams::RandomAccessStreamReference},
    core::{HSTRING, Result},
};

use crate::{
    orchestra::{
        Orchestra,
        audio::{LoopMode, PlayerSnapshot},
        track::Id,
    },
    platform::PlatformMessage,
};

/// How often the position is told while a track plays without a jump: Windows
/// asks for no more than it needs to draw it.
const TIMELINE_EVERY: Duration = Duration::from_secs(4);

/// What is told of a track.
#[derive(Debug, Default, PartialEq)]
struct Track {
    title: String,
    artist: String,
    album: String,
    album_artist: String,
    number: u32,
    duration: Duration,
    cover: Option<PathBuf>,
}

impl Track {
    fn find(id: Id, orchestra: &Orchestra) -> Option<Self> {
        let collection = &orchestra.collection;
        let song = collection.songs.get(&id)?;
        let artists: Vec<&str> = song
            .artists
            .iter()
            .filter_map(|id| collection.artists.get(id))
            .map(|artist| artist.name.as_str())
            .collect();
        let album = song.album.and_then(|id| collection.albums.get(&id));

        Some(Self {
            title: song.title.clone(),
            artist: artists.join(", "),
            album: album.map(|a| a.name.clone()).unwrap_or_default(),
            album_artist: album
                .and_then(|a| collection.artists.get(&a.artist?))
                .map(|artist| artist.name.clone())
                .unwrap_or_default(),
            number: song.track,
            duration: song.duration,
            cover: album
                .and_then(|a| collection.covers.get(&a.cover?))
                .map(|cover| cover.get_path()),
        })
    }
}

/// The position as Windows was last told it.
struct Timeline {
    position: Duration,
    at: Instant,
    playing: bool,
}

impl Timeline {
    /// Whether to tell the position `now` is `elapsed`: it is due, or it is not
    /// where playing on from the last one leads.
    fn is_due(&self, elapsed: Duration, now: Instant) -> bool {
        let since = now.duration_since(self.at);
        let expected = if self.playing {
            self.position + since
        } else {
            self.position
        };
        elapsed.abs_diff(expected) > Duration::from_millis(1500)
            || self.playing && since >= TIMELINE_EVERY
    }
}

pub struct MediaControls {
    // Never plays anything: it is what gives a thread without a window its
    // controls, and they last as long as it.
    _player: MediaPlayer,
    controls: SystemMediaTransportControls,
    song_id: Option<Id>,
    duration: Duration,
    timeline: Timeline,
}

impl MediaControls {
    pub fn new<M>(handle: WindowHandle<M>) -> Result<Self>
    where
        M: From<PlatformMessage> + Send + 'static,
    {
        let player = MediaPlayer::new()?;
        // It would drive the controls by its own playback.
        player.CommandManager()?.SetIsEnabled(false)?;
        let controls = player.SystemMediaTransportControls()?;

        controls.SetIsEnabled(false)?;
        controls.SetIsPlayEnabled(true)?;
        controls.SetIsPauseEnabled(true)?;
        controls.SetIsNextEnabled(true)?;
        controls.SetIsPreviousEnabled(true)?;
        listen(&controls, handle)?;

        Ok(Self {
            _player: player,
            controls,
            song_id: None,
            duration: Duration::ZERO,
            timeline: Timeline {
                position: Duration::ZERO,
                at: Instant::now(),
                playing: false,
            },
        })
    }

    pub fn set_state(
        &mut self,
        snapshot: &PlayerSnapshot,
        orchestra: Option<&Orchestra>,
    ) -> Result<()> {
        let changed = self.song_id != snapshot.song_id;
        if changed {
            self.song_id = snapshot.song_id;
            self.show_track(orchestra)?;
        }

        let playing = snapshot.is_playing && !snapshot.is_paused;
        self.controls
            .SetPlaybackStatus(playback_status(snapshot, playing))?;
        self.controls.SetShuffleEnabled(snapshot.is_shuffled)?;
        self.controls
            .SetAutoRepeatMode(repeat_mode(snapshot.loop_mode))?;

        let toggled = self.timeline.playing != playing;
        if changed || toggled || self.timeline.is_due(snapshot.elapsed, Instant::now()) {
            self.show_position(snapshot.elapsed, playing)?;
        }
        Ok(())
    }

    /// The tracks may have other names, or the current one a name at last.
    pub fn set_library(&mut self, orchestra: &Orchestra) -> Result<()> {
        self.show_track(Some(orchestra))?;
        self.show_position(self.timeline.position, self.timeline.playing)
    }

    pub fn tick(&mut self, elapsed: Duration) -> Result<()> {
        // Only a playing track ticks.
        if self.timeline.is_due(elapsed, Instant::now()) {
            self.show_position(elapsed, self.timeline.playing)?;
        }
        Ok(())
    }

    fn show_track(&mut self, orchestra: Option<&Orchestra>) -> Result<()> {
        let updater = self.controls.DisplayUpdater()?;
        updater.ClearAll()?;
        // Without a track there is no panel, and the media keys are left to
        // the other apps.
        self.controls.SetIsEnabled(self.song_id.is_some())?;

        let track = self
            .song_id
            .zip(orchestra)
            .and_then(|(id, orchestra)| Track::find(id, orchestra))
            .unwrap_or_default();
        self.duration = track.duration;

        updater.SetType(MediaPlaybackType::Music)?;
        let music = updater.MusicProperties()?;
        music.SetTitle(&HSTRING::from(track.title))?;
        music.SetArtist(&HSTRING::from(track.artist))?;
        music.SetAlbumTitle(&HSTRING::from(track.album))?;
        music.SetAlbumArtist(&HSTRING::from(track.album_artist))?;
        music.SetTrackNumber(track.number)?;
        if let Some(cover) = track.cover {
            // The rest is worth telling without it.
            match picture(&cover) {
                Ok(picture) => updater.SetThumbnail(&picture)?,
                Err(e) => log::warn!("cannot show {}: {e}", cover.display()),
            }
        }
        updater.Update()
    }

    fn show_position(&mut self, position: Duration, playing: bool) -> Result<()> {
        let position = position.min(self.duration);
        self.timeline = Timeline {
            position,
            at: Instant::now(),
            playing,
        };

        let timeline = SystemMediaTransportControlsTimelineProperties::new()?;
        timeline.SetStartTime(Duration::ZERO.into())?;
        timeline.SetMinSeekTime(Duration::ZERO.into())?;
        timeline.SetPosition(position.into())?;
        timeline.SetMaxSeekTime(self.duration.into())?;
        timeline.SetEndTime(self.duration.into())?;
        self.controls.UpdateTimelineProperties(&timeline)
    }
}

/// Sends the app what is asked of it on the controls.
fn listen<M>(controls: &SystemMediaTransportControls, handle: WindowHandle<M>) -> Result<()>
where
    M: From<PlatformMessage> + Send + 'static,
{
    type Controls = SystemMediaTransportControls;

    let send = handle.clone();
    controls.ButtonPressed(&TypedEventHandler::<
        Controls,
        SystemMediaTransportControlsButtonPressedEventArgs,
    >::new(move |_, args| {
        if let Some(message) = button_message(args.ok()?.Button()?) {
            let _ = send.send(M::from(message));
        }
        Ok(())
    }))?;

    let send = handle.clone();
    controls.PlaybackPositionChangeRequested(&TypedEventHandler::<
        Controls,
        PlaybackPositionChangeRequestedEventArgs,
    >::new(move |_, args| {
        let position = args.ok()?.RequestedPlaybackPosition()?;
        // In tenths of a microsecond.
        let position = Duration::from_micros(position.Duration.max(0) as u64 / 10);
        let _ = send.send(M::from(PlatformMessage::Seek(position)));
        Ok(())
    }))?;

    let send = handle.clone();
    controls.ShuffleEnabledChangeRequested(&TypedEventHandler::<
        Controls,
        ShuffleEnabledChangeRequestedEventArgs,
    >::new(move |_, args| {
        let shuffle = args.ok()?.RequestedShuffleEnabled()?;
        let _ = send.send(M::from(PlatformMessage::Shuffle(shuffle)));
        Ok(())
    }))?;

    controls.AutoRepeatModeChangeRequested(&TypedEventHandler::<
        Controls,
        AutoRepeatModeChangeRequestedEventArgs,
    >::new(move |_, args| {
        let mode = loop_mode(args.ok()?.RequestedAutoRepeatMode()?);
        let _ = handle.send(M::from(PlatformMessage::SetLoopMode(mode)));
        Ok(())
    }))?;
    Ok(())
}

fn picture(path: &std::path::Path) -> Result<RandomAccessStreamReference> {
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path))?.join()?;
    RandomAccessStreamReference::CreateFromFile(&file)
}

fn button_message(button: SystemMediaTransportControlsButton) -> Option<PlatformMessage> {
    Some(match button {
        SystemMediaTransportControlsButton::Play => PlatformMessage::Play,
        SystemMediaTransportControlsButton::Pause => PlatformMessage::Pause,
        SystemMediaTransportControlsButton::Next => PlatformMessage::Next,
        SystemMediaTransportControlsButton::Previous => PlatformMessage::Previous,
        _ => return None,
    })
}

fn playback_status(snapshot: &PlayerSnapshot, playing: bool) -> MediaPlaybackStatus {
    if snapshot.song_id.is_none() {
        MediaPlaybackStatus::Closed
    } else if playing {
        MediaPlaybackStatus::Playing
    } else if snapshot.is_paused {
        MediaPlaybackStatus::Paused
    } else {
        MediaPlaybackStatus::Stopped
    }
}

fn repeat_mode(mode: LoopMode) -> MediaPlaybackAutoRepeatMode {
    match mode {
        LoopMode::Off => MediaPlaybackAutoRepeatMode::None,
        LoopMode::Track => MediaPlaybackAutoRepeatMode::Track,
        LoopMode::Queue => MediaPlaybackAutoRepeatMode::List,
    }
}

fn loop_mode(mode: MediaPlaybackAutoRepeatMode) -> LoopMode {
    match mode {
        MediaPlaybackAutoRepeatMode::Track => LoopMode::Track,
        MediaPlaybackAutoRepeatMode::List => LoopMode::Queue,
        _ => LoopMode::Off,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orchestra::track::{Album, Artist, Song};

    fn artist(orchestra: &mut Orchestra, name: &str) -> Id {
        let id = Id::from_bytes(name);
        let name = name.to_string();
        orchestra.collection.artists.insert(id, Artist { id, name });
        id
    }

    #[test]
    fn a_track_is_told_with_its_artists_and_album() {
        let mut orchestra = Orchestra::new();
        let (a, b) = (artist(&mut orchestra, "A"), artist(&mut orchestra, "B"));

        let mut album = Album::new(Id::from_bytes("album"));
        album.name = "Album".to_string();
        album.artist = Some(a);
        let mut song = Song::new(Id::from_bytes("song"), "song.flac".into());
        song.title = "Song".to_string();
        song.artists = vec![a, b];
        song.album = Some(album.id);
        song.track = 3;
        song.duration = Duration::from_secs(90);
        let id = song.id;
        orchestra.collection.albums.insert(album.id, album);
        orchestra.collection.songs.insert(id, song);

        let expected = Track {
            title: "Song".to_string(),
            artist: "A, B".to_string(),
            album: "Album".to_string(),
            album_artist: "A".to_string(),
            number: 3,
            duration: Duration::from_secs(90),
            cover: None,
        };
        assert_eq!(Track::find(id, &orchestra), Some(expected));
        assert_eq!(Track::find(Id::Unresolved, &orchestra), None);
    }

    #[test]
    fn the_position_is_told_on_a_jump_or_now_and_then() {
        let at = Instant::now();
        let s = Duration::from_secs_f32;
        let mut timeline = Timeline {
            position: s(10.0),
            at,
            playing: true,
        };
        assert!(!timeline.is_due(s(11.0), at + s(1.0)));
        assert!(timeline.is_due(s(14.0), at + s(4.0)));
        assert!(timeline.is_due(s(30.0), at + s(1.0)));
        assert!(timeline.is_due(s(2.0), at + s(1.0)));

        // A paused one stays where it is, however long.
        timeline.playing = false;
        assert!(!timeline.is_due(s(10.0), at + s(60.0)));
        assert!(timeline.is_due(s(20.0), at + s(1.0)));
    }

    #[test]
    fn a_repeat_mode_comes_back_the_same() {
        for mode in [LoopMode::Off, LoopMode::Track, LoopMode::Queue] {
            assert_eq!(loop_mode(repeat_mode(mode)), mode);
        }
    }
}
