use std::sync::Arc;

use mtk::{
    AlignItems, Color, Edges, FlexWrap, Size, Style, TextStyle,
    text_property::{Alignment, FontWeight},
    ui::{
        BoxedViewExt, ViewStyleExt,
        keyed::{keyed, keyed_sequence},
        memoize::memoize,
        widgets::{column, container, row, scroll_view, spacer},
    },
};

use super::{
    Body, Room, StageData,
    common::{
        album_art, album_songs, album_strip, artist_albums, button, cell, heading, icon_button,
        line, link, minutes, note, plural, scrollbar, small_cover, style_text, track_row,
    },
};
use crate::{
    fonts::Font::Iosevka,
    icons,
    orchestra::track::{Album, Id},
    pages::{
        TimeFormat,
        stage::{
            IsleKind, StageMsg,
            menu::{Subject, with_menu},
        },
    },
};

pub(super) fn meta(id: Id, data: &StageData) -> String {
    let library = data.library.get();
    library
        .orchestra
        .get_album(&id)
        .map_or(String::new(), |a| a.name.clone())
}

/// One album: its cover and facts, Play, Shuffle and its tags to edit, its
/// tracks, and more by its artist.
pub(super) fn body(id: Id, room: Room, data: &StageData) -> Body {
    let params = (id, room.w, room.h, room.fg, room.id);
    let data = data.clone();
    memoize(params, move |&(id, w, h, fg, from)| {
        let playing = data.player.song_id();
        let library = data.library.get();
        let listening = data.listening.get();
        let orch = &library.orchestra;
        let Some(album) = orch.get_album(&id) else {
            return note("Album not found", None, fg);
        };
        let songs = album_songs(album, orch);
        let ids: Arc<Vec<Id>> = Arc::new(songs.iter().map(|s| s.id).collect());
        let total = songs.iter().map(|s| s.duration).sum();
        let (path, tint) = album_art(Some(album), orch, fg);
        let artist = album.artist.and_then(|a| orch.get_artist(&a));

        let mut facts = Vec::new();
        if let Some(d) = album.date.filter(|d| d.year > 0) {
            facts.push(d.year.to_string());
        }
        facts.push(plural(songs.len(), "track"));
        facts.push(minutes(total));
        let plays = listening.plays_of(&album.songs);
        if plays > 0 {
            facts.push(plural(plays as usize, "play"));
        }
        // The most played track's bar is full; the others, in proportion.
        let most = songs
            .iter()
            .map(|s| listening.plays(&s.id))
            .max()
            .unwrap_or(0);

        let wide = w >= 520. && h >= 220.;
        let side = if wide {
            (h * 0.62).min(w * 0.36).min(300.)
        } else {
            (w * 0.3).clamp(56., 120.)
        };
        let title = if wide { 24. } else { 17. };

        let info = column((
            line(&album.name, style_text(title, FontWeight::BOLD, fg)),
            artist.map(|a| {
                link(
                    &a.name,
                    style_text(13., FontWeight::MEDIUM, fg.with_alpha(190)),
                    StageMsg::Open {
                        kind: IsleKind::Artist(a.id),
                        from,
                    },
                )
            }),
            line(
                &facts.join(" · "),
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
                icon_button(
                    "Edit tags",
                    icons::PENCIL,
                    fg,
                    StageMsg::EditTags(Subject::Album(id)),
                ),
            ))
            .style(
                Style::new()
                    .width(Size::Fill)
                    .gap(8.)
                    .flex_wrap(FlexWrap::Wrap)
                    .align_items(AlignItems::Center)
                    .margin(Edges::all(0.).top(8.)),
            ),
        ))
        .style(Style::new().width(Size::Fill).flex_shrink(1.).gap(4.));

        let multi_disc = album.disc_total > 1;
        let tracks = keyed_sequence(songs.iter().enumerate().map(|(i, song)| {
            let n = if multi_disc {
                format!("{}.{}", song.disc, song.track)
            } else {
                song.track.to_string()
            };
            keyed(
                song.id,
                with_menu(
                    track_row(
                        number(n, fg),
                        &song.title,
                        None,
                        (most > 0).then(|| play_bar(listening.plays(&song.id), most, fg)),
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

        let more: Vec<&Album> = album
            .artist
            .map(|a| artist_albums(a, &library.albums, orch))
            .unwrap_or_default()
            .into_iter()
            .filter(|a| a.id != id)
            .collect();
        let more = (!more.is_empty()).then(|| {
            column((
                heading(
                    &format!("More by {}", artist.map_or("", |a| a.name.as_str())),
                    fg,
                ),
                album_strip(&more, 76., fg, from, orch),
            ))
            .style(
                Style::new()
                    .width(Size::Fill)
                    .gap(8.)
                    .margin(Edges::all(0.).top(14.)),
            )
        });

        let list = column((
            column(tracks).style(Style::new().width(Size::Fill).gap(1.)),
            more,
        ))
        .style(
            Style::new()
                .width(Size::Fill)
                .padding(Edges::all(0.).right(8.).bottom(8.)),
        );

        if wide {
            row((
                column((small_cover(path, tint, side), info))
                    .style(Style::new().width(Size::px(side)).gap(14.).flex_shrink(0.)),
                scroll_view(list)
                    .scrollbar(scrollbar(fg))
                    .style(Style::new().width(Size::Fill).height(Size::Fill)),
            ))
            .style(Style::new().width(Size::Fill).height(Size::Fill).gap(24.))
            .boxed()
        } else {
            scroll_view(
                column((
                    row((small_cover(path, tint, side), info)).style(
                        Style::new()
                            .width(Size::Fill)
                            .gap(14.)
                            .align_items(AlignItems::End),
                    ),
                    list,
                ))
                .style(Style::new().width(Size::Fill).gap(14.)),
            )
            .scrollbar(scrollbar(fg))
            .style(Style::new().width(Size::Fill).height(Size::Fill))
            .boxed()
        }
    })
    .boxed()
}

/// A track's plays as a short bar, the album's most played being the
/// longest. Shown only once something on the album was played.
fn play_bar(plays: u32, most: u32, fg: Color) -> Body {
    const LONGEST: f32 = 44.;
    let len = 4. + (LONGEST - 4.) * plays as f32 / most.max(1) as f32;
    container((spacer().style(
        Style::new()
            .width(Size::px(if plays == 0 { 0. } else { len }))
            .height(Size::px(3.))
            .corner_radius(2.)
            .bg_color(fg.with_alpha(90)),
    ),))
    .style(
        Style::new()
            .width(Size::px(LONGEST))
            .flex_shrink(0.)
            .align_items(AlignItems::Center),
    )
    .boxed()
}

fn number(n: String, fg: Color) -> Body {
    cell(
        &n,
        Size::px(22.),
        TextStyle::new()
            .font_size(11.)
            .font_family(Iosevka.name())
            .alignment(Alignment::End)
            .color(fg.with_alpha(110))
            .wrap(false),
    )
    .boxed()
}
