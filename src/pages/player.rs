use std::{path::PathBuf, sync::Arc, time::Duration};

use mtk::{
    AlignItems, BoxShadow, Color, Edges, JustifyContent, Lens, ObjectFit, Overflow, PageTransition,
    PointerEvents, PositionStrategy, Size, Style, SvgData, TextStyle, TransitionProperty,
    ViewStyleExt,
    animation::{Curve, Keyframes, Spring},
    clr,
    layout::types::{Length, LengthEdges},
    rgba, router, switch,
    text_property::{Alignment, FontWeight},
    ui::{
        EventKind, View, ViewEventExt,
        morph::morphable,
        widgets::{async_image, column, container, row, spacer, svg, text},
    },
};

use crate::{
    fonts::Font::{InterVariable, Iosevka},
    icons,
    orchestra::{Orchestra, audio::PlayerSnapshot, track::Id},
    pages::{Theme, TimeFormat},
    widgets::scrubber::scrubber,
};

#[derive(Lens, Clone, Debug, Default)]
pub struct PlayerState {
    /// Last state reported by the player thread.
    pub snapshot: Option<PlayerSnapshot>,
    /// Position in the current track, refreshed by the player's ticks.
    pub elapsed: Duration,
    pub expanded: bool,
    /// The full view's content is fading out, before it collapses.
    pub closing: bool,
    /// Position under the pointer while the timeline is dragged.
    pub scrub: Option<Duration>,
    /// Size of the window: the full view is laid out in proportion to it.
    /// The pointer is over the mini player, which shows its buttons.
    pub mini_hover: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlayerView {
    /// Nothing loaded: no player on screen.
    Hidden,
    Mini,
    Expanded,
}

impl PlayerState {
    pub fn song_id(&self) -> Option<Id> {
        self.snapshot.as_ref().and_then(|s| s.song_id)
    }

    pub fn view(&self) -> PlayerView {
        match (self.song_id(), self.expanded) {
            (None, _) => PlayerView::Hidden,
            (Some(_), false) => PlayerView::Mini,
            (Some(_), true) => PlayerView::Expanded,
        }
    }

