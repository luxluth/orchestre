//! What the isles hold. Each body is laid out for the room its isle has, in
//! pixels: a small isle shows a smaller version of the same thing.

use std::sync::Arc;

use mtk::{
    AlignItems, Color, Edges, JustifyContent, ObjectFit, Overflow, PositionStrategy,
    ScrollbarStyle, Size, Style, SvgData, TextStyle, TransitionProperty,
    animation::Curve,
    text_property::{Alignment, FontWeight},
    ui::{
        BoxedView, BoxedViewExt, EventKind, View, ViewEventExt, ViewStyleExt,
        keyed::{keyed, keyed_sequence},
        widgets::{
            async_image, column, container, row, scroll_view, spacer, svg, text, virtual_list_count,
        },
    },
};

use super::{IsleKind, StageMsg, StageState};
use crate::{
    fonts::Font::{InterVariable, Iosevka},
    icons,
    orchestra::{
        Orchestra,
        audio::LoopMode,
        lyrics::Lyrics,
        track::{Id, Song},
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
}

type Body = BoxedView<StageState, StageMsg>;

pub fn body(kind: IsleKind, room: Room, state: &StageState, data: &StageData) -> Body {
    match kind {
        IsleKind::NowPlaying => now_playing_body(room, state, data),
        IsleKind::Lyrics => lyrics_body(room, state, data),
        IsleKind::Tracks => tracks_body(room, data),
        IsleKind::Albums => albums_body(room, data),
        _ => note(kind.blurb(), None, room.fg),
    }
}

fn player(msg: PlayerUiMsg) -> StageMsg {
    StageMsg::Player(msg)
}

fn style_text(size: f32, weight: FontWeight, color: Color) -> TextStyle {
    TextStyle::new()
        .font_size(size)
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

fn controls(
    state: &PlayerState,
    fg: Color,
    w: f32,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let snapshot = state.snapshot.as_ref();
    let shuffled = snapshot.is_some_and(|s| s.is_shuffled);
    let looping = snapshot.map_or(LoopMode::Off, |s| s.loop_mode);
    let volume = snapshot.map_or(1.0, |s| s.volume);
    // Volume only where it fits beside the transport.
    let wide = w >= 340.;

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

    let volume = wide.then(|| {
        row((
            glyph(volume_icon(volume), fg.with_alpha(160), 15., true),
            container((scrubber(volume)
                .thickness(4., 7.)
                .colors(fg.with_alpha(200), fg.with_alpha(40))
                .on_scrub(|v| player(PlayerUiMsg::SetVolume(v)))
                .on_seek(|v| player(PlayerUiMsg::SetVolume(v))),))
            .style(Style::new().width(Size::px(80.))),
        ))
        .style(
            Style::new()
                .position(PositionStrategy::absolute().right(0.))
                .gap(8.)
                .align_items(AlignItems::Center),
        )
    });

    container((transport, volume)).style(
        Style::new()
            .width(Size::Fill)
            .height(Size::px(CONTROLS_H))
            .flex_shrink(0.)
            .align_items(AlignItems::Center)
            .justify_content(if wide {
                JustifyContent::Start
            } else {
                JustifyContent::Center
            }),
    )
}

/// Title, artists and album, and the file's format.
fn credits(
    np: &NowPlaying,
    fg: Color,
    size: f32,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let by = match &np.album {
        Some(album) if !np.artists.is_empty() => format!("{} · {album}", np.artists),
        Some(album) => album.clone(),
        None => np.artists.clone(),
    };
    column((
        line(&np.title, style_text(size, FontWeight::BOLD, fg)),
        line(
            &by,
            style_text(size * 0.68, FontWeight::NORMAL, fg.with_alpha(170)),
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

fn cover(np: &NowPlaying, side: f32) -> impl View<StageState, Message = StageMsg> + use<> {
    async_image(np.cover.clone()).fit(ObjectFit::Cover).style(
        Style::new()
            .width(Size::px(side))
            .height(Size::px(side))
            .flex_shrink(0.)
            .corner_radius((side * 0.05).clamp(6., 14.))
            .bg_color(np.bg),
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
    let Room { w, h, fg, expanded } = room;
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
                    credits(&np, fg, title),
                    timeline(state, &np, fg),
                    controls(state, fg, col),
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

    if w >= h * 1.5 && h >= 96. {
        let side = h.min(w * 0.45);
        let info_w = w - side - 18.;
        return row((
            cover(&np, side),
            column((
                credits(&np, fg, title),
                spacer().style(Style::new().height(Size::Fill)),
                timeline(state, &np, fg),
                controls(state, fg, info_w),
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
            credits(&np, fg, title),
            timeline(state, &np, fg),
            controls(state, fg, w),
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
fn tracks_body(room: Room, data: &StageData) -> Body {
    let Room { w, fg, .. } = room;
    let songs = data.songs.clone();
    if songs.is_empty() {
        return note("No tracks", None, fg);
    }
    let orchestra = data.orchestra.clone();
    let playing = data.player.song_id();
    let show_artist = w >= 330.;
    let show_album = w >= 560.;
    let column_w = ((w - 60.) / if show_album { 3.2 } else { 2.2 }).max(80.);

    virtual_list_count(songs.len(), TRACK_ROW, move |i| {
        let song = orchestra.get_song(&songs[i]);
        let title = song.map_or(String::new(), |s| s.title.clone());
        let artist = song.map_or(String::new(), |s| artists_of(s, &orchestra));
        let album = song
            .and_then(|s| s.album)
            .and_then(|id| orchestra.get_album(&id))
            .map_or(String::new(), |a| a.name.clone());
        let length = song.map_or(String::new(), |s| {
            s.duration.format_into_2_digit_seconds_multiple_part()
        });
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
                cell(
                    &artist,
                    Size::px(column_w),
                    style_text(12., FontWeight::NORMAL, dim(150)),
                )
            }),
            show_album.then(|| {
                cell(
                    &album,
                    Size::px(column_w),
                    style_text(12., FontWeight::NORMAL, dim(120)),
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
            Some(StageMsg::PlaySongs(songs.clone(), i))
        })
    })
    .buffer(6)
    .scrollbar(scrollbar(fg))
    .style(Style::new().width(Size::Fill).height(Size::Fill))
    .boxed()
}

/// Every album, as a grid of covers sized to the isle. Clicking one plays
/// it.
fn albums_body(room: Room, data: &StageData) -> Body {
    let Room { w, fg, .. } = room;
    let albums = data.albums.clone();
    if albums.is_empty() {
        return note("No albums", None, fg);
    }
    let orchestra = data.orchestra.clone();
    const GAP: f32 = 14.;
    // Room for the scrollbar on the right.
    let usable = (w - 10.).max(60.);
    let per_row = ((usable + GAP) / (140. + GAP)).floor().max(1.) as usize;
    let side = ((usable + GAP) / per_row as f32 - GAP).floor();
    let row_h = side + 44.;
    let rows = albums.len().div_ceil(per_row);

    virtual_list_count(rows, row_h, move |r| {
        let start = r * per_row;
        let end = (start + per_row).min(albums.len());
        let items = keyed_sequence(albums[start..end].iter().map(|id| {
            let album = orchestra.get_album(id);
            let name = album.map_or(String::new(), |a| a.name.clone());
            let artist = album
                .and_then(|a| a.artist)
                .and_then(|id| orchestra.get_artist(&id))
                .map_or(String::new(), |a| a.name.clone());
            let cover = album
                .and_then(|a| a.cover)
                .and_then(|id| orchestra.get_cover(&id))
                .or_else(|| orchestra.get_cover(&Id::Unresolved));
            let tint = cover
                .and_then(|c| c.swatches.first())
                .map_or(fg.with_alpha(20), |s| s.to_color());
            let path = cover.map(|c| c.get_path()).unwrap_or_default();
            let id = *id;
            keyed(
                id,
                column((
                    async_image(path).fit(ObjectFit::Cover).style(
                        Style::new()
                            .width(Size::px(side))
                            .height(Size::px(side))
                            .corner_radius(8.)
                            .bg_color(tint)
                            .on_hover(|s| s.scale(1.03))
                            .transition(TransitionProperty::Transform, 220., Curve::spring(FLIGHT)),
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
                .on_event(EventKind::Click, move |_| Some(StageMsg::PlayAlbum(id))),
            )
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
