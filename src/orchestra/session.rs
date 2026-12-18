//! The listening session, kept in the cache directory between runs: the
//! volume, the loop and shuffle modes, the queue and where it stands, and the
//! track playing with how far it got. It is the player's state, not the
//! user's settings: losing the file only loses the session.
//!
//! ```text
//! b"OSES" | version: u32 little-endian | bincode payload
//! ```

use std::{fs, io, path::PathBuf};

use bincode::{Decode, Encode};

use super::{Utils, track::Id};

const MAGIC: &[u8; 4] = b"OSES";

/// Bump when [`Session`] changes shape: an older file is then ignored.
const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Encode, Decode)]
pub struct Session {
    pub volume: f32,
    /// 0 off, 1 track, 2 queue.
    pub loop_mode: u8,
    pub shuffled: bool,
    /// The queue, in the order it was made.
    pub queue: Vec<Id>,
    /// The play order: positions in `queue`.
    pub order: Vec<u32>,
    /// Position in `order` of the current track, or of the next one when
    /// `cursor_played` is false.
    pub cursor: u32,
    pub cursor_played: bool,
    /// Tracks queued to play next, ahead of the queue.
    pub play_next: Vec<Id>,
    /// What played before, oldest first.
    pub history: Vec<Id>,
    pub current: Option<Current>,
}

#[derive(Debug, Clone, PartialEq, Encode, Decode)]
pub struct Current {
    pub song: Id,
    /// It came from the queue (at the cursor), not from "play next".
    pub from_queue: bool,
    pub elapsed_ms: u64,
}

impl Session {
    pub fn path() -> PathBuf {
        Utils::cache_dir().join("session")
    }

    pub fn load() -> Option<Session> {
        let bytes = fs::read(Self::path()).ok()?;
        let payload = bytes
            .strip_prefix(MAGIC.as_slice())?
            .strip_prefix(VERSION.to_le_bytes().as_slice())?;
        match bincode::decode_from_slice(payload, bincode::config::standard()) {
            Ok((session, _)) => Some(session),
            Err(e) => {
                log::warn!("session not usable: {e}");
                None
            }
        }
    }

    /// Written to a temporary file first: a crash mid-write keeps the last
    /// session whole.
    pub fn save(&self) -> io::Result<()> {
        let mut out = Vec::with_capacity(256);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        bincode::encode_into_std_write(self, &mut out, bincode::config::standard())
            .map_err(io::Error::other)?;
        let path = Self::path();
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, out)?;
        fs::rename(&tmp, &path)
    }

    /// The same session but for how far the track got.
    pub fn same_but_time(&self, other: &Session) -> bool {
        let strip = |s: &Session| {
            let mut s = s.clone();
            if let Some(c) = s.current.as_mut() {
                c.elapsed_ms = 0;
            }
            s
        };
        strip(self) == strip(other)
    }
}
