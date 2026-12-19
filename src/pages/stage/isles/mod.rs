//! What the isles hold. Each body is laid out for the room its isle has, in
//! pixels: a small isle shows a smaller version of the same thing.

mod album;
mod albums;
mod artist;
mod artists;
mod common;
mod lyrics;
mod now_playing;
mod queue;
mod tracks;
mod visualizer;

use std::{sync::Arc, time::Duration};

use mtk::{Color, ui::BoxedView};

pub(super) use self::common::{minutes, plural};
pub use self::now_playing::volume;
use super::{IsleKind, StageMsg, StageState, layout::IsleId};
use crate::{
    orchestra::{Orchestra, config::Config, listening::Listening, lyrics::Lyrics, track::Id},
    pages::player::{NowPlaying, PlayerState, now_playing},
};

/// What the stage shows besides its own state.
pub struct StageData<'a> {
    pub orchestra: &'a Arc<Orchestra>,
    pub player: &'a PlayerState,
    pub lyrics: Option<&'a Lyrics>,
    /// The lyric line being sung, and the playback position it was synced at.
    pub lyric_line: Option<usize>,
    pub lyric_pos: Duration,
    /// Every song and every album, in the library's order.
    pub songs: Arc<Vec<Id>>,
    pub albums: Arc<Vec<Id>>,
    pub config: &'a Config,
    pub listening: &'a Listening,
    /// The file the library is reading, while it re-reads the folders.
    pub scanning: Option<&'a str>,
}

impl StageData<'_> {
    pub fn now_playing(&self) -> Option<NowPlaying> {
        now_playing(self.player, self.orchestra)
    }
}

/// The room a body has, and the colors it is drawn in.
#[derive(Clone, Copy)]
pub struct Room {
    pub w: f32,
    pub h: f32,
    pub fg: Color,
    /// The isle's background, for what fades into it.
    pub bg: Color,
    /// The isle is grown over the whole stage.
    pub expanded: bool,
    /// The isle these are for: what it opens, opens beside it.
    pub id: IsleId,
}

type Body = BoxedView<StageState, StageMsg>;

pub fn body(kind: IsleKind, by: u8, room: Room, state: &StageState, data: &StageData) -> Body {
    match kind {
        IsleKind::NowPlaying => now_playing::body(room, state, data),
        IsleKind::Lyrics => lyrics::body(room, state, data),
        IsleKind::Tracks => tracks::body(room, by, &state.query, data),
        IsleKind::Albums => albums::body(room, by, &state.query, data),
        IsleKind::Artists => artists::body(room, by, &state.query, data),
        IsleKind::Queue => queue::body(room, data),
        IsleKind::Album(id) => album::body(id, room, data),
        IsleKind::Artist(id) => artist::body(id, room, data),
        IsleKind::Visualizer => visualizer::body(room, data),
    }
}

/// What a title shows after the isle's name: counts and lengths, or the
/// subject of a detail isle.
pub fn meta(kind: IsleKind, by: u8, state: &StageState, data: &StageData) -> String {
    let q = state.query.as_str();
    let orch = data.orchestra;
    match kind {
        IsleKind::Queue => queue::meta(data),
        IsleKind::Tracks => tracks::meta(q, by, data),
        IsleKind::Albums => albums::meta(q, data),
        IsleKind::Artists => artists::meta(q, data),
        IsleKind::Lyrics => lyrics::meta(data),
        IsleKind::Album(id) => album::meta(id, orch),
        IsleKind::Artist(id) => artist::meta(id, orch),
        _ => String::new(),
    }
}
