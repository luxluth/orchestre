use std::collections::HashMap;

use mtk::ui::{BoxedViewExt, memoize::memoize};

use super::{
    Body, Library, Room, StageData,
    common::{hit, note, tallies},
    names::{Name, names},
};
use crate::{orchestra::track::Id, pages::stage::menu::Subject};

pub(super) fn meta(query: &str, data: &StageData) -> String {
    genre_tracks(query, &data.library.get()).len().to_string()
}

/// Every genre in the library's tags, as the artists are shown: a cloud by
/// tracks or by plays, or a list.
pub(super) fn body(room: Room, by: u8, query: &str, data: &StageData) -> Body {
    let params = (by, query.to_string(), room.fg, room.id);
    let data = data.clone();
    memoize(params, move |(by, query, fg, from)| {
        let library = data.library.get();
        let mut genres = genre_tracks(query, &library);
        if genres.is_empty() {
            return if query.is_empty() {
                note(
                    "No genres",
                    Some("None of the tracks is tagged with one"),
                    *fg,
                )
            } else {
                note("No match", None, *fg)
            };
        }
        if *by == 2 {
            let listening = data.listening.get();
            let plays = tallies(&library, |s| &s.genres, |s| listening.plays(&s.id) as usize);
            for (id, n) in &mut genres {
                *n = plays.get(id).copied().unwrap_or(0);
            }
        }
        let genres = genres.into_iter().filter_map(|(id, count)| {
            let name = library.orchestra.get_genre(&id)?.name.clone();
            let of = Subject::Genre(id);
            Some(Name { of, name, count })
        });
        names(genres.collect(), *by == 1, *fg, *from)
    })
    .boxed()
}

/// Every genre matching the search, with how many tracks it has.
fn genre_tracks(query: &str, library: &Library) -> HashMap<Id, usize> {
    let orch = &library.orchestra;
    let q = query.trim().to_lowercase();
    let mut genres = tallies(library, |s| &s.genres, |_| 1);
    genres.retain(|id, _| orch.get_genre(id).is_some_and(|g| hit(&q, &g.name)));
    genres
}
