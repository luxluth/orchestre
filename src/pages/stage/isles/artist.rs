use std::sync::Arc;

use mtk::{
    AlignItems, Color, Edges, JustifyContent, Size, Style,
    text_property::FontWeight,
    ui::{
        BoxedViewExt, ViewStyleExt,
        keyed::{keyed, keyed_sequence},
        memoize::memoize,
        widgets::{column, container, row, scroll_view, text},
    },
};

use super::{
    Body, Room, StageData,
    common::{
        album_art, album_strip, artist_albums, button, heading, line, minutes, note, plays_text,
        plural, scrollbar, small_cover, style_text, track_row,
    },
};
use crate::{
    icons,
    orchestra::{
        Orchestra,
        listening::Listening,
        track::{Id, Song},
    },
    pages::{
        TimeFormat,
        stage::{StageMsg, layout::IsleId, menu::with_menu},
    },
};

pub(super) fn meta(id: Id, data: &StageData) -> String {
    let library = data.library.get();
    library
        .orchestra
        .get_artist(&id)
        .map_or(String::new(), |a| a.name.clone())
}

/// One artist: a monogram and totals, Play and Shuffle, albums by year, and
/// every track of theirs.
pub(super) fn body(id: Id, room: Room, data: &StageData) -> Body {
    let data = data.clone();
    memoize((id, room.w, room.fg, room.id), move |&(id, w, fg, from)| {
        let playing = data.player.song_id();
        let library = data.library.get();
        let listening = data.listening.get();
        let orch = &library.orchestra;
        let Some(artist) = orch.get_artist(&id) else {
            return note("Artist not found", None, fg);
        };
        let songs: Vec<&Song> = library
            .songs
            .iter()
            .filter_map(|s| orch.get_song(s))
            .filter(|s| s.artists.contains(&id))
            .collect();
        let ids: Arc<Vec<Id>> = Arc::new(songs.iter().map(|s| s.id).collect());
        let albums = artist_albums(id, &library.albums, orch);
        let total = songs.iter().map(|s| s.duration).sum();

        let initials: String = artist
            .name
            .split_whitespace()
            .filter_map(|w| w.chars().next())
            .take(2)
            .collect::<String>()
            .to_uppercase();
        let mono = (w * 0.16).clamp(48., 88.);
        let monogram = container((
            text(&initials).style(Style::new().set_text_style(style_text(
                mono * 0.36,
                FontWeight::BOLD,
                fg.with_alpha(200),
            ))),
        ))
        .style(
            Style::new()
                .width(Size::px(mono))
                .height(Size::px(mono))
                .flex_shrink(0.)
                .corner_radius(mono / 2.)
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
            monogram,
            column((
                line(&artist.name, style_text(22., FontWeight::BOLD, fg)),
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
                        album.map(|a| a.name.as_str()),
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
                    song.id,
                    None,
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
                most_played(&songs, fg, orch, &listening, playing, from),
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
    })
    .boxed()
}

/// Their five most played tracks, most first; played ones only, and nothing
/// until something was.
fn most_played(
    songs: &[&Song],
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
                    album.map(|a| a.name.as_str()),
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
                song.id,
                None,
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
