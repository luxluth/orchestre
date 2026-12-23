//! What the isles hold. Each body is laid out for the room its isle has, in
//! pixels: a small isle shows a smaller version of the same thing.

mod album;
mod albums;
mod artist;
mod artists;
mod common;
mod genre;
mod genres;
mod lyrics;
mod names;
mod now_playing;
mod overview;
mod queue;
mod tracks;
mod visualizer;

use std::{sync::Arc, time::Duration};

use mtk::{
    Color,
    ui::{BoxedView, Signal},
};

pub use self::common::{album_art, album_songs, artist_songs, genre_songs, minutes, plural};
pub use self::now_playing::volume;
use super::{IsleKind, StageMsg, StageState, layout::IsleId};
use crate::{
    orchestra::{Orchestra, listening::Listening, lyrics::Lyrics, track::Id},
    pages::player::{NowPlaying, PlayerState, now_playing},
};

/// The library as the views list it.
pub struct Library {
    pub orchestra: Arc<Orchestra>,
    /// Every song, newest first, and every album, by name.
    pub songs: Vec<Id>,
    pub albums: Vec<Id>,
    /// How much it holds, for the top bar.
    pub totals: String,
    pub artist_count: usize,
}

/// What the stage shows besides its own state, all in signals: a view follows
/// what it reads of it, in a `scope` or a `memoize`.
#[derive(Clone)]
pub struct StageData {
    pub player: PlayerState,
    pub library: Signal<Arc<Library>>,
    pub listening: Signal<Arc<Listening>>,
    pub lyrics: Signal<Option<Arc<Lyrics>>>,
    /// The lyric line being sung, and the playback position when the lyrics
    /// last changed: a line, a word or a dot started.
    pub lyric_line: Signal<Option<usize>>,
    pub lyric_pos: Signal<Duration>,
}

impl StageData {
    pub fn now_playing(&self) -> Option<NowPlaying> {
        now_playing(&self.player, &self.library.get().orchestra)
    }
}

/// The room a body has, and the colors it is drawn in.
#[derive(Clone, Copy, PartialEq)]
pub struct Room {
    pub w: f32,
    pub h: f32,
    pub fg: Color,
    /// The isle's background, for what fades into it.
    pub bg: Color,
    /// The isle is grown over the whole stage.
    pub expanded: bool,
    /// Hidden behind an expanded or floating isle.
    pub hidden: bool,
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
        IsleKind::Genres => genres::body(room, by, &state.query, data),
        IsleKind::Queue => queue::body(room, data),
        IsleKind::Album(id) => album::body(id, room, data),
        IsleKind::Artist(id) => artist::body(id, room, data),
        IsleKind::Genre(id) => genre::body(id, room, data),
        IsleKind::Visualizer => visualizer::body(room, data),
    }
}

/// What a title shows after the isle's name: counts and lengths, or the
/// subject of a detail isle.
pub fn meta(kind: IsleKind, by: u8, state: &StageState, data: &StageData) -> String {
    let q = state.query.as_str();
    match kind {
        IsleKind::Queue => queue::meta(data),
        IsleKind::Tracks => tracks::meta(q, by, data),
        IsleKind::Albums => albums::meta(q, data),
        IsleKind::Artists => artists::meta(q, data),
        IsleKind::Genres => genres::meta(q, data),
        IsleKind::Lyrics => lyrics::meta(data),
        IsleKind::Album(id) => album::meta(id, data),
        IsleKind::Artist(id) => artist::meta(id, data),
        IsleKind::Genre(id) => genre::meta(id, data),
        _ => String::new(),
    }
}
