//! Shared building blocks and data helpers used across isle bodies.

use std::{collections::HashMap, path::PathBuf, time::Duration};

use mtk::{
    AlignItems, BoxShadow, Color, Edges, Ellipsis, JustifyContent, ObjectFit, ScrollbarStyle, Size,
    Style, SvgData, TextStyle, TransitionProperty,
    animation::Curve,
    text_property::{Alignment, FontWeight},
    ui::{
        BoxedViewExt, EventKind, View, ViewEventExt, ViewStyleExt,
        keyed::{keyed, keyed_sequence},
        widgets::{async_image, column, rich_text, row, svg, text},
    },
};

use super::{Body, Library};
use crate::{
    fonts::Font::{InterVariable, Iosevka},
    orchestra::{
        Orchestra,
        track::{Album, Id, Song},
    },
    pages::{
        Theme,
        player::PlayerUiMsg,
        stage::{
            IsleKind, StageMsg, StageState,
            layout::IsleId,
            menu::{Subject, with_menu},
        },
    },
};

pub(super) fn player(msg: PlayerUiMsg) -> StageMsg {
    StageMsg::Player(msg)
}

/// Sizes are rounded to whole pixels: each size is rasterized apart, so
/// sizes worked out from an isle's width would redraw every glyph at each
/// step of a resize.
pub(super) fn style_text(size: f32, weight: FontWeight, color: Color) -> TextStyle {
    TextStyle::new()
        .font_size(size.round())
        .font_weight(weight)
        .font_family(InterVariable.name())
        .color(color)
        .wrap(false)
}

/// One line of text, shortened at the body's edge rather than wrapped.
pub(super) fn line(s: &str, style: TextStyle) -> impl View<StageState, Message = StageMsg> + use<> {
    text(s).style(
        Style::new()
            .set_text_style(style.ellipsis(Ellipsis::End))
            .width(Size::Fill)
            .flex_shrink(0.),
    )
}

