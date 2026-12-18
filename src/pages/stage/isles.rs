//! What the isles hold. Each body is laid out for the room its isle has, in
//! pixels: a small isle shows a smaller version of the same thing.

use std::sync::Arc;

use mtk::{
    AlignItems, BoxShadow, Color, Edges, JustifyContent, ObjectFit, Overflow, ScrollbarStyle, Size,
    Style, SvgData, TextStyle, TransitionProperty,
    animation::Curve,
    text_property::{Alignment, FontWeight},
    ui::{
        BoxedView, BoxedViewExt, EventKind, View, ViewEventExt, ViewStyleExt,
        keyed::{keyed, keyed_sequence},
        widgets::{
            async_image, column, container, rich_text, row, scroll_view, spacer, svg, text,
            virtual_list_count,
        },
    },
};

use super::{IsleKind, StageMsg, StageState, layout::IsleId};
use crate::{
    fonts::Font::{InterVariable, Iosevka},
    icons,
    orchestra::{
        Orchestra,
        audio::{LoopMode, QueueKind},
        lyrics::Lyrics,
        track::{Album, Id, Song},
    },
    pages::{
        TimeFormat,
        player::{
            FLIGHT, NowPlaying, PlayerState, PlayerUiMsg, now_playing, play_pause_icon, progress,
            volume_icon,
        },
    },
    widgets::scrubber::scrubber,
};

/// What the stage shows besides its own state.
pub struct StageData<'a> {
    pub orchestra: &'a Arc<Orchestra>,
    pub player: &'a PlayerState,
    pub lyrics: Option<&'a Lyrics>,
    /// The lyric line being sung.
    pub lyric_line: Option<usize>,
    /// Every song and every album, in the library's order.
    pub songs: Arc<Vec<Id>>,
    pub albums: Arc<Vec<Id>>,
}

impl StageData<'_> {
    pub fn now_playing(&self) -> Option<NowPlaying> {
        now_playing(self.player, self.orchestra)
    }
}

/// The room a body has, and the colors it is drawn in.
#[derive(Clone, Copy)]
pub struct Room {
    pub w: f32,
    pub h: f32,
    pub fg: Color,
    /// The isle is grown over the whole stage.
    pub expanded: bool,
    /// The isle these are for: what it opens, opens beside it.
    pub id: IsleId,
}

type Body = BoxedView<StageState, StageMsg>;

pub fn body(kind: IsleKind, by: u8, room: Room, state: &StageState, data: &StageData) -> Body {
    match kind {
        IsleKind::NowPlaying => now_playing_body(room, state, data),
        IsleKind::Lyrics => lyrics_body(room, state, data),
        IsleKind::Tracks => tracks_body(room, by, &state.query, data),
        IsleKind::Albums => albums_body(room, by, &state.query, data),
        IsleKind::Artists => artists_body(room, by, &state.query, data),
        IsleKind::Queue => queue_body(room, data),
        IsleKind::Album(id) => album_body(id, room, data),
        IsleKind::Artist(id) => artist_body(id, room, data),
        _ => note(kind.blurb(), None, room.fg),
    }
}

fn player(msg: PlayerUiMsg) -> StageMsg {
    StageMsg::Player(msg)
}

/// Sizes are rounded to whole pixels: each size is rasterized apart, so
/// sizes worked out from an isle's width would redraw every glyph at each
/// step of a resize.
fn style_text(size: f32, weight: FontWeight, color: Color) -> TextStyle {
    TextStyle::new()
        .font_size(size.round())
        .font_weight(weight)
        .font_family(InterVariable.name())
        .color(color)
        .wrap(false)
}

/// One line of text, cut at the body's edge rather than wrapped.
fn line(s: &str, style: TextStyle) -> impl View<StageState, Message = StageMsg> + use<> {
    container((text(s).style(Style::new().set_text_style(style)),)).style(
        Style::new()
            .width(Size::Fill)
            .flex_shrink(0.)
            .overflow(Overflow::Hidden),
    )
}

