use std::sync::Arc;

use mtk::{
    AlignItems, Color, Edges, Overflow, Size, Style, TextStyle, TransitionProperty,
    animation::Curve,
    text_property::{Alignment, FontWeight},
    ui::{
        BoxedViewExt, EventKind, View, ViewEventExt, ViewStyleExt,
        widgets::{container, row, virtual_list_count},
    },
};

use super::{
    Body, Room, StageData,
    common::{artist_links, artists_of, cell, hit, link, links, note, scrollbar, style_text},
};
use crate::{
    fonts::Font::Iosevka,
    orchestra::track::{Id, Song},
    pages::{
        TimeFormat,
        stage::{IsleKind, StageMsg, StageState},
    },
};

const TRACK_ROW: f32 = 34.;

pub(super) fn meta(query: &str, data: &StageData) -> String {
    songs_matching(query, data).len().to_string()
}

/// Every track, one per row: title, then artist, album and length as the
/// isle gets wide enough for them. Clicking one plays the list from it.
pub(super) fn body(room: Room, by: u8, query: &str, data: &StageData) -> Body {
    let Room {
        w, fg, id: from, ..
    } = room;
    let orchestra = data.orchestra.clone();
    let mut list: Vec<&Song> = songs_matching(query, data);
    if list.is_empty() {
        return note(
            if query.is_empty() {
                "No tracks"
            } else {
                "No match"
            },
            None,
            fg,
        );
    }
    match by {
        // Newest first: when the file came into the library.
        0 => list.sort_by(|a, b| b.created_at.cmp(&a.created_at)),
        1 => list.sort_by_cached_key(|s| s.title.to_lowercase()),
        2 => list.sort_by_cached_key(|s| {
            let album = s
                .album
                .and_then(|a| orchestra.get_album(&a))
                .map_or(String::new(), |a| a.name.to_lowercase());
            (
                artists_of(s, &orchestra).to_lowercase(),
                album,
                s.disc,
                s.track,
            )
        }),
        _ => list.sort_by(|a, b| b.duration.cmp(&a.duration)),
    }
    let songs: Arc<Vec<Id>> = Arc::new(list.iter().map(|s| s.id).collect());
    let playing = data.player.song_id();
    let show_artist = w >= 330.;
    let show_album = w >= 560.;
    let column_w = ((w - 60.) / if show_album { 3.2 } else { 2.2 }).max(80.);

    virtual_list_count(songs.len(), TRACK_ROW, move |i| {
        let song = orchestra.get_song(&songs[i]);
        let title = song.map_or(String::new(), |s| s.title.clone());
        let album = song
            .and_then(|s| s.album)
            .and_then(|id| orchestra.get_album(&id))
            .map_or(String::new(), |a| a.name.clone());
        let length = song.map_or(String::new(), |s| {
            s.duration.format_into_2_digit_seconds_multiple_part()
        });
        let artist_ids = song.map(|s| s.artists.clone()).unwrap_or_default();
        let album_id = song.and_then(|s| s.album);
        let current = playing.is_some() && playing == song.map(|s| s.id);
        let dim = |a: u8| if current { fg } else { fg.with_alpha(a) };
        let songs = songs.clone();

        row((
            cell(
                &title,
                Size::Fill,
                style_text(
                    13.,
                    if current {
                        FontWeight::BOLD
                    } else {
                        FontWeight::MEDIUM
                    },
                    dim(230),
                ),
            ),
            show_artist.then(|| {
                container((links(
                    artist_links(&artist_ids, &orchestra, from),
                    style_text(12., FontWeight::NORMAL, dim(150)),
                ),))
                .style(
                    Style::new()
                        .width(Size::px(column_w))
                        .flex_shrink(0.)
                        .overflow(Overflow::Hidden),
                )
            }),
            show_album.then(|| {
                opener(
                    &album,
                    column_w,
                    style_text(12., FontWeight::NORMAL, dim(120)),
                    album_id.map(|id| StageMsg::Open {
                        kind: IsleKind::Album(id),
                        from,
                    }),
                )
            }),
            cell(
                &length,
                Size::px(40.),
                TextStyle::new()
                    .font_size(11.)
                    .font_family(Iosevka.name())
                    .alignment(Alignment::End)
                    .color(dim(120))
                    .wrap(false),
            ),
        ))
        .style(
            Style::new()
                .width(Size::Fill)
                .height(Size::px(TRACK_ROW))
                .flex_shrink(0.)
                .gap(14.)
                .padding(Edges::symmetric(8., 0.))
                .corner_radius(8.)
                .align_items(AlignItems::Center)
                .bg_color(if current {
                    fg.with_alpha(14)
                } else {
                    Color::transparent
                })
                .on_hover(move |s| s.bg_color(fg.with_alpha(10)))
                .transition(TransitionProperty::Background, 120., Curve::ease_out()),
        )
        .on_event(EventKind::Click, move |_| {
            Some(StageMsg::PlaySongs {
                songs: songs.clone(),
                start: i,
                shuffle: false,
            })
        })
    })
    .buffer(6)
    .scrollbar(scrollbar(fg))
    .style(Style::new().width(Size::Fill).height(Size::Fill))
    .boxed()
}

fn songs_matching<'a>(query: &str, data: &StageData<'a>) -> Vec<&'a Song> {
    let q = query.trim().to_lowercase();
    let orch = data.orchestra;
    data.songs
        .iter()
        .filter_map(|id| orch.get_song(id))
        .filter(|s| {
            q.is_empty()
                || hit(&q, &s.title)
                || hit(&q, &artists_of(s, orch))
                || s.album
                    .and_then(|a| orch.get_album(&a))
                    .is_some_and(|a| hit(&q, &a.name))
        })
        .collect()
}

/// Text in a fixed width that opens something when clicked.
fn opener(
    s: &str,
    width: f32,
    style: TextStyle,
    open: Option<StageMsg>,
) -> impl View<StageState, Message = StageMsg> + use<> {
    container((link(s, style, open.unwrap_or(StageMsg::Dismiss)),)).style(
        Style::new()
            .width(Size::px(width))
            .flex_shrink(0.)
            .overflow(Overflow::Hidden),
    )
}
