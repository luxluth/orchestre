use std::time::Duration;

use mtk::{
    AlignItems, BoxShadow, Color, Edges, JustifyContent, ObjectFit, Overflow, PositionStrategy,
    Size, Style, TextStyle, TransitionProperty,
    animation::{Curve, Keyframes},
    text_property::{Alignment, FontWeight},
    ui::{
        BoxedViewExt, EventKind, View, ViewEventExt, ViewStyleExt, derived,
        memoize::memoize,
        scope,
        widgets::{async_image, column, container, row, spacer, text},
    },
};

use super::{
    Body, Room, StageData, color_bits,
    common::{artist_links, glyph, line, link, links, note, player, style_text},
    lyrics,
};
use crate::{
    fonts::Font::Iosevka,
    icons,
    orchestra::{Orchestra, audio::LoopMode, track::Id},
    pages::{
        TimeFormat,
        player::{
            FLIGHT, NowPlaying, PlayerState, PlayerUiMsg, now_playing, play_pause_icon, progress,
            volume_icon,
        },
        stage::{IsleKind, StageMsg, StageState, layout::IsleId},
    },
    widgets::scrubber::scrubber,
};

const TIMELINE_H: f32 = 22.;
const CONTROLS_H: f32 = 40.;

/// What the isle shows, but for the position: the timeline follows that on
/// its own.
#[derive(Clone, PartialEq)]
struct NowPlayingKey {
    song: Option<Id>,
    library_rev: u64,
    accent_fixed: bool,
    playing: bool,
    shuffled: bool,
    looping: LoopMode,
    liked: bool,
    room_w: u32,
    room_h: u32,
    fg: [u32; 4],
    expanded: bool,
    beside_lyrics: bool,
    id: IsleId,
}

/// Cover, credits, timeline and controls. Beside the cover when the isle is
/// wide, under it otherwise; without it when there is no room for one.
/// Grown over the stage with lyrics to show, it is the full player: the
/// track in a column, the lyrics beside it.
pub(super) fn body(room: Room, stage: &StageState, data: &StageData) -> Body {
    let beside_lyrics = room.expanded && data.lyrics.is_some() && data.now_playing().is_some();
    let song = data.player.song_id();
    let snapshot = data.player.snapshot.as_ref();
    let liked = song.is_some_and(|song| data.listening.liked(&song));
    let key = NowPlayingKey {
        song,
        library_rev: data.library_rev,
        accent_fixed: data.player.accent_fixed,
        playing: data.player.is_playing(),
        shuffled: snapshot.is_some_and(|s| s.is_shuffled),
        looping: snapshot.map_or(LoopMode::Off, |s| s.loop_mode),
        liked,
        room_w: room.w.to_bits(),
        room_h: room.h.to_bits(),
        fg: color_bits(room.fg),
        expanded: room.expanded,
        beside_lyrics,
        id: room.id,
    };
    let state = data.player.clone();
    let orchestra = data.orchestra.clone();
    let track = memoize(key, move |_| {
        track(room, &state, &orchestra, liked, beside_lyrics)
    });
    if !beside_lyrics {
        return track.boxed();
    }

    let lyrics_room = Room {
        w: room.w - beside_width(room) - 48.,
        ..room
    };
    row((
        track,
        // Out of the memoized part: the lyrics have a key of their own.
        container((lyrics::lines(lyrics_room, stage, data),))
            .style(Style::new().width(Size::Fill).height(Size::Fill))
            .animate_keyframes(
                Keyframes::new()
                    .keyframe(
                        0.0,
                        Style::new()
                            .width(Size::Fill)
                            .height(Size::Fill)
                            .opacity(0.),
                    )
                    .keyframe(
                        1.0,
                        Style::new()
                            .width(Size::Fill)
                            .height(Size::Fill)
                            .opacity(1.),
                    )
                    .duration_ms(260.)
                    .curve(Curve::ease_out()),
            ),
    ))
    .style(Style::new().width(Size::Fill).height(Size::Fill).gap(48.))
    .boxed()
}

fn title_size(room: Room) -> f32 {
    if room.expanded {
        30.
    } else {
        (room.w / 20.).clamp(15., 20.)
    }
}

/// The height of all that goes under the cover.
fn info_height(room: Room) -> f32 {
    let title = title_size(room);
    let credits_h = title * 1.25 + title * 0.68 * 1.3 + 16. + 6.;
    credits_h + 10. + TIMELINE_H + 4. + CONTROLS_H
}

/// The width of the track's column when the lyrics are beside it.
fn beside_width(room: Room) -> f32 {
    (room.h - info_height(room) - 20.).min(room.w * 0.4).max(0.)
}