/// A centered message, for an isle with nothing to show.
fn note(title: &str, hint: Option<&str>, fg: Color) -> Body {
    column((
        text(title).style(Style::new().set_text_style(style_text(
            13.,
            FontWeight::MEDIUM,
            fg.with_alpha(150),
        ))),
        hint.map(|h| {
            text(h).style(Style::new().set_text_style(style_text(
                12.,
                FontWeight::NORMAL,
                fg.with_alpha(90),
            )))
        }),
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .height(Size::Fill)
            .gap(4.)
            .align_items(AlignItems::Center)
            .justify_content(JustifyContent::Center),
    )
    .boxed()
}

/// An icon. Filled ones (play, pause, skip) are drawn solid, with their
/// open strokes marked `class="line"` kept outlined; the others stroked.
fn glyph(
    data: &str,
    color: Color,
    size: f32,
    filled: bool,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let icon = svg(SvgData::from_str(data).unwrap()).color(color);
    let icon = if filled {
        icon.fill(color)
            .stroke_width(0.)
            .custom_css(".line { fill: none; stroke: currentColor; stroke-width: 3px; }")
    } else {
        icon.stroke_width(2.)
    };
    icon.fit(ObjectFit::Contain)
        .style(Style::new().width(Size::px(size)).height(Size::px(size)))
}

/// A control: faint unless `on`, brighter under the pointer.
fn control(
    view: impl View<StageState, Message = StageMsg>,
    on: bool,
    msg: PlayerUiMsg,
) -> impl View<StageState, Message = StageMsg> {
    container((view,))
        .style(
            Style::new()
                .opacity(if on { 0.95 } else { 0.45 })
                .on_hover(|s| s.opacity(1.))
                .on_active(|s| s.scale(0.9))
                .transition(TransitionProperty::Opacity, 150., Curve::ease_in_out())
                .transition(TransitionProperty::Transform, 120., Curve::ease_out()),
        )
        .on_event(EventKind::Click, move |_| Some(player(msg.clone())))
}

const TIMELINE_H: f32 = 22.;
const CONTROLS_H: f32 = 40.;

fn timeline(
    state: &PlayerState,
    np: &NowPlaying,
    fg: Color,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let total = np.duration.as_secs_f32().max(1.0);
    let time = |label: String, alignment: Alignment| {
        text(&label).style(
            Style::new()
                .width(Size::px(40.))
                .flex_shrink(0.)
                .set_text_style(
                    TextStyle::new()
                        .font_size(11.)
                        .font_family(Iosevka.name())
                        .alignment(alignment)
                        .color(fg.with_alpha(150)),
                ),
        )
    };
    let at = state.scrub.unwrap_or(state.elapsed);
    let left = np.duration.saturating_sub(at);
    row((
        time(
            at.format_into_2_digit_seconds_multiple_part(),
            Alignment::Start,
        ),
        scrubber(progress(state, np))
            .thickness(5., 8.)
            .colors(fg, fg.with_alpha(40))
            .on_scrub(move |at| player(PlayerUiMsg::Scrub(at * total)))
            .on_seek(move |at| player(PlayerUiMsg::Seek(at * total))),
        // Time left rather than the length: what you glance at.
        time(
            format!("-{}", left.format_into_2_digit_seconds_multiple_part()),
            Alignment::End,
        ),
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .height(Size::px(TIMELINE_H))
            .flex_shrink(0.)
            .gap(8.)
            .align_items(AlignItems::Center),
    )
}

fn controls(state: &PlayerState, fg: Color) -> impl View<StageState, Message = StageMsg> + use<> {
    let snapshot = state.snapshot.as_ref();
    let shuffled = snapshot.is_some_and(|s| s.is_shuffled);
    let looping = snapshot.map_or(LoopMode::Off, |s| s.loop_mode);

    let transport = row((
        control(
            glyph(icons::SHUFFLE, fg, 16., false),
            shuffled,
            PlayerUiMsg::ToggleShuffle,
        ),
        control(
            glyph(icons::SKIP_BACK, fg, 18., true),
            true,
            PlayerUiMsg::Previous,
        ),
        control(
            glyph(play_pause_icon(state), fg, 26., true),
            true,
            PlayerUiMsg::TogglePlay,
        ),
        control(
            glyph(icons::SKIP_FORWARD, fg, 18., true),
            true,
            PlayerUiMsg::Next,
        ),
        control(
            glyph(
                if looping == LoopMode::Track {
                    icons::REPEAT_ONE
                } else {
                    icons::REPEAT
                },
                fg,
                16.,
                false,
            ),
            looping != LoopMode::Off,
            PlayerUiMsg::CycleLoop,
        ),
    ))
    .style(Style::new().gap(18.).align_items(AlignItems::Center));

    container((transport,)).style(
        Style::new()
            .width(Size::Fill)
            .height(Size::px(CONTROLS_H))
            .flex_shrink(0.)
            .align_items(AlignItems::Center)
            .justify_content(JustifyContent::Center),
    )
}

/// Title, artists and album, and the file's format.
fn credits(
    np: &NowPlaying,
    fg: Color,
    size: f32,
    from: IsleId,
    orch: &Orchestra,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let by = style_text(size * 0.68, FontWeight::NORMAL, fg.with_alpha(170));
    let artists = artist_links(&np.artist_ids, orch, from);
    let artist = (!artists.is_empty()).then(|| links(artists, by.clone()));
    let album = np.album.as_ref().zip(np.album_id).map(|(name, id)| {
        link(
            name,
            by.clone(),
            StageMsg::Open {
                kind: IsleKind::Album(id),
                from,
            },
        )
    });
    let dot = (artist.is_some() && album.is_some())
        .then(|| text("·").style(Style::new().set_text_style(by.clone()).flex_shrink(0.)));
    column((
        line(&np.title, style_text(size, FontWeight::BOLD, fg)),
        row((artist, dot, album)).style(
            Style::new()
                .width(Size::Fill)
                .gap(6.)
                .overflow(Overflow::Hidden),
        ),
        line(
            &np.format,
            TextStyle::new()
                .font_size(11.)
                .font_family(Iosevka.name())
                .color(fg.with_alpha(100))
                .wrap(false),
        ),
    ))
    .style(Style::new().width(Size::Fill).gap(3.).flex_shrink(0.))
}

/// The cover, lifted off the isle: a hairline edge keeps a pale cover from
/// melting into a pale isle, and a soft shadow, growing with it, sets it
/// above.
fn cover(np: &NowPlaying, side: f32) -> impl View<StageState, Message = StageMsg> + use<> {
    async_image(np.cover.clone()).fit(ObjectFit::Cover).style(
        Style::new()
            .width(Size::px(side))
            .height(Size::px(side))
            .flex_shrink(0.)
            .corner_radius((side * 0.05).clamp(6., 14.))
            .bg_color(np.bg)
            .border(1., mtk::rgba!(128, 128, 128, 56))
            .box_shadow(
                BoxShadow::drop(mtk::rgba!(0, 0, 0, 90))
                    .offset(0., (side * 0.03).clamp(3., 12.))
                    .blur((side * 0.1).clamp(10., 40.)),
            ),
    )
}

/// Cover, credits, timeline and controls. Beside the cover when the isle is
/// wide, under it otherwise; without it when there is no room for one.
/// Grown over the stage with lyrics to show, it is the full player: the
/// track in a column, the lyrics beside it.
fn now_playing_body(room: Room, stage: &StageState, data: &StageData) -> Body {
    let Some(np) = data.now_playing() else {
        return note(
            "Nothing playing",
            Some("Pick something in Albums or Tracks"),
            room.fg,
        );
    };
    let state = data.player;
    let Room {
        w, h, fg, expanded, ..
    } = room;
    let title = if expanded {
        30.
    } else {
        (w / 20.).clamp(15., 20.)
    };
    let credits_h = title * 1.25 + title * 0.68 * 1.3 + 16. + 6.;
    let info_h = credits_h + 10. + TIMELINE_H + 4. + CONTROLS_H;

    if expanded && data.lyrics.is_some() {
        let col = (h - info_h - 20.).min(w * 0.4).max(0.);
        let lyrics = Room {
            w: w - col - 48.,
            ..room
        };
        return row((
            column((
                cover(&np, col),
                column((
                    credits(&np, fg, title, room.id, data.orchestra),
                    timeline(state, &np, fg),
                    controls(state, fg),
                ))
                .style(Style::new().width(Size::Fill).gap(4.)),
            ))
            .style(
                Style::new()
                    .width(Size::px(col))
                    .height(Size::Fill)
                    .flex_shrink(0.)
                    .gap(20.)
                    .justify_content(JustifyContent::Center),
            ),
            container((lyrics_body(lyrics, stage, data),))
                .style(Style::new().width(Size::Fill).height(Size::Fill)),
        ))
        .style(Style::new().width(Size::Fill).height(Size::Fill).gap(48.))
        .boxed();
    }

    // Grown, with no lyrics beside it: the cover large in the middle, the
    // track under it.
    if expanded {
        let side = (h - info_h - 28.).min(w * 0.6).min(560.).max(0.);
        return container((column((
            cover(&np, side),
            column((
                credits(&np, fg, title, room.id, data.orchestra),
                timeline(state, &np, fg),
                controls(state, fg),
            ))
            .style(Style::new().width(Size::Fill).gap(4.)),
        ))
        .style(Style::new().width(Size::px(side)).gap(24.)),))
        .style(
            Style::new()
                .width(Size::Fill)
                .height(Size::Fill)
                .align_items(AlignItems::Center)
                .justify_content(JustifyContent::Center),
        )
        .boxed();
    }

    if w >= h * 1.5 && h >= 96. {
        let side = h.min(w * 0.45);
        return row((
            cover(&np, side),
            column((
                credits(&np, fg, title, room.id, data.orchestra),
                spacer().style(Style::new().height(Size::Fill)),
                timeline(state, &np, fg),
                controls(state, fg),
            ))
            .style(Style::new().width(Size::Fill).height(Size::Fill)),
        ))
        .style(Style::new().width(Size::Fill).height(Size::Fill).gap(18.))
        .boxed();
    }

    let side = (h - info_h - 14.).min(w);
    let art = (side >= 56.).then(|| {
        container((cover(&np, side),)).style(
            Style::new()
                .width(Size::Fill)
                .height(Size::Fill)
                .align_items(AlignItems::Center)
                .justify_content(JustifyContent::Center),
        )
    });
    column((
        art,
        column((
            credits(&np, fg, title, room.id, data.orchestra),
            timeline(state, &np, fg),
            controls(state, fg),
        ))
        .style(Style::new().width(Size::Fill).gap(4.).flex_shrink(0.)),
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .height(Size::Fill)
            .gap(14.)
            .justify_content(JustifyContent::End),
    )
    .boxed()
}

/// Space between two lyric lines.
const LYRIC_GAP: f32 = 12.;

/// Synced lyrics scroll on their own: the line being sung sits a third of
/// the way down, lit, the others fading with their distance from it. A
/// line can be clicked to go to it.
fn lyrics_body(room: Room, state: &StageState, data: &StageData) -> Body {
    let fg = room.fg;
    if data.player.song_id().is_none() {
        return note("Nothing playing", None, fg);
    }
    let Some(lyrics) = data.lyrics else {
        return note("No lyrics", Some("Put an .lrc file next to the track"), fg);
    };
    let size = if room.expanded {
        (room.w / 22.).clamp(24., 44.)
    } else {
        (room.w / 16.).clamp(16., 28.)
    };

    if !lyrics.synced {
        let lines = keyed_sequence(lyrics.lines.iter().enumerate().map(|(i, l)| {
            keyed(
                i,
                text(&l.text).style(Style::new().width(Size::Fill).set_text_style(
                    style_text(size * 0.7, FontWeight::MEDIUM, fg.with_alpha(200)).wrap(true),
                )),
            )
        }));
        return scroll_view(column(lines).style(Style::new().width(Size::Fill).gap(6.)))
            .style(Style::new().width(Size::Fill).height(Size::Fill))
            .boxed();
    }

    let song = lyrics.song;
    let current = data.lyric_line;
    let heights = state
        .lyric_heights
        .as_ref()
        .filter(|(id, _)| *id == song)
        .map(|(_, h)| h.as_slice())
        .unwrap_or(&[]);
    let above: f32 = current.map_or(0., |c| {
        (0..c)
            .map(|i| heights.get(i).copied().unwrap_or(0.) + LYRIC_GAP)
            .sum()
    });
    let shift = room.h * 0.32 - above;

    let lines = keyed_sequence(lyrics.lines.iter().enumerate().map(|(i, l)| {
        let distance = current.map_or(i + 1, |c| i.abs_diff(c));
        let past = current.is_some_and(|c| i < c);
        let opacity = match distance {
            0 => 1.,
            _ if past => 0.28,
            1 => 0.5,
            2 => 0.38,
            _ => 0.28,
        };
        let at = l.at.unwrap_or_default();
        let (s, weight) = if l.text.is_empty() {
            ("♪", size * 0.8)
        } else {
            (l.text.as_str(), size)
        };
        keyed(
            (song, i),
            text(s)
                .style(
                    Style::new()
                        .width(Size::Fill)
                        .flex_shrink(0.)
                        .set_text_style(style_text(weight, FontWeight::BOLD, fg).wrap(true))
                        .opacity(opacity)
                        .on_hover(|s| s.opacity(opacity.max(0.75)))
                        .transition(TransitionProperty::Opacity, 320., Curve::ease_out()),
                )
                .on_resize(move |_, c| Some(StageMsg::LyricHeight(song, i, c.h)))
                .on_event(EventKind::Click, move |_| {
                    Some(player(PlayerUiMsg::Seek(at.as_secs_f32())))
                }),
        )
    }));

    container((column(lines).style(
        Style::new()
            .width(Size::Fill)
            .gap(LYRIC_GAP)
            .translate(0., shift)
            .transition(TransitionProperty::Transform, 700., Curve::spring(FLIGHT)),
    ),))
    .style(
        Style::new()
            .width(Size::Fill)
            .height(Size::Fill)
            .overflow(Overflow::Hidden),
    )
    .boxed()
}

fn scrollbar(fg: Color) -> ScrollbarStyle {
    ScrollbarStyle {
        thumb_color: fg.with_alpha(90),
        track_color: Some(fg.with_alpha(16)),
        ..Default::default()
    }
}

fn artists_of(song: &Song, orchestra: &Orchestra) -> String {
    song.artists
        .iter()
        .filter_map(|id| orchestra.get_artist(id))
        .map(|a| a.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// A cell of a row, cut at its width.
fn cell(
    s: &str,
    width: Size,
    style: TextStyle,
) -> impl View<StageState, Message = StageMsg> + use<> {
    container((text(s).style(Style::new().set_text_style(style)),)).style(
        Style::new()
            .flex_shrink(if width == Size::Fill { 1. } else { 0. })
            .width(width)
            .overflow(Overflow::Hidden),
    )
}

const TRACK_ROW: f32 = 34.;

/// Every track, one per row: title, then artist, album and length as the
/// isle gets wide enough for them. Clicking one plays the list from it.
fn tracks_body(room: Room, by: u8, query: &str, data: &StageData) -> Body {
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

/// What a cell of the albums grid holds.
/// Tiles are keyed by themselves: a cover keeps its view (and its loaded
/// image) when regrouping moves it to another cell.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Tile {
    Album(Id),
    /// Starts a group: a year, or an artist (by the name of one of its
    /// albums, which the tile looks up).
    Year(i32),
    Artist(Id),
    /// Ends a row early, so that the next group starts on its own row; its
    /// place in the grid tells it from the others.
    Gap(usize),
}

/// Every album matching the search, as a grid of covers sized to the isle:
/// by name, by year and by artist (each group opened by a tile with its
/// name), or by the color of the cover. Clicking one opens it.
fn albums_body(room: Room, by: u8, query: &str, data: &StageData) -> Body {
    let Room {
        w, fg, id: from, ..
    } = room;
    let orch = data.orchestra.clone();
    let mut albums = albums_matching(query, data);
    if albums.is_empty() {
        return note(
            if query.is_empty() {
                "No albums"
            } else {
                "No match"
            },
            None,
            fg,
        );
    }
    const GAP: f32 = 14.;
    // Room for the scrollbar on the right.
    let usable = (w - 10.).max(60.);
    let per_row = ((usable + GAP) / (140. + GAP)).floor().max(1.) as usize;
    let side = ((usable + GAP) / per_row as f32 - GAP).floor();
    let row_h = side + 44.;

    let year = |a: &Album| a.date.map_or(0, |d| d.year as i32);
    let artist_name = |a: &Album| {
        a.artist
            .and_then(|id| orch.get_artist(&id))
            .map_or(String::new(), |a| a.name.to_lowercase())
    };
    match by {
        1 => albums.sort_by_cached_key(|a| (std::cmp::Reverse(year(a)), a.name.to_lowercase())),
        2 => albums.sort_by_cached_key(|a| (artist_name(a), year(a))),
        3 => albums.sort_by_cached_key(|a| {
            let (_, tint) = album_art(Some(a), &orch, fg);
            hue_key(tint)
        }),
        _ => albums.sort_by_cached_key(|a| a.name.to_lowercase()),
    }

    // Lay the tiles out, a group starting on a fresh row with its label.
    let mut tiles: Vec<Tile> = Vec::with_capacity(albums.len() + 16);
    let mut last: Option<Tile> = None;
    for a in &albums {
        let head = match by {
            1 => Some(Tile::Year(year(a))),
            2 => a.artist.map(Tile::Artist),
            _ => None,
        };
        let new_group = match (head, last) {
            (Some(Tile::Year(y)), Some(Tile::Year(l))) => y != l,
            (Some(Tile::Artist(x)), Some(Tile::Artist(l))) => x != l,
            (Some(_), _) => true,
            (None, _) => false,
        };
        if new_group {
            while tiles.len() % per_row != 0 {
                tiles.push(Tile::Gap(tiles.len()));
            }
            tiles.extend(head);
            last = head;
        }
        tiles.push(Tile::Album(a.id));
    }
    let tiles = Arc::new(tiles);
    let rows = tiles.len().div_ceil(per_row);

    virtual_list_count(rows, row_h, move |r| {
        let start = r * per_row;
        let end = (start + per_row).min(tiles.len());
        let items = keyed_sequence(tiles[start..end].iter().map(|tile| {
            let view = match *tile {
                Tile::Album(id) => {
                    let album = orch.get_album(&id);
                    let name = album.map_or(String::new(), |a| a.name.clone());
                    let artist = album
                        .and_then(|a| a.artist)
                        .and_then(|id| orch.get_artist(&id))
                        .map_or(String::new(), |a| a.name.clone());
                    let (path, tint) = album_art(album, &orch, fg);
                    column((
                        async_image(path).fit(ObjectFit::Cover).style(
                            Style::new()
                                .width(Size::px(side))
                                .height(Size::px(side))
                                .corner_radius(8.)
                                .bg_color(tint)
                                .on_hover(|s| s.scale(1.03))
                                .transition(
                                    TransitionProperty::Transform,
                                    220.,
                                    Curve::spring(FLIGHT),
                                ),
                        ),
                        cell(
                            &name,
                            Size::Fill,
                            style_text(12., FontWeight::SEMI_BOLD, fg),
                        ),
                        cell(
                            &artist,
                            Size::Fill,
                            style_text(11., FontWeight::NORMAL, fg.with_alpha(140)),
                        ),
                    ))
                    .style(Style::new().width(Size::px(side)).gap(3.))
                    .on_event(EventKind::Click, move |_| {
                        Some(StageMsg::Open {
                            kind: IsleKind::Album(id),
                            from,
                        })
                    })
                    .boxed()
                }
                Tile::Year(y) => group_tile(
                    &if y > 0 {
                        y.to_string()
                    } else {
                        "Undated".into()
                    },
                    None,
                    side,
                    fg,
                ),
                Tile::Artist(id) => {
                    let name = orch
                        .get_artist(&id)
                        .map_or(String::new(), |a| a.name.clone());
                    group_tile(
                        &name,
                        Some(StageMsg::Open {
                            kind: IsleKind::Artist(id),
                            from,
                        }),
                        side,
                        fg,
                    )
                }
                Tile::Gap(_) => spacer().style(Style::new().width(Size::px(side))).boxed(),
            };
            keyed(*tile, view)
        }));
        row(items).style(
            Style::new()
                .width(Size::Fill)
                .height(Size::px(row_h))
                .flex_shrink(0.)
                .gap(GAP),
        )
    })
    .buffer(2)
    .scrollbar(scrollbar(fg))
    .style(Style::new().width(Size::Fill).height(Size::Fill))
    .boxed()
}

/// The tile that opens a group in the albums grid: its name, large, in a
/// cover-sized square. An artist's opens the artist.
fn group_tile(name: &str, open: Option<StageMsg>, side: f32, fg: Color) -> Body {
    let size = if name.chars().count() <= 4 { 30. } else { 17. };
    let opens = open.is_some();
    let tile = container((text(name)
        .style(Style::new().set_text_style(style_text(size, FontWeight::BOLD, fg).wrap(true))),))
    .style(
        Style::new()
            .width(Size::px(side))
            .height(Size::px(side))
            .flex_shrink(0.)
            .padding(Edges::all(14.))
            .corner_radius(8.)
            .bg_color(fg.with_alpha(14))
            .overflow(Overflow::Hidden)
            .justify_content(JustifyContent::End)
            .on_hover(move |s| s.bg_color(fg.with_alpha(if opens { 24 } else { 14 })))
            .transition(TransitionProperty::Background, 120., Curve::ease_out()),
    );
    match open {
        Some(msg) => tile
            .on_event(EventKind::Click, move |_| Some(msg.clone()))
            .boxed(),
        None => tile.boxed(),
    }
}

/// Orders colors along the wheel, greys last (from light to dark).
fn hue_key(c: Color) -> (u8, i32) {
    let (r, g, b) = (c.r as f32 / 255., c.g as f32 / 255., c.b as f32 / 255.);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    if d < 0.08 {
        return (1, -((max * 1000.) as i32));
    }
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.)
    } else if max == g {
        (b - r) / d + 2.
    } else {
        (r - g) / d + 4.
    };
    (0, (h * 60. * 10.) as i32)
}

/// Whether `hay` holds the search, ignoring case. An empty search matches.
fn hit(q: &str, hay: &str) -> bool {
    q.is_empty() || hay.to_lowercase().contains(q)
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

fn albums_matching<'a>(query: &str, data: &StageData<'a>) -> Vec<&'a Album> {
    let q = query.trim().to_lowercase();
    let orch = data.orchestra;
    data.albums
        .iter()
        .filter_map(|id| orch.get_album(id))
        .filter(|a| {
            q.is_empty()
                || hit(&q, &a.name)
                || a.artist
                    .and_then(|id| orch.get_artist(&id))
                    .is_some_and(|ar| hit(&q, &ar.name))
        })
        .collect()
}

/// Every artist matching the search, with how many tracks of theirs the
/// library holds.
fn artist_tracks(query: &str, data: &StageData) -> Vec<(Id, usize)> {
    let q = query.trim().to_lowercase();
    let orch = data.orchestra;
    let mut counts: std::collections::HashMap<Id, usize> = std::collections::HashMap::new();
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

/// Everyone in the library. By tracks: a cloud of names, the more tracks
/// the larger; A–Z: a list with their counts. Clicking a name opens them.
fn artists_body(room: Room, by: u8, query: &str, data: &StageData) -> Body {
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

    // Four sizes only, by how many tracks against the most anyone has: few
    // sizes read as tiers, and each is rasterized apart (see `style_text`).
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

/// Text that opens something when clicked, underlined under the pointer.
fn link(
    s: &str,
    style: TextStyle,
    msg: StageMsg,
) -> impl View<StageState, Message = StageMsg> + use<> {
    links(vec![(s.to_string(), msg)], style)
}

/// Names put together with commas, each opening its own thing when
/// clicked, and underlined under the pointer.
fn links(
    parts: Vec<(String, StageMsg)>,
    style: TextStyle,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let mut joined = String::new();
    let mut spans = Vec::with_capacity(parts.len());
    let mut msgs = Vec::with_capacity(parts.len());
    for (i, (name, msg)) in parts.into_iter().enumerate() {
        if i > 0 {
            joined.push_str(", ");
        }
        spans.push(
            mtk::TextSpan::new(joined.len()..joined.len() + name.len())
                .hover_underline()
                .id(i),
        );
        joined.push_str(&name);
        msgs.push(msg);
    }
    container((rich_text(joined)
        .spans(spans)
        .text_style(style.wrap(false))
        .on_span_click(move |i, _| msgs.get(i).cloned()),))
    .style(Style::new().flex_shrink(1.).overflow(Overflow::Hidden))
}

/// Each artist of `ids`, as a link that opens them.
fn artist_links(ids: &[Id], orch: &Orchestra, from: IsleId) -> Vec<(String, StageMsg)> {
    ids.iter()
        .filter_map(|id| orch.get_artist(id))
        .map(|a| {
            (
                a.name.clone(),
                StageMsg::Open {
                    kind: IsleKind::Artist(a.id),
                    from,
                },
            )
        })
        .collect()
}

pub(super) fn minutes(total: std::time::Duration) -> String {
    let m = total.as_secs().div_ceil(60);
    if m >= 60 {
        format!("{} h {:02} min", m / 60, m % 60)
    } else {
        format!("{m} min")
    }
}

pub(super) fn plural(n: usize, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

/// What a title shows after the isle's name: counts and lengths, or the
/// subject of a detail isle.
pub fn meta(kind: IsleKind, state: &StageState, data: &StageData) -> String {
    let q = state.query.as_str();
    let orch = data.orchestra;
    match kind {
        IsleKind::Queue => {
            let next = up_next(data);
            if next.is_empty() {
                return String::new();
            }
            let total = next
                .iter()
                .filter_map(|(item, _)| orch.get_song(&item.song_id))
                .map(|s| s.duration)
                .sum();
            format!("{} next · {}", next.len(), minutes(total))
        }
        IsleKind::Tracks => songs_matching(q, data).len().to_string(),
        IsleKind::Albums => albums_matching(q, data).len().to_string(),
        IsleKind::Artists => artist_tracks(q, data).len().to_string(),
        IsleKind::Lyrics => match data.lyrics {
            Some(l) if l.synced => "synced".into(),
            _ => String::new(),
        },
        IsleKind::Album(id) => orch
            .get_album(&id)
            .map_or(String::new(), |a| a.name.clone()),
        IsleKind::Artist(id) => orch
            .get_artist(&id)
            .map_or(String::new(), |a| a.name.clone()),
        _ => String::new(),
    }
}

fn up_next(data: &StageData) -> Arc<Vec<(crate::orchestra::audio::QueueItem, QueueKind)>> {
    data.player
        .snapshot
        .as_ref()
        .map(|s| s.up_next.clone())
        .unwrap_or_default()
}

/// A button with a label, filled or quiet.
fn button(
    label: &str,
    icon: &str,
    fg: Color,
    filled: bool,
    msg: StageMsg,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let ink = match (filled, fg.is_light()) {
        (false, _) => fg,
        (true, true) => mtk::rgba!(16, 16, 16, 255),
        (true, false) => mtk::rgba!(250, 250, 250, 255),
    };
    row((
        glyph(icon, ink, 13., filled),
        text(label).style(Style::new().set_text_style(style_text(12., FontWeight::SEMI_BOLD, ink))),
    ))
    .style(
        Style::new()
            .gap(6.)
            .padding(Edges::symmetric(14., 7.))
            .corner_radius(99.)
            .align_items(AlignItems::Center)
            .flex_shrink(0.)
            .bg_color(if filled { fg } else { fg.with_alpha(22) })
            .on_hover(|s| s.opacity(0.85))
            .on_active(|s| s.scale(0.95))
            .transition(TransitionProperty::Opacity, 120., Curve::ease_out())
            .transition(TransitionProperty::Transform, 120., Curve::ease_out()),
    )
    .on_event(EventKind::Click, move |_| Some(msg.clone()))
}

fn small_cover(
    path: std::path::PathBuf,
    tint: Color,
    side: f32,
) -> impl View<StageState, Message = StageMsg> + use<> {
    async_image(path).fit(ObjectFit::Cover).style(
        Style::new()
            .width(Size::px(side))
            .height(Size::px(side))
            .flex_shrink(0.)
            .corner_radius((side * 0.08).clamp(4., 10.))
            .bg_color(tint),
    )
}

/// An album's cover file and its main color.
fn album_art(album: Option<&Album>, orch: &Orchestra, fg: Color) -> (std::path::PathBuf, Color) {
    let cover = album
        .and_then(|a| a.cover)
        .and_then(|id| orch.get_cover(&id))
        .or_else(|| orch.get_cover(&Id::Unresolved));
    (
        cover.map(|c| c.get_path()).unwrap_or_default(),
        cover
            .and_then(|c| c.swatches.first())
            .map_or(fg.with_alpha(20), |s| s.to_color()),
    )
}

/// One track in a list: its number (or cover), title, what is asked, length.
#[allow(clippy::too_many_arguments)]
fn track_row(
    lead: Body,
    title: &str,
    sub: Option<&str>,
    length: &str,
    current: bool,
    fg: Color,
    msg: StageMsg,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let dim = |a: u8| if current { fg } else { fg.with_alpha(a) };
    row((
        lead,
        column((
            line(
                title,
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
            sub.map(|s| line(s, style_text(11., FontWeight::NORMAL, dim(130)))),
        ))
        .style(Style::new().width(Size::Fill).flex_shrink(1.).gap(1.)),
        cell(
            length,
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
            .flex_shrink(0.)
            .gap(12.)
            .padding(Edges::symmetric(8., 5.))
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
    .on_event(EventKind::Click, move |_| Some(msg.clone()))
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

fn heading(s: &str, fg: Color) -> impl View<StageState, Message = StageMsg> + use<> {
    line(
        &s.to_uppercase(),
        style_text(10.5, FontWeight::SEMI_BOLD, fg.with_alpha(120)),
    )
}

/// What plays next, in order; clicking a track jumps to it.
fn queue_body(room: Room, data: &StageData) -> Body {
    let Room { w, fg, .. } = room;
    let next = up_next(data);
    if next.is_empty() {
        return note("Nothing queued", Some("Play an album or a track"), fg);
    }
    let orch = data.orchestra.clone();
    let show_cover = w >= 260.;
    // Only the rows in view are built: a queue can hold the whole library,
    // and the isle is rebuilt at every tick of the player.
    virtual_list_count(next.len(), QUEUE_ROW, move |i| {
        let (item, kind) = next[i];
        let song = orch.get_song(&item.song_id);
        let album = song
            .and_then(|s| s.album)
            .and_then(|id| orch.get_album(&id));
        let (path, tint) = album_art(album, &orch, fg);
        let artist = song.map_or(String::new(), |s| artists_of(s, &orch));
        let lead = if show_cover {
            small_cover(path, tint, 30.).boxed()
        } else {
            spacer().style(Style::new().width(Size::px(0.))).boxed()
        };
        container((track_row(
            lead,
            song.map_or("", |s| s.title.as_str()),
            Some(&artist),
            &song.map_or(String::new(), |s| {
                s.duration.format_into_2_digit_seconds_multiple_part()
            }),
            false,
            fg,
            player(PlayerUiMsg::PlayQueued(item.queue_id, kind)),
        ),))
        .style(
            Style::new()
                .width(Size::Fill)
                .height(Size::px(QUEUE_ROW))
                .flex_shrink(0.)
                .justify_content(JustifyContent::Center),
        )
    })
    .buffer(6)
    .scrollbar(scrollbar(fg))
    .style(Style::new().width(Size::Fill).height(Size::Fill))
    .boxed()
}

const QUEUE_ROW: f32 = 48.;

/// One album: its cover and facts, Play and Shuffle, its tracks, and more
/// by its artist.
fn album_body(id: Id, room: Room, data: &StageData) -> Body {
    let Room {
        w, h, fg, id: from, ..
    } = room;
    let orch = data.orchestra;
    let Some(album) = orch.get_album(&id) else {
        return note("Album not found", None, fg);
    };
    let songs = album_songs(album, orch);
    let ids: Arc<Vec<Id>> = Arc::new(songs.iter().map(|s| s.id).collect());
    let total = songs.iter().map(|s| s.duration).sum();
    let (path, tint) = album_art(Some(album), orch, fg);
    let artist = album.artist.and_then(|a| orch.get_artist(&a));
    let playing = data.player.song_id();

    let mut facts = Vec::new();
    if let Some(d) = album.date.filter(|d| d.year > 0) {
        facts.push(d.year.to_string());
    }
    facts.push(plural(songs.len(), "track"));
    facts.push(minutes(total));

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
        ))
        .style(Style::new().gap(8.).margin(Edges::all(0.).top(8.))),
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
            track_row(
                number(n, fg),
                &song.title,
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
        )
    }));

    let more: Vec<&Album> = album
        .artist
        .map(|a| artist_albums(a, data))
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
            album_strip(&more, 76., room, data),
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
}

/// An artist's albums, oldest first.
fn artist_albums<'a>(artist: Id, data: &StageData<'a>) -> Vec<&'a Album> {
    let mut albums: Vec<&Album> = data
        .albums
        .iter()
        .filter_map(|id| data.orchestra.get_album(id))
        .filter(|a| a.artist == Some(artist))
        .collect();
    albums.sort_by_key(|a| a.date.map(|d| (d.year, d.month, d.day)));
    albums
}

/// Covers in a wrapping row; clicking one opens it.
fn album_strip(
    albums: &[&Album],
    side: f32,
    room: Room,
    data: &StageData,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let Room { fg, id: from, .. } = room;
    let items = keyed_sequence(albums.iter().map(|album| {
        let (path, tint) = album_art(Some(album), data.orchestra, fg);
        let year = album
            .date
            .filter(|d| d.year > 0)
            .map(|d| d.year.to_string());
        let id = album.id;
        keyed(
            id,
            column((
                small_cover(path, tint, side),
                cell(
                    &album.name,
                    Size::Fill,
                    style_text(11., FontWeight::SEMI_BOLD, fg),
                ),
                year.map(|y| {
                    cell(
                        &y,
                        Size::Fill,
                        style_text(10.5, FontWeight::NORMAL, fg.with_alpha(120)),
                    )
                }),
            ))
            .style(
                Style::new()
                    .width(Size::px(side))
                    .gap(2.)
                    .on_hover(|s| s.opacity(0.85))
                    .transition(TransitionProperty::Opacity, 120., Curve::ease_out()),
            )
            .on_event(EventKind::Click, move |_| {
                Some(StageMsg::Open {
                    kind: IsleKind::Album(id),
                    from,
                })
            }),
        )
    }));
    row(items).style(
        Style::new()
            .width(Size::Fill)
            .gap(12.)
            .flex_wrap(mtk::FlexWrap::Wrap),
    )
}

/// One artist: a monogram and totals, Play and Shuffle, albums by year, and
/// every track of theirs.
fn artist_body(id: Id, room: Room, data: &StageData) -> Body {
    let Room { w, fg, .. } = room;
    let orch = data.orchestra;
    let Some(artist) = orch.get_artist(&id) else {
        return note("Artist not found", None, fg);
    };
    let songs: Vec<&Song> = data
        .songs
        .iter()
        .filter_map(|s| orch.get_song(s))
        .filter(|s| s.artists.contains(&id))
        .collect();
    let ids: Arc<Vec<Id>> = Arc::new(songs.iter().map(|s| s.id).collect());
    let albums = artist_albums(id, data);
    let total = songs.iter().map(|s| s.duration).sum();
    let playing = data.player.song_id();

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

    let facts = [
        plural(albums.len(), "album"),
        plural(songs.len(), "track"),
        minutes(total),
    ]
    .join(" · ");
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
            track_row(
                small_cover(path, tint, 28.).boxed(),
                &song.title,
                album.map(|a| a.name.as_str()),
                &song.duration.format_into_2_digit_seconds_multiple_part(),
                playing == Some(song.id),
                fg,
                StageMsg::PlaySongs {
                    songs: ids.clone(),
                    start: i,
                    shuffle: false,
                },
            ),
        )
    }));

    scroll_view(
        column((
            head,
            (!albums.is_empty()).then(|| {
                column((
                    heading("Albums", fg),
                    album_strip(&albums, side, room, data),
                ))
                .style(Style::new().width(Size::Fill).gap(8.))
            }),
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

/// An album's songs in their order on the record: disc, then track.
pub fn album_songs<'a>(album: &Album, orchestra: &'a Orchestra) -> Vec<&'a Song> {
    let mut songs: Vec<&Song> = album
        .songs
        .iter()
        .filter_map(|id| orchestra.get_song(id))
        .collect();
    songs.sort_by_key(|s| (s.disc, s.track));
    songs
}

/// The volume, for the whole app: the speaker, and a slider to drag or
/// click.
pub fn volume(
    player_state: &PlayerState,
    fg: Color,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let volume = player_state.snapshot.as_ref().map_or(1.0, |s| s.volume);
    row((
        glyph(volume_icon(volume), fg.with_alpha(170), 15., true),
        container((scrubber(volume)
            .thickness(4., 7.)
            .colors(fg.with_alpha(200), fg.with_alpha(40))
            .on_scrub(|v| player(PlayerUiMsg::SetVolume(v)))
            .on_seek(|v| player(PlayerUiMsg::SetVolume(v))),))
        .style(Style::new().width(Size::px(84.))),
    ))
    .style(
        Style::new()
            .gap(8.)
            .flex_shrink(0.)
            .align_items(AlignItems::Center),
    )
}