    pub fn is_playing(&self) -> bool {
        self.snapshot
            .as_ref()
            .is_some_and(|s| s.is_playing && !s.is_paused)
    }
}

#[derive(Clone, Debug)]
pub enum PlayerUiMsg {
    Expand,
    /// Fades the full view's content out, then collapses it ([`CLOSE_FADE`]
    /// later, with [`PlayerUiMsg::Collapsed`]).
    Collapse,
    Collapsed,
    TogglePlay,
    Next,
    Previous,
    /// The timeline is being dragged over this many seconds into the track.
    Scrub(f32),
    /// Seek to this many seconds into the track.
    Seek(f32),
    SetVolume(f32),
    ToggleShuffle,
    /// Jumps to this track of the queue.
    PlayQueued(uuid::Uuid, crate::orchestra::audio::QueueKind),
    /// Off, then the track alone, then the whole queue.
    CycleLoop,
    MiniHover(bool),
}

/// What the views show about the current track.
pub struct NowPlaying {
    pub album_id: Option<Id>,
    pub artist_ids: Vec<Id>,
    pub title: String,
    pub artists: String,
    pub album: Option<String>,
    /// Bitrate and format, as `320 kbps · MP3`.
    pub format: String,
    pub cover: PathBuf,
    /// The cover's dominant color, the full view's background, and the text
    /// color that reads on it (as on the album page).
    pub bg: Color,
    pub fg: Color,
    pub duration: Duration,
}

pub fn now_playing(state: &PlayerState, orchestra: &Orchestra) -> Option<NowPlaying> {
    let song = orchestra.get_song(&state.song_id()?)?;
    let album = song.album.and_then(|id| orchestra.get_album(&id));
    let cover = album
        .and_then(|a| a.cover)
        .and_then(|id| orchestra.get_cover(&id))
        .or_else(|| orchestra.get_cover(&Id::Unresolved))?;

    let artists = song
        .artists
        .iter()
        .filter_map(|id| orchestra.get_artist(id))
        .map(|a| a.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");

    let (bg, fg) = cover
        .swatches
        .first()
        .map_or((clr!(0x181818FF), clr!(white)), |s| {
            (
                s.to_color(),
                s.to_color().get_tinted_contrast_text(4.5, 0.12),
            )
        });

    let codec = song
        .file_path
        .extension()
        .map(|e| e.to_string_lossy().to_uppercase())
        .unwrap_or_default();
    let format = match (song.bitrate, codec.is_empty()) {
        (0, _) => codec,
        (kbps, true) => format!("{kbps} kbps"),
        (kbps, false) => format!("{kbps} kbps · {codec}"),
    };

    Some(NowPlaying {
        album_id: song.album,
        artist_ids: song.artists.clone(),
        title: song.title.clone(),
        artists,
        album: album.map(|a| a.name.clone()),
        format,
        cover: cover.get_path(),
        bg,
        fg,
        duration: song.duration,
    })
}

pub fn progress(state: &PlayerState, np: &NowPlaying) -> f32 {
    if np.duration.is_zero() {
        0.0
    } else {
        (state.elapsed.as_secs_f32() / np.duration.as_secs_f32()).clamp(0.0, 1.0)
    }
}

/// An icon drawn filled, as elsewhere in the app. Open strokes marked
/// `class="line"` (the skip icons' bars, the volume icon's waves) stay
/// outlined, since filling them would erase them.
fn icon(
    data: &str,
    color: Color,
    size: Length,
) -> impl View<PlayerState, Message = PlayerUiMsg> + use<> {
    svg(SvgData::from_str(data).unwrap())
        .color(color)
        .fill(color)
        .stroke_width(0.)
        .custom_css(".line { fill: none; stroke: currentColor; stroke-width: 3px; }")
        .fit(ObjectFit::Contain)
        .style(
            Style::new()
                .width(Size::Length(size.clone()))
                .height(Size::Length(size)),
        )
}

fn button(
    view: impl View<PlayerState, Message = PlayerUiMsg>,
    msg: PlayerUiMsg,
) -> impl View<PlayerState, Message = PlayerUiMsg> {
    container((view,))
        .style(
            Style::new()
                .opacity(0.85)
                .on_hover(|s| s.opacity(1.))
                .on_active(|s| s.scale(0.9))
                .transition(TransitionProperty::Opacity, 150., Curve::ease_in_out())
                .transition(TransitionProperty::Transform, 120., Curve::ease_out()),
        )
        .on_event(EventKind::Click, move |_| Some(msg.clone()))
}

/// The flights' motion, which the morphables take from the router: a lively
/// spring (damping ratio 0.7). mtk stretches a spring to settle exactly at the
/// end of the transition, so this one reaches its target at 30 % of it,
/// overshoots by 4.5 % and springs back by 70 %: quick to arrive, with a bit
/// of give, and no slow creep at the end.
pub const FLIGHT: Spring = Spring::new(1.0, 100.0, 14.0);

/// How long the router's transition lasts: flights arrive at about 200 ms
/// and are settled by about 450 ms.
const TRANSITION_MS: f32 = 650.;
/// When the content that does not fly starts fading in: as the transition
/// ends. Until then the flying surface, drawn above the whole view, covers
/// it, so an earlier fade would play out of sight and the content would pop
/// in when the surface goes.
const LANDED_MS: f64 = TRANSITION_MS as f64;
const REVEAL_MS: f64 = 220.;

/// How long the full view's content takes to fade out before it collapses,
/// so it does not linger over the page once its background has flown away.
pub const CLOSE_FADE: Duration = Duration::from_millis(90);
/// Room to leave at the end of a scrolling page so its last line can scroll
/// clear of the mini player: the pill's height and its margin from the
/// window's edge, plus a gap.
pub const MINI_CLEARANCE: f32 = 44. + 20. + 20.;

/// Content that does not fly: it stays hidden while the flights (which pass
/// over it) are under way, then fades in, and it fades out on `closing`.
fn reveal(
    view: impl View<PlayerState, Message = PlayerUiMsg>,
    closing: bool,
    style: Style,
) -> impl View<PlayerState, Message = PlayerUiMsg> {
    // A keyframe's style stands for the node's whole style while it plays and
    // after, so each one carries the layout too.
    let entrance = Keyframes::new()
        .keyframe(0.0, style.clone().opacity(0.))
        .keyframe(
            LANDED_MS / (LANDED_MS + REVEAL_MS),
            style.clone().opacity(0.),
        )
        .keyframe(1.0, style.clone().opacity(1.))
        .duration_ms(LANDED_MS + REVEAL_MS)
        .curve(Curve::ease_out());
    container((view,))
        .style(style.opacity(if closing { 0. } else { 1. }).transition(
            TransitionProperty::Opacity,
            CLOSE_FADE.as_millis() as f64,
            Curve::ease_out(),
        ))
        .animate_keyframes(entrance)
}

/// The speaker with as many waves as the volume is loud.
pub fn volume_icon(volume: f32) -> &'static str {
    if volume <= 0.001 {
        icons::VOLUME_0
    } else if volume < 0.5 {
        icons::VOLUME_1
    } else {
        icons::VOLUME_2
    }
}

pub fn play_pause_icon(state: &PlayerState) -> &'static str {
    if state.is_playing() {
        icons::PAUSE
    } else {
        icons::PLAY
    }
}

