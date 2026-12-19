use std::collections::HashMap;

use mtk::{
    AlignItems, Edges, Size, Style, TransitionProperty,
    animation::Curve,
    text_property::FontWeight,
    ui::{
        BoxedViewExt, EventKind, ViewEventExt, ViewStyleExt,
        keyed::{keyed, keyed_sequence},
        widgets::{column, row, scroll_view, spacer, text},
    },
};

use super::{
    Body, Room, StageData,
    common::{hit, note, scrollbar, style_text, track_row},
};
use crate::{
    orchestra::track::Id,
    pages::stage::{IsleKind, StageMsg},
};

pub(super) fn meta(query: &str, data: &StageData) -> String {
    artist_tracks(query, data).len().to_string()
}

/// Everyone in the library. By tracks: a cloud of names, the more tracks
/// the larger; A–Z: a list with their counts; by plays: the cloud again,
/// the more played the larger. Clicking a name opens them.
pub(super) fn body(room: Room, by: u8, query: &str, data: &StageData) -> Body {
    let Room { fg, id: from, .. } = room;
    let orch = data.orchestra;
    let mut artists = artist_tracks(query, data);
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
        let rows = keyed_sequence(artists.iter().map(|(id, n)| {
            let id = *id;
            keyed(
                id,
                track_row(
                    spacer().style(Style::new().width(Size::px(0.))).boxed(),
                    &name(&id),
                    None,
                    None,
                    &n.to_string(),
                    false,
                    fg,
                    StageMsg::Open {
                        kind: IsleKind::Artist(id),
                        from,
                    },
                ),
            )
        }));
        return scroll_view(column(rows).style(Style::new().width(Size::Fill).gap(1.)))
            .scrollbar(scrollbar(fg))
            .style(Style::new().width(Size::Fill).height(Size::Fill))
            .boxed();
    }

    // By plays, the cloud weighs each artist by how much their tracks
    // were played.
    if by == 2 {
        let plays = artist_plays(data);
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
            text(&name(&id))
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
}

/// How many times each artist's tracks were played, all together.
fn artist_plays(data: &StageData) -> HashMap<Id, u32> {
    let orch = data.orchestra;
    let mut plays: HashMap<Id, u32> = HashMap::new();
    for song in data.songs.iter().filter_map(|id| orch.get_song(id)) {
        let n = data.listening.plays(&song.id);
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
fn artist_tracks(query: &str, data: &StageData) -> Vec<(Id, usize)> {
    let q = query.trim().to_lowercase();
    let orch = data.orchestra;
    let mut counts: HashMap<Id, usize> = HashMap::new();
    for song in data.songs.iter().filter_map(|id| orch.get_song(id)) {
        for a in &song.artists {
            *counts.entry(*a).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .filter(|(id, _)| orch.get_artist(id).is_some_and(|a| hit(&q, &a.name)))
        .collect()
}