/// A centered message, for an isle with nothing to show.
pub(super) fn note(title: &str, hint: Option<&str>, fg: Color) -> Body {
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
pub(super) fn glyph(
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

pub(super) fn scrollbar(fg: Color) -> ScrollbarStyle {
    ScrollbarStyle {
        thumb_color: fg.with_alpha(90),
        track_color: Some(fg.with_alpha(16)),
        ..Default::default()
    }
}

/// A cell of a row, shortened to its width.
pub(super) fn cell(
    s: &str,
    width: Size,
    style: TextStyle,
) -> impl View<StageState, Message = StageMsg> + use<> {
    text(s).style(
        Style::new()
            .set_text_style(style.ellipsis(Ellipsis::End))
            .flex_shrink(if width == Size::Fill { 1. } else { 0. })
            .width(width),
    )
}

/// Text that opens something when clicked, underlined under the pointer.
pub(super) fn link(
    s: &str,
    style: TextStyle,
    msg: StageMsg,
) -> impl View<StageState, Message = StageMsg> + use<> {
    links(vec![(s.to_string(), msg)], style)
}

/// Names put together with commas, each opening its own thing when
/// clicked, and underlined under the pointer.
pub(super) fn links(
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
    rich_text(joined)
        .spans(spans)
        .text_style(style.wrap(false).ellipsis(Ellipsis::End))
        .on_span_click(move |i, _| msgs.get(i).cloned())
        .style(Style::new().flex_shrink(1.))
}

/// Each artist of `ids`, as a link that opens them.
pub(super) fn artist_links(ids: &[Id], orch: &Orchestra, from: IsleId) -> Vec<(String, StageMsg)> {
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

/// A button with a label, filled or quiet.
pub(super) fn button(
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

/// A quiet round button, as tall as [`button`]: its icon alone, and what it
/// does under the pointer.
pub(super) fn icon_button(
    hint: &str,
    icon: &str,
    fg: Color,
    msg: StageMsg,
) -> impl View<StageState, Message = StageMsg> + use<> {
    row((glyph(icon, fg, 13., false),))
        .style(
            Style::new()
                .width(Size::px(29.))
                .height(Size::px(29.))
                .corner_radius(99.)
                .align_items(AlignItems::Center)
                .justify_content(JustifyContent::Center)
                .flex_shrink(0.)
                .bg_color(fg.with_alpha(22))
                .on_hover(|s| s.opacity(0.85))
                .on_active(|s| s.scale(0.95))
                .transition(TransitionProperty::Opacity, 120., Curve::ease_out())
                .transition(TransitionProperty::Transform, 120., Curve::ease_out()),
        )
        .on_event(EventKind::Click, move |_| Some(msg.clone()))
        .tooltip(hint)
        .delay_ms(400)
        // Merged with mtk's own, black text would count as not set.
        .override_style(tooltip_style(fg))
}

/// A tooltip as the menus are, on an isle written in `fg`.
fn tooltip_style(fg: Color) -> Style {
    let theme = if fg.is_light() {
        Theme::Dark
    } else {
        Theme::Light
    };
    Style::new()
        .padding(Edges::symmetric(10., 6.))
        .corner_radius(8.)
        .bg_color(theme.bg())
        .border(1., theme.border())
        .box_shadow(
            BoxShadow::new(mtk::rgba!(0, 0, 0, 50))
                .offset(0., 4.)
                .blur(14.),
        )
        .set_text_style(style_text(11., FontWeight::MEDIUM, theme.fg()))
        .z_index(3000)
        .unclipped(true)
}

pub(super) fn small_cover(
    path: PathBuf,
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

/// One track in a list: its number (or cover), title, what is asked, length.
#[allow(clippy::too_many_arguments)]
pub(super) fn track_row(
    lead: Body,
    title: &str,
    sub: Option<&str>,
    aside: Option<Body>,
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
        aside,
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

/// How many plays, in the table's figures.
pub(super) fn plays_text(plays: u32, width: f32, fg: Color) -> Body {
    cell(
        &if plays == 1 {
            "1 play".to_string()
        } else {
            format!("{plays} plays")
        },
        Size::px(width),
        TextStyle::new()
            .font_size(11.)
            .font_family(Iosevka.name())
            .alignment(Alignment::End)
            .color(fg.with_alpha(if plays == 0 { 70 } else { 130 }))
            .wrap(false),
    )
    .boxed()
}

pub(super) fn heading(s: &str, fg: Color) -> impl View<StageState, Message = StageMsg> + use<> {
    line(
        &s.to_uppercase(),
        style_text(10.5, FontWeight::SEMI_BOLD, fg.with_alpha(120)),
    )
}

/// Covers in a wrapping row; clicking one opens it.
pub(super) fn album_strip(
    albums: &[&Album],
    side: f32,
    fg: Color,
    from: IsleId,
    orch: &Orchestra,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let items = keyed_sequence(albums.iter().map(|album| {
        let (path, tint) = album_art(Some(album), orch, fg);
        let year = album
            .date
            .filter(|d| d.year > 0)
            .map(|d| d.year.to_string());
        let id = album.id;
        keyed(
            id,
            with_menu(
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
                Subject::Album(id),
                from,
            ),
        )
    }));
    row(items).style(
        Style::new()
            .width(Size::Fill)
            .gap(12.)
            .flex_wrap(mtk::FlexWrap::Wrap),
    )
}

pub(super) fn artists_of(song: &Song, orchestra: &Orchestra) -> String {
    song.artists
        .iter()
        .filter_map(|id| orchestra.get_artist(id))
        .map(|a| a.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// An album's cover file and its main color.
pub(super) fn album_art(album: Option<&Album>, orch: &Orchestra, fg: Color) -> (PathBuf, Color) {
    let cover = album
        .and_then(|a| a.cover)
        .and_then(|id| orch.get_cover(&id))
        .or_else(|| orch.get_cover(&Id::Unresolved));
    (
        cover.map(|c| c.get_path()).unwrap_or_default(),
        cover.and_then(|c| c.accent()).unwrap_or(fg.with_alpha(20)),
    )
}

/// An artist's albums, oldest first.
pub(super) fn artist_albums<'a>(
    artist: Id,
    album_ids: &[Id],
    orch: &'a Orchestra,
) -> Vec<&'a Album> {
    let mut albums: Vec<&Album> = album_ids
        .iter()
        .filter_map(|id| orch.get_album(id))
        .filter(|a| a.artist == Some(artist))
        .collect();
    albums.sort_by_key(|a| a.date.map(|d| (d.year, d.month, d.day)));
    albums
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

/// An artist's tracks, newest in the library first.
pub fn artist_songs(artist: Id, library: &Library) -> Vec<&Song> {
    library
        .songs
        .iter()
        .filter_map(|id| library.orchestra.get_song(id))
        .filter(|s| s.artists.contains(&artist))
        .collect()
}

/// A genre's tracks, newest in the library first.
pub fn genre_songs(genre: Id, library: &Library) -> Vec<&Song> {
    library
        .songs
        .iter()
        .filter_map(|id| library.orchestra.get_song(id))
        .filter(|s| s.genres.contains(&genre))
        .collect()
}

/// The albums with a track of this genre, by name.
pub(super) fn genre_albums(genre: Id, library: &Library) -> Vec<&Album> {
    library
        .albums
        .iter()
        .filter_map(|id| library.orchestra.get_album(id))
        .filter(|a| a.genres.contains(&genre))
        .collect()
}

/// Whether the search finds one of these genres.
pub(super) fn hit_genre(q: &str, genres: &[Id], orch: &Orchestra) -> bool {
    genres
        .iter()
        .filter_map(|id| orch.get_genre(id))
        .any(|g| hit(q, &g.name))
}

/// Adds up `worth` over the library's songs, for each of those `of` gives:
/// their artists, or their genres.
pub(super) fn tallies(
    library: &Library,
    of: impl Fn(&Song) -> &[Id],
    worth: impl Fn(&Song) -> usize,
) -> HashMap<Id, usize> {
    let mut tallies = HashMap::new();
    for song in library
        .songs
        .iter()
        .filter_map(|id| library.orchestra.get_song(id))
    {
        for id in of(song) {
            *tallies.entry(*id).or_default() += worth(song);
        }
    }
    tallies
}

/// Whether `hay` holds the search, ignoring case. An empty search matches.
pub(super) fn hit(q: &str, hay: &str) -> bool {
    q.is_empty() || hay.to_lowercase().contains(q)
}

pub fn minutes(total: Duration) -> String {
    let m = total.as_secs().div_ceil(60);
    if m >= 60 {
        format!("{} h {:02} min", m / 60, m % 60)
    } else {
        format!("{m} min")
    }
}

pub fn plural(n: usize, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}