/// The isle without the lyrics, which `beside_lyrics` leaves room for.
fn track(
    room: Room,
    state: &PlayerState,
    orchestra: &Orchestra,
    liked: bool,
    beside_lyrics: bool,
) -> Body {
    let Some(np) = now_playing(state, orchestra) else {
        return note(
            "Nothing playing",
            Some("Pick something in Albums or Tracks"),
            room.fg,
        );
    };
    let Room {
        w, h, fg, expanded, ..
    } = room;
    let title = title_size(room);
    let info_h = info_height(room);

    if beside_lyrics {
        let col = beside_width(room);
        return column((
            cover(&np, col),
            column((
                credits(&np, fg, title, room.id, orchestra),
                timeline(state, np.duration, fg),
                controls(state, fg, liked, col),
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
        )
        .boxed();
    }

    // Grown, with no lyrics beside it: the cover large in the middle, the
    // track under it.
    if expanded {
        let side = (h - info_h - 28.).min(w * 0.6).clamp(0., 560.);
        return container((column((
            cover(&np, side),
            column((
                credits(&np, fg, title, room.id, orchestra),
                timeline(state, np.duration, fg),
                controls(state, fg, liked, side),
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
                credits(&np, fg, title, room.id, orchestra),
                spacer().style(Style::new().height(Size::Fill)),
                timeline(state, np.duration, fg),
                controls(state, fg, liked, w - side - 18.),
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
            credits(&np, fg, title, room.id, orchestra),
            timeline(state, np.duration, fg),
            controls(state, fg, liked, w),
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

/// The volume, for the whole app: the speaker, and a slider to drag or
/// click.
pub fn volume(
    player_state: &PlayerState,
    fg: Color,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let volume = player_state.volume.clone();
    // Derived, so that the speaker is drawn again only when its waves change.
    let icon = derived({
        let volume = volume.clone();
        move || volume_icon(volume.get())
    });
    row((
        scope(move || glyph(icon.get(), fg.with_alpha(170), 15., true)),
        container((scope(move || {
            scrubber(volume.get())
                .thickness(4., 7.)
                .colors(fg.with_alpha(200), fg.with_alpha(40))
                .on_scrub(|v| player(PlayerUiMsg::SetVolume(v)))
                .on_seek(|v| player(PlayerUiMsg::SetVolume(v)))
        }),))
        .style(Style::new().width(Size::px(84.))),
    ))
    .style(
        Style::new()
            .gap(8.)
            .flex_shrink(0.)
            .align_items(AlignItems::Center),
    )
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

/// Where the track is, to drag or click. The only part of the isle to follow
/// the position.
fn timeline(
    state: &PlayerState,
    duration: Duration,
    fg: Color,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let total = duration.as_secs_f32().max(1.0);
    let time = move |label: String, alignment: Alignment| {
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
    let elapsed = state.elapsed.clone();
    let scrub = state.scrub.clone();
    scope(move || {
        let elapsed = elapsed.get();
        let at = scrub.get().unwrap_or(elapsed);
        let left = duration.saturating_sub(at);
        row((
            time(
                at.format_into_2_digit_seconds_multiple_part(),
                Alignment::Start,
            ),
            scrubber(progress(elapsed, duration))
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
    })
}

/// The transport, centred, and the heart on the left. Where the width is
/// short, the transport closes up to leave the heart room; shorter still,
/// the heart joins the row.
fn controls(
    state: &PlayerState,
    fg: Color,
    liked: bool,
    width: f32,
) -> impl View<StageState, Message = StageMsg> + use<> {
    // The transport's icons, and the heart's room on either side of it.
    const ICONS: f32 = 16. + 18. + 26. + 18. + 16.;
    const HEART: f32 = 25. + 8.;
    let gap = ((width - 2. * HEART - ICONS) / 4.).clamp(8., 18.);
    let inline = ICONS + 4. * gap + 2. * HEART > width;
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
    .style(Style::new().gap(gap).align_items(AlignItems::Center));

    let heart = state.song_id().map(|song| {
        let style = if inline {
            Style::new()
        } else {
            Style::new().position(PositionStrategy::absolute().left(0.))
        };
        container((glyph(icons::HEART, fg, 17., liked),))
            .style(
                style
                    .padding(Edges::all(4.))
                    .opacity(if liked { 0.95 } else { 0.45 })
                    .on_hover(|s| s.opacity(1.))
                    .on_active(|s| s.scale(0.85))
                    .transition(TransitionProperty::Opacity, 150., Curve::ease_in_out())
                    .transition(TransitionProperty::Transform, 160., Curve::spring(FLIGHT)),
            )
            .on_event(EventKind::Click, move |_| Some(StageMsg::ToggleLike(song)))
    });

    let row_style = Style::new()
        .width(Size::Fill)
        .height(Size::px(CONTROLS_H))
        .flex_shrink(0.)
        .align_items(AlignItems::Center)
        .justify_content(JustifyContent::Center);
    if inline {
        row((heart, transport)).style(row_style.gap(gap)).boxed()
    } else {
        container((transport, heart)).style(row_style).boxed()
    }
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
                // Soft: light, wide and barely lifted, so the cover rests
                // on the isle rather than floating over it.
                BoxShadow::drop(mtk::rgba!(0, 0, 0, 45))
                    .offset(0., (side * 0.02).clamp(2., 8.))
                    .blur((side * 0.14).clamp(14., 56.)),
            ),
    )
}
