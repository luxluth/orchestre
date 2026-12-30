use std::time::Duration;

use mtk_platform::media::{Controls, Playback, Repeat, Session, State, Track};

use crate::orchestra::{
    Orchestra,
    audio::{LoopMode, PlayerSnapshot},
    track::Id,
};

/// Tells the system's media controls what the player does.
pub struct NowPlaying {
    session: Session,
    song: Option<Id>,
}

impl NowPlaying {
    pub fn new(session: Session) -> Self {
        session.set_state(State {
            controls: controls(false, false),
            ..Default::default()
        });
        Self {
            session,
            song: None,
        }
    }

    pub fn set_state(&mut self, snapshot: &PlayerSnapshot, orchestra: &Orchestra) {
        if self.song != snapshot.song_id {
            self.song = snapshot.song_id;
            self.set_library(orchestra);
        }
        self.session.set_state(State {
            controls: controls(self.song.is_some(), snapshot.has_next),
            playback: if snapshot.is_paused {
                Playback::Paused
            } else if snapshot.is_playing {
                Playback::Playing
            } else {
                Playback::Stopped
            },
            position: snapshot.elapsed,
            shuffle: snapshot.is_shuffled,
            repeat: snapshot.loop_mode.into(),
            volume: snapshot.volume,
            ..Default::default()
        });
    }

    /// The tracks may have other names, or the current one a name at last.
    pub fn set_library(&self, orchestra: &Orchestra) {
        self.session
            .set_track(self.song.map(|id| describe(id, orchestra)));
    }

    pub fn tick(&self, elapsed: Duration) {
        self.session.set_position(elapsed);
    }
}

/// What can be asked of the player.
fn controls(has_song: bool, has_next: bool) -> Controls {
    let mut controls =
        Controls::PLAY | Controls::PAUSE | Controls::SHUFFLE | Controls::REPEAT | Controls::VOLUME;
    // Before the first track, the previous one is its own start.
    controls.set(Controls::PREVIOUS | Controls::SEEK, has_song);
    controls.set(Controls::NEXT, has_next);
    controls
}

impl From<LoopMode> for Repeat {
    fn from(mode: LoopMode) -> Self {
        match mode {
            LoopMode::Off => Repeat::Off,
            LoopMode::Track => Repeat::Track,
            LoopMode::Queue => Repeat::Queue,
        }
    }
}

impl From<Repeat> for LoopMode {
    fn from(repeat: Repeat) -> Self {
        match repeat {
            Repeat::Off => LoopMode::Off,
            Repeat::Track => LoopMode::Track,
            Repeat::Queue => LoopMode::Queue,
        }
    }
}

/// What the library knows of a song: nothing but its id if it is not in there.
fn describe(id: Id, orchestra: &Orchestra) -> Track {
    let mut track = Track {
        id: id.digest().map(|d| format!("{d:x}")).unwrap_or_default(),
        ..Default::default()
    };
    let collection = &orchestra.collection;
    let Some(song) = collection.songs.get(&id) else {
        return track;
    };
    let artist = |id: &Id| collection.artists.get(id).map(|a| a.name.clone());

    track.title = song.title.clone();
    track.artists = song.artists.iter().filter_map(artist).collect();
    track.number = song.track;
    track.disc = song.disc;
    track.duration = song.duration;
    track.file = Some(song.file_path.clone());

    if let Some(album) = song.album.and_then(|id| collection.albums.get(&id)) {
        track.album = album.name.clone();
        track.album_artist = album.artist.as_ref().and_then(artist).unwrap_or_default();
        track.genres = album
            .genres
            .iter()
            .filter_map(|id| orchestra.get_genre(id))
            .map(|genre| genre.name.clone())
            .collect();
        track.date = album.date.map(|date| date.to_string()).unwrap_or_default();
        track.cover = album
            .cover
            .and_then(|id| collection.covers.get(&id))
            .map(|cover| cover.get_path());
    }
    track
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

        let track = describe(id, &orchestra);
        let expected = Track {
            id: track.id.clone(),
            title: "Song".to_string(),
            artists: vec!["A".to_string(), "B".to_string()],
            album: "Album".to_string(),
            album_artist: "A".to_string(),
            number: 3,
            disc: 1,
            duration: Duration::from_secs(90),
            file: Some("song.flac".into()),
            ..Default::default()
        };
        assert_eq!(track, expected);
        assert!(!track.id.is_empty());
    }

    #[test]
    fn a_song_out_of_the_library_has_its_id_alone() {
        let id = Id::from_bytes("song");
        let track = describe(id, &Orchestra::new());
        let expected = Track {
            id: track.id.clone(),
            ..Default::default()
        };
        assert_eq!(track, expected);
        assert!(!track.id.is_empty());
    }
}
