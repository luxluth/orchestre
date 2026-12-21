use std::{collections::HashMap, sync::Arc};

use mtk::{
    AlignItems, Edges, JustifyContent, Size, Style, TransitionProperty,
    animation::Curve,
    text_property::FontWeight,
    ui::{
        BoxedViewExt, EventKind, ViewEventExt, ViewStyleExt,
        keyed::{keyed, keyed_sequence},
        memoize::memoize,
        widgets::{container, row, scroll_view, spacer, text, virtual_list_count},
    },
};

use super::{
    Body, Room, StageData, color_bits,
    common::{hit, note, scrollbar, style_text, track_row},
};
use crate::{
    orchestra::{Orchestra, listening::Listening, track::Id},
    pages::stage::{IsleKind, StageMsg},
};

const ARTIST_ROW: f32 = 34.;

pub(super) fn meta(query: &str, data: &StageData) -> String {
    if query.trim().is_empty() {
        return data.artist_count.to_string();
    }
    artist_tracks(query, &data.songs, data.orchestra)
        .len()
        .to_string()
}

/// Everyone in the library. By tracks: a cloud of names, the more tracks
/// the larger; A–Z: a list with their counts; by plays: the cloud again,
/// the more played the larger. Clicking a name opens them.
pub(super) fn body(room: Room, by: u8, query: &str, data: &StageData) -> Body {
    let key = (
        data.library_rev,
        (by == 2).then_some(data.listening_rev),
        by,
        query.to_string(),
        color_bits(room.fg),
        room.id,
    );
    let orch = data.orchestra.clone();
    let song_ids = data.songs.clone();
    let listening = data.listening.clone();
    let query = query.to_string();

    memoize(key, move |_| {
        let Room { fg, id: from, .. } = room;
        let orch = orch.clone();
        let mut artists = artist_tracks(&query, &song_ids, &orch);
        if artists.is_empty() {
            return note(
                if query.is_empty() {
                    "No artists"
                } else {
                    "No match"
                },
                None,
                fg,
            );
        }
        let name = |id: &Id| {
            orch.get_artist(id)
                .map_or(String::new(), |a| a.name.clone())
        };
        // A total order: the counts come out of a fresh hash map, in a new order
        // each render, and names tying here would swap places at every tick.
        artists.sort_by_cached_key(|(id, _)| {
            let n = name(id);
            (n.to_lowercase(), n, format!("{id:?}"))
        });

        if by == 1 {
            let artists = Arc::new(artists);
            return virtual_list_count(artists.len(), ARTIST_ROW, move |i| {
                let (id, n) = artists[i];
                let artist_name = orch
                    .get_artist(&id)
                    .map_or(String::new(), |a| a.name.clone());
                container((track_row(
                    spacer().style(Style::new().width(Size::px(0.))).boxed(),
                    &artist_name,
                    None,
                    None,
                    &n.to_string(),
                    false,
                    fg,
                    StageMsg::Open {
                        kind: IsleKind::Artist(id),
                        from,
                    },
                ),))
                .style(
                    Style::new()
                        .width(Size::Fill)
                        .height(Size::px(ARTIST_ROW))
                        .flex_shrink(0.)
                        .justify_content(JustifyContent::Center),
                )
            })
            .buffer(6)
            .scrollbar(scrollbar(fg))
            .style(Style::new().width(Size::Fill).height(Size::Fill))
            .boxed();
        }

        // By plays, the cloud weighs each artist by how much their tracks
        // were played.
        if by == 2 {
            let plays = artist_plays(&song_ids, &orch, &listening);
            for (id, n) in &mut artists {
                *n = plays.get(id).copied().unwrap_or(0) as usize;
            }
        }

        // Four sizes only, by how many tracks (or plays) against the most anyone
        // has: few sizes read as tiers, and each is rasterized apart (see
        // `style_text`).
        let most = artists.iter().map(|(_, n)| *n).max().unwrap_or(1).max(1) as f32;
        let words = keyed_sequence(artists.iter().map(|(id, n)| {
            let t = (*n as f32 / most).sqrt();
            let (size, weight, alpha) = match t {
                t if t > 0.75 => (26., FontWeight::BOLD, 240),
                t if t > 0.5 => (20., FontWeight::SEMI_BOLD, 210),
                t if t > 0.3 => (16., FontWeight::MEDIUM, 180),
                _ => (13., FontWeight::NORMAL, 140),
            };
            let id = *id;
            keyed(
                id,
                text(name(&id))
                    .style(
                        Style::new()
                            .set_text_style(style_text(size, weight, fg.with_alpha(alpha)))
                            .padding(Edges::symmetric(5., 2.))
                            .corner_radius(6.)
                            .on_hover(move |s| s.bg_color(fg.with_alpha(14)))
                            .transition(TransitionProperty::Background, 120., Curve::ease_out()),
                    )
                    .on_event(EventKind::Click, move |_| {
                        Some(StageMsg::Open {
                            kind: IsleKind::Artist(id),
                            from,
                        })
                    }),
            )
        }));
        scroll_view(
            row(words).style(
                Style::new()
                    .width(Size::Fill)
                    .gap(4.)
                    .align_items(AlignItems::Center)
                    .flex_wrap(mtk::FlexWrap::Wrap)
                    .padding(Edges::all(0.).right(8.)),
            ),
        )
        .scrollbar(scrollbar(fg))
        .style(Style::new().width(Size::Fill).height(Size::Fill))
        .boxed()
    })
    .boxed()
}

/// How many times each artist's tracks were played, all together.
fn artist_plays(song_ids: &[Id], orch: &Orchestra, listening: &Listening) -> HashMap<Id, u32> {
    let mut plays: HashMap<Id, u32> = HashMap::new();
    for song in song_ids.iter().filter_map(|id| orch.get_song(id)) {
        let n = listening.plays(&song.id);
        if n > 0 {
            for a in &song.artists {
                *plays.entry(*a).or_default() += n;
            }
        }
    }
    plays
}

/// Every artist matching the search, with how many tracks of theirs the
/// library holds.
fn artist_tracks(query: &str, song_ids: &[Id], orch: &Orchestra) -> Vec<(Id, usize)> {
    let q = query.trim().to_lowercase();
    let mut counts: HashMap<Id, usize> = HashMap::new();
    for song in song_ids.iter().filter_map(|id| orch.get_song(id)) {
        for a in &song.artists {
            *counts.entry(*a).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .filter(|(id, _)| orch.get_artist(id).is_some_and(|a| hit(&q, &a.name)))
        .collect()
}
