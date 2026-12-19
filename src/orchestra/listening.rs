//! What the listener made of the library: how many times each track was
//! played, and which tracks they like. Kept in the data directory, apart
//! from the library cache, which is thrown away and rebuilt at will; keyed
//! by song id, so a track keeps its counts as long as its file keeps its
//! path.
//!
//! ```text
//! b"OLIS" | version: u32 little-endian | bincode payload
//! ```

use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::PathBuf,
    time::Duration,
};

use bincode::{Decode, Encode};

use super::track::Id;

const MAGIC: &[u8; 4] = b"OLIS";

/// Bump when [`Listening`] changes shape. An older file is then ignored,
/// and kept aside rather than overwritten.
const VERSION: u32 = 1;

/// A play counts once this much of the track was heard, or half of it if
/// that is sooner, as scrobbles do.
const ENOUGH: Duration = Duration::from_secs(4 * 60);

/// Between two reports of the position, more than this is a seek, not
/// listening.
const MAX_STEP: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Default, PartialEq, Encode, Decode)]
pub struct Listening {
    plays: HashMap<Id, u32>,
    liked: HashSet<Id>,
}

impl Listening {
    pub fn path() -> PathBuf {
        dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("orchestre")
            .join("listening")
    }

    /// The counts on disk, or none yet. A file that cannot be read is moved
    /// aside, so the counts it may still hold are not overwritten.
    pub fn load() -> Listening {
        let path = Self::path();
        let Ok(bytes) = fs::read(&path) else {
            return Listening::default();
        };
        match Self::decode(&bytes) {
            Some(listening) => listening,
            None => {
                let aside = path.with_extension("unreadable");
                log::warn!(
                    "{} is not usable, moved to {}",
                    path.display(),
                    aside.display()
                );
                let _ = fs::rename(&path, aside);
                Listening::default()
            }
        }
    }

    /// Written to a temporary file first: a crash mid-write keeps the last
    /// counts whole.
    pub fn save(&self) -> io::Result<()> {
        let path = Self::path();
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, self.encode()?)?;
        fs::rename(&tmp, &path)
    }

    fn encode(&self) -> io::Result<Vec<u8>> {
        let mut out = Vec::with_capacity(64 + self.plays.len() * 24);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        bincode::encode_into_std_write(self, &mut out, bincode::config::standard())
            .map_err(io::Error::other)?;
        Ok(out)
    }

    fn decode(bytes: &[u8]) -> Option<Listening> {
        let payload = bytes
            .strip_prefix(MAGIC.as_slice())?
            .strip_prefix(VERSION.to_le_bytes().as_slice())?;
        bincode::decode_from_slice(payload, bincode::config::standard())
            .ok()
            .map(|(listening, _)| listening)
    }

    pub fn plays(&self, song: &Id) -> u32 {
        self.plays.get(song).copied().unwrap_or(0)
    }

    /// Plays of all these songs together: an album's, an artist's.
    pub fn plays_of<'a>(&self, songs: impl IntoIterator<Item = &'a Id>) -> u32 {
        songs.into_iter().map(|s| self.plays(s)).sum()
    }

    pub fn count_play(&mut self, song: Id) {
        *self.plays.entry(song).or_default() += 1;
    }

    pub fn liked(&self, song: &Id) -> bool {
        self.liked.contains(song)
    }

    pub fn toggle_like(&mut self, song: Id) {
        if !self.liked.remove(&song) {
            self.liked.insert(song);
        }
    }
}

/// How much of the current track was heard: only time it played through,
/// not what a seek jumped over.
#[derive(Debug, Clone, Copy)]
pub struct Heard {
    song: Id,
    heard: Duration,
    /// The position last reported.
    at: Duration,
    counted: bool,
}

impl Heard {
    /// Takes a new report of the position in `song`, playing or not.
    /// Returns the song when this report makes it a play.
    pub fn hear(
        this: &mut Option<Heard>,
        song: Id,
        at: Duration,
        playing: bool,
        length: Duration,
    ) -> Option<Id> {
        let heard = match this {
            // Back at the start after counting: heard again, from the top
            // (a track on repeat).
            Some(h) if h.song == song && !(h.counted && at < MAX_STEP && h.at > at) => h,
            _ => this.insert(Heard {
                song,
                heard: Duration::ZERO,
                at,
                counted: false,
            }),
        };
        let step = at.saturating_sub(heard.at);
        if playing && step <= MAX_STEP {
            heard.heard += step;
        }
        heard.at = at;
        let enough = ENOUGH.min(length / 2).max(Duration::from_secs(1));
        (!heard.counted && heard.heard >= enough).then(|| {
            heard.counted = true;
            song
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    /// Reports every half second from `from` to `to`, as the player does.
    fn play(h: &mut Option<Heard>, song: Id, from: u64, to: u64, length: u64) -> u32 {
        let mut plays = 0;
        for half in from * 2..=to * 2 {
            let at = Duration::from_millis(half * 500);
            plays += Heard::hear(h, song, at, true, secs(length)).is_some() as u32;
        }
        plays
    }

    #[test]
    fn half_the_track_is_a_play_once() {
        let song = Id::from_bytes("a");
        let mut h = None;
        assert_eq!(play(&mut h, song, 0, 89, 180), 0);
        assert_eq!(play(&mut h, song, 89, 180, 180), 1, "at 90 s, once");
    }

    #[test]
    fn four_minutes_of_a_long_track_are_a_play() {
        let song = Id::from_bytes("a");
        let mut h = None;
        assert_eq!(play(&mut h, song, 0, 241, 1200), 1);
    }

    #[test]
    fn seeking_ahead_is_not_listening() {
        let song = Id::from_bytes("a");
        let mut h = None;
        assert_eq!(play(&mut h, song, 0, 10, 180), 0);
        assert_eq!(play(&mut h, song, 150, 180, 180), 0, "heard 40 s of 180");
    }

    #[test]
    fn paused_time_is_not_listening() {
        let song = Id::from_bytes("a");
        let mut h = None;
        for _ in 0..1000 {
            assert!(Heard::hear(&mut h, song, secs(30), false, secs(180)).is_none());
        }
        assert_eq!(h.unwrap().heard, Duration::ZERO);
    }

    #[test]
    fn a_track_on_repeat_counts_each_time() {
        let song = Id::from_bytes("a");
        let mut h = None;
        assert_eq!(play(&mut h, song, 0, 60, 60), 1);
        assert_eq!(play(&mut h, song, 0, 60, 60), 1);
    }

    #[test]
    fn another_track_starts_over() {
        let (a, b) = (Id::from_bytes("a"), Id::from_bytes("b"));
        let mut h = None;
        assert_eq!(play(&mut h, a, 0, 80, 180), 0);
        assert_eq!(play(&mut h, b, 0, 80, 180), 0, "not a's 80 s and b's");
    }

    #[test]
    fn counts_and_likes_round_trip() {
        let (a, b) = (Id::from_bytes("a"), Id::from_bytes("b"));
        let mut l = Listening::default();
        l.count_play(a);
        l.count_play(a);
        l.toggle_like(b);
        assert_eq!(Listening::decode(&l.encode().unwrap()), Some(l.clone()));
        assert_eq!((l.plays(&a), l.plays(&b), l.plays_of([&a, &b])), (2, 0, 2));
        assert!(l.liked(&b));
        l.toggle_like(b);
        assert!(!l.liked(&b));
        assert_eq!(
            Listening::decode(b"OLIS\x02\0\0\0"),
            None,
            "another version"
        );
    }
}
