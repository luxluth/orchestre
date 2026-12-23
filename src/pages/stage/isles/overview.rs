//! One artist or one genre, whole: the two are shown the same way.

use std::sync::Arc;

use mtk::{
    AlignItems, Color, Edges, JustifyContent, Size, Style,
    text_property::FontWeight,
    ui::{
        BoxedViewExt, ViewStyleExt,
        keyed::{keyed, keyed_sequence},
        widgets::{column, container, row, scroll_view},
    },
};

use super::{
    Body, Library, StageData,
    common::{
        album_art, album_strip, button, heading, line, minutes, plays_text, plural, scrollbar,
        small_cover, style_text, track_row,
    },
};
use crate::{
    icons,
    orchestra::{
        Orchestra,
        listening::Listening,
        track::{Album, Id, Song},
    },
    pages::{
        TimeFormat,
        stage::{
            StageMsg,
            layout::IsleId,
            menu::{Subject, with_menu},
        },
    },
};

/// What an overview is of: an artist or a genre.
pub(super) struct Overview<'a> {
    pub name: &'a str,
    /// What the round badge beside the name holds, for one this wide.
    pub badge: fn(&str, f32, Color) -> Body,
    pub songs: Vec<&'a Song>,
    pub albums: Vec<&'a Album>,
    /// What each track says under its title.
    pub aside: fn(&Song, &Orchestra) -> String,
}

/// A badge, a name and totals, Play and Shuffle, then its albums, its most
/// played tracks, and all of them.
pub(super) fn overview(
    of: Overview,
    w: f32,
    fg: Color,
    from: IsleId,
    library: &Library,
    data: &StageData,
) -> Body {
    let playing = data.player.song_id();
    let listening = data.listening.get();
    let orch = &library.orchestra;
    let Overview {
        name,
        badge,
        songs,
        albums,
        aside,
    } = of;
    let ids: Arc<Vec<Id>> = Arc::new(songs.iter().map(|s| s.id).collect());
    let total = songs.iter().map(|s| s.duration).sum();

    let round = (w * 0.16).clamp(48., 88.);
    let badge = container((badge(name, round, fg),)).style(
        Style::new()
            .width(Size::px(round))
            .height(Size::px(round))
            .flex_shrink(0.)
            .corner_radius(round / 2.)
            .bg_color(fg.with_alpha(26))
            .align_items(AlignItems::Center)
            .justify_content(JustifyContent::Center),
    );

    let plays = listening.plays_of(songs.iter().map(|s| &s.id));
    let mut facts = vec![
        plural(albums.len(), "album"),
        plural(songs.len(), "track"),
        minutes(total),
    ];
    if plays > 0 {
        facts.push(plural(plays as usize, "play"));
    }
    let facts = facts.join(" · ");
    let head = row((
        badge,
        column((
            line(name, style_text(22., FontWeight::BOLD, fg)),
            line(
                &facts,
                style_text(11.5, FontWeight::NORMAL, fg.with_alpha(120)),
            ),
            row((
                button(
                    "Play",
                    icons::PLAY,
                    fg,
                    true,
                    StageMsg::PlaySongs {
                        songs: ids.clone(),
                        start: 0,
                        shuffle: false,
                    },
                ),
                button(
                    "Shuffle",
                    icons::SHUFFLE,
                    fg,
                    false,
                    StageMsg::PlaySongs {
                        songs: ids.clone(),
                        start: 0,
                        shuffle: true,
                    },
                ),
            ))
            .style(Style::new().gap(8.).margin(Edges::all(0.).top(6.))),
        ))
        .style(Style::new().width(Size::Fill).flex_shrink(1.).gap(3.)),
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .gap(16.)
            .align_items(AlignItems::Center),
    );

    let side = ((w - 20.) / ((w - 20.) / 110.).floor().max(1.) - 12.).clamp(70., 130.);
    let tracks = keyed_sequence(songs.iter().enumerate().map(|(i, song)| {
        let album = song.album.and_then(|a| orch.get_album(&a));
        let (path, tint) = album_art(album, orch, fg);
        keyed(
            song.id,
            with_menu(
                track_row(
                    small_cover(path, tint, 28.).boxed(),
                    &song.title,
                    Some(&aside(song, orch)),
                    None,
                    &song.duration.format_into_2_digit_seconds_multiple_part(),
                    playing == Some(song.id),
                    fg,
                    StageMsg::PlaySongs {
                        songs: ids.clone(),
                        start: i,
                        shuffle: false,
                    },
                ),
                Subject::Track(song.id),
                from,
            ),
        )
    }));

    scroll_view(
        column((
            head,
            (!albums.is_empty()).then(|| {
                column((
                    heading("Albums", fg),
                    album_strip(&albums, side, fg, from, orch),
                ))
                .style(Style::new().width(Size::Fill).gap(8.))
            }),
            most_played(&songs, aside, fg, orch, &listening, playing, from),
            column((
                heading("Tracks", fg),
                column(tracks).style(Style::new().width(Size::Fill).gap(1.)),
            ))
            .style(Style::new().width(Size::Fill).gap(6.)),
        ))
        .style(
            Style::new()
                .width(Size::Fill)
                .gap(20.)
                .padding(Edges::all(0.).right(8.).bottom(8.)),
        ),
    )
    .scrollbar(scrollbar(fg))
    .style(Style::new().width(Size::Fill).height(Size::Fill))
    .boxed()
}

/// The five most played tracks, most first; played ones only, and nothing
/// until something was.
#[allow(clippy::too_many_arguments)]
fn most_played(
    songs: &[&Song],
    aside: fn(&Song, &Orchestra) -> String,
    fg: Color,
    orch: &Orchestra,
    listening: &Listening,
    playing: Option<Id>,
    from: IsleId,
) -> Option<Body> {
    let mut top: Vec<(&Song, u32)> = songs
        .iter()
        .map(|s| (*s, listening.plays(&s.id)))
        .filter(|(_, n)| *n > 0)
        .collect();
    if top.is_empty() {
        return None;
    }
    top.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.title.cmp(&b.0.title)));
    top.truncate(5);
    let ids: Arc<Vec<Id>> = Arc::new(top.iter().map(|(s, _)| s.id).collect());
    let rows = keyed_sequence(top.iter().enumerate().map(|(i, (song, n))| {
        let album = song.album.and_then(|a| orch.get_album(&a));
        let (path, tint) = album_art(album, orch, fg);
        keyed(
            song.id,
            with_menu(
                track_row(
                    small_cover(path, tint, 28.).boxed(),
                    &song.title,
                    Some(&aside(song, orch)),
                    Some(plays_text(*n, 64., fg)),
                    &song.duration.format_into_2_digit_seconds_multiple_part(),
                    playing == Some(song.id),
                    fg,
                    StageMsg::PlaySongs {
                        songs: ids.clone(),
                        start: i,
                        shuffle: false,
                    },
                ),
                Subject::Track(song.id),
                from,
            ),
        )
    }));
    Some(
        column((
            heading("Most played", fg),
            column(rows).style(Style::new().width(Size::Fill).gap(1.)),
        ))
        .style(Style::new().width(Size::Fill).gap(6.))
        .boxed(),
    )
}