/// The cover, shared by both views so it flies from one to the other. A view
/// gets one `.style()`: a second one would replace the first's size.
fn cover_art(
    np: &NowPlaying,
    size: Length,
    radius: Length,
    lifted: bool,
) -> impl View<PlayerState, Message = PlayerUiMsg> + use<> {
    let style = Style::new()
        .width(Size::Length(size.clone()))
        .height(Size::Length(size))
        .flex_shrink(0.)
        .corner_radius(radius)
        .bg_color(np.bg);
    let style = if lifted {
        style.box_shadow(BoxShadow::new(rgba!(0, 0, 0, 70)).offset(0., 9.).blur(20.))
    } else {
        style
    };
    morphable(
        "player-cover",
        async_image(np.cover.clone())
            .fit(ObjectFit::Cover)
            .style(style),
    )
}

fn title_text(
    title: &str,
    size: f32,
    weight: FontWeight,
    color: Color,
    alignment: Alignment,
    width: Size,
) -> impl View<PlayerState, Message = PlayerUiMsg> + use<> {
    morphable(
        "player-title",
        text(title).style(
            Style::new().width(width).set_text_style(
                TextStyle::new()
                    .font_size(size)
                    .font_weight(weight)
                    .font_family(InterVariable.name())
                    .alignment(alignment)
                    .color(color)
                    .wrap(false),
            ),
        ),
    )
}

/// A view's background, as its first child: beside the content rather than
/// around it, since a flight carries a morphable's whole subtree (a cover
/// inside a morphing surface would not fly on its own). Its flight goes under
/// the cover's and the title's.
fn surface(style: Style) -> impl View<PlayerState, Message = PlayerUiMsg> + use<> {
    morphable("player-surface", spacer().style(fill_layer(style))).morph_z(-1)
}

fn fill_layer(style: Style) -> Style {
    style
        .position(PositionStrategy::absolute().top(0.).left(0.))
        .width(Size::percent(1.))
        .height(Size::percent(1.))
}

/// The mini player: a pill in the corner with the cover and the title, the
/// song's progress filling its background. Hovering it springs open a slot
/// with play/pause and next; clicking it opens the full view.
fn mini(
    state: &PlayerState,
    np: NowPlaying,
    theme: Theme,
) -> impl View<PlayerState, Message = PlayerUiMsg> + use<> {
    const HEIGHT: u32 = 44;
    const RADIUS: f32 = HEIGHT as f32 / 2.;
    let fg = theme.fg();
    let hovered = state.mini_hover;

    // Played part of the song, as a faint wash behind the content, clipped
    // to the pill's rounded ends.
    let played = reveal(
        container((spacer().style(
            Style::new()
                .width(Size::percent(progress(state, &np)))
                .height(Size::percent(1.))
                .bg_color(theme.played_wash()),
        ),))
        .style(
            Style::new()
                .width(Size::percent(1.))
                .height(Size::percent(1.))
                .corner_radius(RADIUS)
                .overflow(Overflow::Hidden),
        ),
        false,
        fill_layer(Style::new()),
    );

    let title = container((title_text(
        &np.title,
        13.,
        FontWeight::MEDIUM,
        fg,
        Alignment::Start,
        Size::Fit,
    ),))
    .style(
        Style::new()
            .max_width(180.)
            .flex_shrink(0.)
            .overflow(Overflow::Hidden)
            .padding(Edges::all(0.).left(10.).right(14.)),
    );

    // Opens to its full width on hover; the pill, anchored to the corner,
    // grows to the left to make room.
    let controls = reveal(
        container((row((
            button(
                icon(play_pause_icon(state), fg, Length::Px(16.)),
                PlayerUiMsg::TogglePlay,
            ),
            button(
                icon(icons::SKIP_FORWARD, fg, Length::Px(16.)),
                PlayerUiMsg::Next,
            ),
        ))
        .style(
            Style::new()
                .gap(12.)
                .align_items(AlignItems::Center)
                .padding(Edges::all(0.).right(16.)),
        ),))
        .style(
            Style::new()
                .width(Size::px(if hovered { 60. } else { 0. }))
                .flex_shrink(0.)
                .overflow(Overflow::Hidden)
                .opacity(if hovered { 1. } else { 0. })
                .transition(TransitionProperty::Width, 420., Curve::spring(FLIGHT))
                .transition(TransitionProperty::Opacity, 200., Curve::ease_out()),
        ),
        false,
        Style::new(),
    );

    let pill = container((
        surface(
            Style::new()
                .corner_radius(RADIUS)
                .bg_color(theme.bg())
                .border(1., theme.border())
                .box_shadow(BoxShadow::new(rgba!(0, 0, 0, 24)).offset(0., 6.).blur(18.)),
        ),
        played,
        row((
            cover_art(
                &np,
                Length::Px((HEIGHT - 12) as f32),
                Length::Px(RADIUS - 6.),
                false,
            ),
            title,
            controls,
        ))
        .style(
            Style::new()
                .height(Size::Fill)
                .align_items(AlignItems::Center)
                .padding(Edges::all(6.).right(0.)),
        ),
    ))
    .style(
        Style::new()
            .position(PositionStrategy::absolute().right(20.).bottom(20.))
            .width(Size::Fit)
            .height(Size::px(HEIGHT as f32))
            .pointer_events(PointerEvents::Auto),
    )
    .on_event(EventKind::HoverIn, |_| Some(PlayerUiMsg::MiniHover(true)))
    .on_event(EventKind::HoverOut, |_| Some(PlayerUiMsg::MiniHover(false)))
    .on_event(EventKind::Click, |_| Some(PlayerUiMsg::Expand));

    container((pill,)).style(
        Style::new()
            .width(Size::percent(1.))
            .height(Size::percent(1.)),
    )
}

