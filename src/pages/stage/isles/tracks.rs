use std::sync::Arc;

use mtk::{
    AlignItems, Color, Edges, Overflow, Size, Style, TextStyle, TransitionProperty,
    animation::Curve,
    text_property::{Alignment, FontWeight},
    ui::{
        BoxedViewExt, EventKind, View, ViewEventExt, ViewStyleExt,
        memoize::memoize,
        widgets::{container, row, virtual_list_count},
    },
};

use super::{
    Body, Room, StageData, color_bits,
    common::{
        artist_links, artists_of, cell, glyph, hit, link, links, note, plays_text, scrollbar,
        style_text,
    },
};
use crate::{
    fonts::Font::Iosevka,
    icons,
    orchestra::{
        Orchestra,
        listening::Listening,
        track::{Id, Song},
    },
    pages::{
        TimeFormat,
        stage::{IsleKind, StageMsg, StageState},
    },
};

const TRACK_ROW: f32 = 34.;

/// The ordering that shows liked tracks only.
const LIKED: u8 = 5;

pub(super) fn meta(query: &str, by: u8, data: &StageData) -> String {
    if by != LIKED && query.trim().is_empty() {
        return data.songs.len().to_string();
    }
    songs_matching(query, by, &data.songs, data.orchestra, data.listening)
        .len()
        .to_string()
}

/// Every track, one per row: title, then artist, album and length as the
/// isle gets wide enough for them. Clicking one plays the list from it.
pub(super) fn body(room: Room, by: u8, query: &str, data: &StageData) -> Body {
    let playing = data.player.song_id();
    let key = (
        data.library_rev,
        data.listening_rev,
        by,
        query.to_string(),
        playing,
        room.w.to_bits(),
        color_bits(room.fg),
        room.id,
    );
    let orchestra = data.orchestra.clone();
    let song_ids = data.songs.clone();
    let listening = data.listening.clone();
    let query = query.to_string();

    memoize(key, move |_| {
        let Room {
            w, fg, id: from, ..
        } = room;
        let orchestra = orchestra.clone();
        let mut list: Vec<&Song> = songs_matching(&query, by, &song_ids, &orchestra, &listening);
        if list.is_empty() {
            return match (by, query.is_empty()) {
                (LIKED, true) => note(
                    "No liked tracks",
                    Some("Like one with the heart in Now playing"),
                    fg,
                ),
                (_, true) => note("No tracks", None, fg),
                _ => note("No match", None, fg),
            };
        }
        match by {
            // Newest first: when the file came into the library.
            0 => list.sort_by_key(|a| std::cmp::Reverse(a.created_at)),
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
            3 => list.sort_by_key(|a| std::cmp::Reverse(a.duration)),
            // Liked only (see `songs_matching`), newest first.
            LIKED => list.sort_by_key(|a| std::cmp::Reverse(a.created_at)),
            // Most played first; among equals, newest first.
            _ => list.sort_by(|a, b| {
                let plays = |s: &Song| listening.plays(&s.id);
                plays(b)
                    .cmp(&plays(a))
                    .then(b.created_at.cmp(&a.created_at))
            }),
        }
        let songs: Arc<Vec<Id>> = Arc::new(list.iter().map(|s| s.id).collect());
        // The plays, when shown, take their room first; the other columns come
        // as what is left allows.
        let show_plays = by == 4 || w >= 700.;
        let free = w - if show_plays { 70. } else { 0. };
        let show_artist = free >= 330.;
        let show_album = free >= 560.;
        let column_w = ((free - 60.) / if show_album { 3.2 } else { 2.2 }).max(80.);
        // Counted now: rows are drawn later, as they scroll into view.
        let plays: Arc<Vec<u32>> = Arc::new(list.iter().map(|s| listening.plays(&s.id)).collect());
        let liked: Arc<Vec<bool>> = Arc::new(list.iter().map(|s| listening.liked(&s.id)).collect());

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
            let heart = liked[i].then(|| glyph(icons::HEART, dim(150), 11., true));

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
                heart,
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
                show_plays.then(|| plays_text(plays[i], 56., dim(255))),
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
    })
    .boxed()
}

/// The tracks the search finds; liked ones only when the isle shows those.
fn songs_matching<'a>(
    query: &str,
    by: u8,
    song_ids: &[Id],
    orch: &'a Orchestra,
    listening: &Listening,
) -> Vec<&'a Song> {
    let q = query.trim().to_lowercase();
    song_ids
        .iter()
        .filter_map(|id| orch.get_song(id))
        .filter(|s| by != LIKED || listening.liked(&s.id))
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
