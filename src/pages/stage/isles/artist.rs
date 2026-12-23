use mtk::{
    Color, Style,
    text_property::FontWeight,
    ui::{BoxedViewExt, ViewStyleExt, memoize::memoize, widgets::text},
};

use super::{
    Body, Room, StageData,
    common::{artist_albums, artist_songs, note, style_text},
    overview::{Overview, overview},
};
use crate::orchestra::track::Id;

pub(super) fn meta(id: Id, data: &StageData) -> String {
    let library = data.library.get();
    library
        .orchestra
        .get_artist(&id)
        .map_or(String::new(), |a| a.name.clone())
}

/// One artist, by their monogram.
pub(super) fn body(id: Id, room: Room, data: &StageData) -> Body {
    let data = data.clone();
    memoize((id, room.w, room.fg, room.id), move |&(id, w, fg, from)| {
        let library = data.library.get();
        let orch = &library.orchestra;
        let Some(artist) = orch.get_artist(&id) else {
            return note("Artist not found", None, fg);
        };
        let of = Overview {
            name: &artist.name,
            badge: monogram,
            songs: artist_songs(id, &library),
            albums: artist_albums(id, &library.albums, orch),
            aside: |song, orch| {
                let album = song.album.and_then(|a| orch.get_album(&a));
                album.map_or(String::new(), |a| a.name.clone())
            },
        };
        overview(of, w, fg, from, &library, &data)
    })
    .boxed()
}

fn monogram(name: &str, round: f32, fg: Color) -> Body {
    let initials: String = name
        .split_whitespace()
        .filter_map(|w| w.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase();
    text(&initials)
        .style(Style::new().set_text_style(style_text(
            round * 0.36,
            FontWeight::BOLD,
            fg.with_alpha(200),
        )))
        .boxed()
}