fn expanded(
    state: &PlayerState,
    np: NowPlaying,
) -> impl View<PlayerState, Message = PlayerUiMsg> + use<> {
    // The left column's width; the column ends a quarter of its width short
    // of the middle, and the cover, timeline and title sit centered on it.
    // Every length below follows it, resolved by the layout against the
    // window.
    let col: Length = (Length::Vw(0.30).min(Length::Vh(0.52)) * 1.14).into();
    let of_col = |k: f32| col.clone() * k;
    let left: Length = (Length::Vw(0.5) - of_col(1.25)).max(32.).into();
    let top: Length = (Length::Vh(0.5) - of_col(0.625)).max(24.).into();
    let radius = Length::Vh(0.02);

    // On the dominant color, like the album page; the controls over the
    // cover stay white on its dimmed art.
    let fg = np.fg;
    let white = clr!(white);
    let total = np.duration.as_secs_f32().max(1.0);
    let volume = state.snapshot.as_ref().map_or(1.0, |s| s.volume);

    let time = |d: Duration, alignment: Alignment| {
        text(&d.format_into_2_digit_seconds_multiple_part()).style(
            Style::new()
                .width(Size::px(44.))
                .flex_shrink(0.)
                .set_text_style(
                    TextStyle::new()
                        .font_size(13.)
                        .font_family(Iosevka.name())
                        .alignment(alignment)
                        .color(fg.with_alpha(180)),
                ),
        )
    };

    // Shown over the cover while the pointer is on it; the cover dims under.
    let controls = container((
        row((
            button(
                icon(icons::SKIP_BACK, white, of_col(0.09)),
                PlayerUiMsg::Previous,
            ),
            button(
                icon(play_pause_icon(state), white, of_col(0.15)),
                PlayerUiMsg::TogglePlay,
            ),
            button(
                icon(icons::SKIP_FORWARD, white, of_col(0.09)),
                PlayerUiMsg::Next,
            ),
        ))
        .style(
            Style::new()
                .gap(of_col(0.12))
                .align_items(AlignItems::Center),
        ),
        row((
            icon(volume_icon(volume), white.with_alpha(200), Length::Px(16.)),
            scrubber(volume)
                .thickness(5., 8.)
                .colors(white, white.with_alpha(60))
                .on_scrub(PlayerUiMsg::SetVolume)
                .on_seek(PlayerUiMsg::SetVolume),
        ))
        .style(
            Style::new()
                .position(
                    PositionStrategy::absolute()
                        .left(of_col(0.22))
                        .bottom(of_col(0.06)),
                )
                .width(Size::Length(of_col(0.56)))
                .gap(10.)
                .align_items(AlignItems::Center),
        ),
    ))
    .style(
        fill_layer(Style::new())
            .corner_radius(radius.clone())
            .bg_color(rgba!(0, 0, 0, 100))
            .align_items(AlignItems::Center)
            .justify_content(JustifyContent::Center)
            .opacity(0.)
            .on_hover(|s| s.opacity(1.))
            .transition(TransitionProperty::Opacity, 220., Curve::ease_in_out()),
    );

    let closing = state.closing;
    let timeline = row((
        time(state.scrub.unwrap_or(state.elapsed), Alignment::End),
        scrubber(progress(state, &np))
            .thickness(Length::Vh(0.017).max(8.), Length::Vh(0.023).max(11.))
            .colors(fg, fg.with_alpha(50))
            .on_scrub(move |at| PlayerUiMsg::Scrub(at * total))
            .on_seek(move |at| PlayerUiMsg::Seek(at * total)),
        time(np.duration, Alignment::Start),
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .gap(10.)
            .align_items(AlignItems::Center)
            .padding(LengthEdges::all(0.).top(of_col(0.045)).bottom(of_col(0.03))),
    );

    let metadata = column((
        title_text(
            &np.title,
            30.,
            FontWeight::BLACK,
            fg,
            Alignment::Center,
            Size::Fill,
        ),
        reveal(
            text(&np.artists).style(
                Style::new().width(Size::Fill).set_text_style(
                    TextStyle::new()
                        .font_size(20.)
                        .font_family(InterVariable.name())
                        .alignment(Alignment::Center)
                        .color(fg.with_alpha(180))
                        .wrap(false),
                ),
            ),
            closing,
            Style::new().width(Size::Fill),
        ),
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .gap(4.)
            .overflow(Overflow::Hidden),
    );

    let now_bar = column((
        container((cover_art(&np, col.clone(), radius, true), controls)).style(
            Style::new()
                .width(Size::Length(col.clone()))
                .height(Size::Length(col.clone())),
        ),
        reveal(timeline, closing, Style::new().width(Size::Fill)),
        metadata,
    ))
    .style(
        Style::new()
            .position(PositionStrategy::absolute().left(left).top(top))
            .width(Size::Length(col.clone())),
    );

    // Reserved for lyrics, the queue, the visualizer and the up-next notice.
    let stage = spacer().style(
        Style::new()
            .position(
                PositionStrategy::absolute()
                    .left(Length::Vw(0.5) + of_col(0.25))
                    .top(0.),
            )
            .width(Size::Length(
                (Length::Vw(0.5) - of_col(0.25)).max(0.).into(),
            ))
            .height(Size::percent(1.)),
    );

    let collapse = button(
        svg(SvgData::from_str(icons::CHEVRON_DOWN).unwrap())
            .color(fg)
            .stroke_width(2.5)
            .fit(ObjectFit::Contain)
            .style(Style::new().width(Size::px(28.)).height(Size::px(28.))),
        PlayerUiMsg::Collapse,
    );
    let collapse = reveal(
        collapse,
        closing,
        Style::new().position(PositionStrategy::absolute().top(20.).left(24.)),
    );

    container((
        surface(Style::new().bg_color(np.bg)),
        now_bar,
        stage,
        collapse,
    ))
    .style(
        Style::new()
            .width(Size::percent(1.))
            .height(Size::percent(1.))
            .pointer_events(PointerEvents::Auto),
    )
}

/// The player layer: a full-window, pointer-transparent container to stack
/// above the pages. Without `mini_shown`, the mini player stays hidden: the
/// page shows the track itself.
pub fn render(
    state: &PlayerState,
    orchestra: &Arc<Orchestra>,
    theme: Theme,
    mini_shown: bool,
) -> impl View<PlayerState, Message = PlayerUiMsg> + use<> {
    let np = now_playing(state, orchestra);
    let view = match state.view() {
        _ if np.is_none() => PlayerView::Hidden,
        PlayerView::Mini if !mini_shown => PlayerView::Hidden,
        view => view,
    };

    let page = switch! {
        match (view, np) {
            (PlayerView::Mini, Some(np)) => mini(state, np, theme),
            (PlayerView::Expanded, Some(np)) => expanded(state, np),
            _ => spacer(),
        }
    };

    router(view, page)
        .transition_spec(|_, _| {
            PageTransition::fade()
                .duration_ms(TRANSITION_MS)
                .curve(Curve::spring(FLIGHT))
        })
        .style(
            Style::new()
                .position(PositionStrategy::absolute().top(0.).left(0.))
                .width(Size::percent(1.))
                .height(Size::percent(1.))
                // Above the pages: their router raises a page to z-index 1
                // while it transitions, which would otherwise pass over the
                // mini player and dim it.
                .z_index(10)
                .pointer_events(PointerEvents::None),
        )
}
