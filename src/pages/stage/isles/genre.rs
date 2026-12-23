use mtk::ui::{BoxedViewExt, memoize::memoize};

use super::{
    Body, Room, StageData,
    common::{artists_of, genre_albums, genre_songs, glyph, note},
    overview::{Overview, overview},
};
use crate::{icons, orchestra::track::Id};

pub(super) fn meta(id: Id, data: &StageData) -> String {
    let library = data.library.get();
    library
        .orchestra
        .get_genre(&id)
        .map_or(String::new(), |g| g.name.clone())
}

/// One genre. An album is of a genre as soon as one of its tracks is.
pub(super) fn body(id: Id, room: Room, data: &StageData) -> Body {
    let data = data.clone();
    memoize((id, room.w, room.fg, room.id), move |&(id, w, fg, from)| {
        let library = data.library.get();
        let Some(genre) = library.orchestra.get_genre(&id) else {
            return note("Genre not found", None, fg);
        };
        let of = Overview {
            name: &genre.name,
            badge: |_, round, fg| {
                glyph(
                    icons::TAG,
                    fg.with_alpha(200),
                    (round * 0.36).round(),
                    false,
                )
                .boxed()
            },
            songs: genre_songs(id, &library),
            albums: genre_albums(id, &library),
            aside: artists_of,
        };
        overview(of, w, fg, from, &library, &data)
    })
    .boxed()
}
