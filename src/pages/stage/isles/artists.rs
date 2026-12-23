use std::collections::HashMap;

use mtk::ui::{BoxedViewExt, memoize::memoize};

use super::{
    Body, Library, Room, StageData,
    common::{hit, note, tallies},
    names::{Name, names},
};
use crate::{orchestra::track::Id, pages::stage::menu::Subject};

pub(super) fn meta(query: &str, data: &StageData) -> String {
    let library = data.library.get();
    if query.trim().is_empty() {
        return library.artist_count.to_string();
    }
    artist_tracks(query, &library).len().to_string()
}

/// Everyone in the library. By tracks: a cloud of names, the more tracks
/// the larger; A–Z: a list with their counts; by plays: the cloud again,
/// the more played the larger. Clicking a name opens them.
pub(super) fn body(room: Room, by: u8, query: &str, data: &StageData) -> Body {
    let params = (by, query.to_string(), room.fg, room.id);
    let data = data.clone();
    memoize(params, move |(by, query, fg, from)| {
        let library = data.library.get();
        let mut artists = artist_tracks(query, &library);
        if artists.is_empty() {
            let title = if query.is_empty() {
                "No artists"
            } else {
                "No match"
            };
            return note(title, None, *fg);
        }
        if *by == 2 {
            let listening = data.listening.get();
            let plays = tallies(
                &library,
                |s| &s.artists,
                |s| listening.plays(&s.id) as usize,
            );
            for (id, n) in &mut artists {
                *n = plays.get(id).copied().unwrap_or(0);
            }
        }
        let artists = artists.into_iter().filter_map(|(id, count)| {
            let name = library.orchestra.get_artist(&id)?.name.clone();
            let of = Subject::Artist(id);
            Some(Name { of, name, count })
        });
        names(artists.collect(), *by == 1, *fg, *from)
    })
    .boxed()
}

/// Every artist matching the search, with how many tracks of theirs the
/// library holds.
fn artist_tracks(query: &str, library: &Library) -> HashMap<Id, usize> {
    let orch = &library.orchestra;
    let q = query.trim().to_lowercase();
    let mut artists = tallies(library, |s| &s.artists, |_| 1);
    artists.retain(|id, _| orch.get_artist(id).is_some_and(|a| hit(&q, &a.name)));
    artists
}
