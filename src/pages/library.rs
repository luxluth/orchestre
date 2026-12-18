use std::{sync::Arc, time::Duration};

use mtk::{
    AlignItems, Color, Edges, FlexDirection, FlexWrap, GridTrack, JustifyContent, Lens, ObjectFit,
    Overflow, ScrollOffset, ScrollbarStyle, Size, Style, SvgData, TextSpan, TextStyle,
    TransitionProperty, VerticalAlignment,
    animation::{Curve, Keyframes, Repeat},
    clr, presence, switch,
    text_property::{Alignment, FontStyle, FontWeight},
    ui::{
        EventKind, View, ViewAdaptExt, ViewEventExt, ViewStyleExt,
        keyed::{keyed, keyed_sequence},
        widgets::{
            SpanGeometry, async_image, column, container, input_text, rich_text, row, svg, text,
            virtual_list_count,
        },
    },
};

use super::ArtistLink;

use crate::{
    fonts::Font::{InterVariable, Iosevka},
    icons::{
        A_LARGE_SMALL, CALENDAR, DISC_ALBUM, LIST_SORT_ASCENDING, LIST_SORT_DESCENDING, MIC_VOCAL,
        PLAY,
    },
    orchestra::{
        self, Orchestra,
        track::{Album, Id, Song},
    },
    pages::{Theme, TimeFormat},
    svg_display,
};

#[derive(Lens, Clone, Debug, Default)]
pub struct LibraryState {
    pub hovered_song: Option<Id>,
    pub hovered_album: Option<Id>,
    /// Album under the cursor that has not been there long enough to be
    /// shown yet (see `HOVER_DELAY` in main.rs).
    pub pending_album: Option<Id>,
    pub active_filter: Filter,
    pub list_run_offset: f32,
    /// Song ids in display order, from the same library the page renders.
    pub sorted_songs: Arc<Vec<Id>>,
    /// Album ids in display order, from the same library the page renders.
    pub sorted_albums: Arc<Vec<Id>>,
    /// What is typed in the search field.
    pub search: String,
    /// Matches for `search`, best first, shown instead of the sorted lists
    /// while it is not empty.
    pub found_songs: Option<Arc<Vec<Id>>>,
    pub found_albums: Option<Arc<Vec<Id>>>,
}

#[derive(Clone, Debug)]
pub enum LibraryMsg {
    Search(String),
    HoverSong(Id),
    SetFilterTag(FilterTag),
    SetFilterOrder(Order),
    ClickArtist(Id, SpanGeometry),
    SetSortMetric(SortMetric),
    ClickAlbum(Id),
    SetListRunOffset(f32),
    Play(Id),
    HoverAlbum(Id),
    HoverAlbumQuit(Id),
    /// The hover delay of an album ran out.
    SettleAlbumHover(Id),
    /// An artist chip was clicked.
    OpenArtist(Id),
}

pub fn song_pill(
    song: &Song,
    hsid: Option<Id>,
    orchestra: &Arc<Orchestra>,
    theme: Theme,
    index: usize,
) -> impl View<LibraryState, Message = LibraryMsg> + use<> {
    let id = song.id;
    let mut is_hovered: bool = false;
    if let Some(hsid) = hsid {
        is_hovered = hsid == id;
    }

    let (artist_names, artistlinks_spans) = get_artist_links(song, orchestra, theme);

    let leading = container((switch! {
        if is_hovered => svg(SvgData::from_str(PLAY).unwrap())
            .color(theme.fg())
            .fill(theme.fg())
            .stroke_width(0.)
            .fit(ObjectFit::Contain)
            .style(Style::new().width(Size::px(18.)).height(Size::px(18.)).on_active(|s| s.scale(0.96)))
            .on_event(EventKind::Click, move |_| Some(LibraryMsg::Play(id))),
        else => text(&format!("{}", index + 1)).style(
            Style::new().set_text_style(
                TextStyle::new()
                    .font_size(14.)
                    .color(theme.fg().with_alpha(180))
                    .font_weight(FontWeight::BOLD)
                    .font_family(Iosevka.name()),
            ),
        ),
    },))
    .style(
        Style::new()
            .width(Size::px(28.))
            .height(Size::px(18.))
            .align_items(AlignItems::Center)
            .justify_content(JustifyContent::Center),
    );

    container((row((
        leading,
        text(&song.title).style(
            Style::new().set_text_style(
                TextStyle::new()
                    .font_size(14.)
                    .color(theme.fg())
                    .font_family(InterVariable.name()),
            ),
        ),
        rich_text(&artist_names)
            .spans(artistlinks_spans)
            .text_style(
                TextStyle::new()
                    .font_size(14.)
                    .color(theme.fg().with_alpha(180))
                    .italic()
                    .font_family(InterVariable.name()),
            )
            .on_span_click(|token, geom| match token {
                ArtistLink::Separator => None,
                ArtistLink::Link(id) => Some(LibraryMsg::ClickArtist(id, geom)),
            }),
        text(&song.duration.format_into_2_digit_seconds_multiple_part()).style(
            Style::new()
                .set_text_style(
                    TextStyle::new()
                        .font_size(14.)
                        .color(theme.fg().with_alpha(180))
                        .alignment(Alignment::End)
                        .italic()
                        .font_family(Iosevka.name()),
                )
                .flex_grow(1.),
        ),
    ))
    .style(
        Style::new()
            .border(1.0, theme.teal_gray())
            .corner_radius(4.0)
            .overflow(Overflow::Hidden)
            .width(Size::percent(1.0))
            .align_items(AlignItems::Center)
            .gap(14.0)
            .padding(Edges::all(7.0))
            .on_hover(|s| s.border(1.0, theme.teal_gray_accent())),
    )
    .on_event(EventKind::HoverIn, move |_| Some(LibraryMsg::HoverSong(id))),))
    .style(
        Style::new()
            .width(Size::percent(1.0))
            .padding(Edges::all(0.).right(10.)),
    )
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FilterTag {
    #[default]
    Songs,
    Albums,
    Artists,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Order {
    #[default]
    Desc,
    Asc,
}

impl Order {
    pub fn name(&self) -> String {
        match self {
            Order::Asc => "Ascending Order".to_string(),
            Order::Desc => "Descending Order".to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SortMetric {
    #[default]
    ByDate,
    ByTitle,
}

impl SortMetric {
    pub const ALL: [SortMetric; 2] = [SortMetric::ByDate, SortMetric::ByTitle];

    pub fn name(&self) -> String {
        match self {
            SortMetric::ByDate => "Date".to_string(),
            SortMetric::ByTitle => "Title".to_string(),
        }
    }

    pub fn svg(&self) -> SvgData {
        match self {
            SortMetric::ByDate => SvgData::from_str(CALENDAR).unwrap(),
            SortMetric::ByTitle => SvgData::from_str(A_LARGE_SMALL).unwrap(),
        }
    }

    pub fn cycle(&self) -> SortMetric {
        let current_idx = Self::ALL.iter().position(|m| m == self).unwrap_or(0);
        Self::ALL[(current_idx + 1) % Self::ALL.len()]
    }
}

impl Order {
    pub fn flip(&self) -> Order {
        match self {
            Order::Asc => Order::Desc,
            _ => Order::Asc,
        }
    }

    pub fn svg(&self) -> SvgData {
        match self {
            Order::Desc => SvgData::from_str(LIST_SORT_DESCENDING).unwrap(),
            Order::Asc => SvgData::from_str(LIST_SORT_ASCENDING).unwrap(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Filter {
    pub tag: FilterTag,
    pub order: Order,
    pub metric: SortMetric,
}

impl FilterTag {
    pub fn name(&self) -> String {
        match self {
            FilterTag::Songs => "Songs".to_string(),
            FilterTag::Albums => "Albums".to_string(),
            FilterTag::Artists => "Artists".to_string(),
        }
    }
}

fn get_artist_links(
    song: &Song,
    orchestra: &Arc<Orchestra>,
    theme: Theme,
) -> (String, Vec<TextSpan<ArtistLink>>) {
    let artists: Vec<_> = song
        .artists
        .iter()
        .filter_map(|sid| orchestra.get_artist(&sid))
        .collect();

    let mut artist_names = String::new();

    let mut artistlinks_spans: Vec<TextSpan<ArtistLink>> = Vec::new();

    for (i, artist) in artists.iter().enumerate() {
        let span = TextSpan::new(artist_names.len()..(artist_names.len() + artist.name.len()))
            .color(theme.fg().with_alpha(180))
            .hover_underline()
            .id(ArtistLink::Link(artist.id));
        artistlinks_spans.push(span);
        artist_names.push_str(&artist.name);
        if i < artists.len() - 1 {
            let span = TextSpan::new(artist_names.len()..(artist_names.len() + 2))
                .color(theme.fg().with_alpha(180))
                .id(ArtistLink::Separator);
            artistlinks_spans.push(span);
            artist_names.push_str(", ");
        }
    }

    (artist_names, artistlinks_spans)
}

/// The page's bar: title, tabs, search and sort, in one line.
fn top_bar(
    state: &LibraryState,
    song_count: usize,
    theme: Theme,
) -> impl View<LibraryState, Message = LibraryMsg> + use<> {
    let filters: Vec<_> = vec![FilterTag::Songs, FilterTag::Albums, FilterTag::Artists]
        .iter()
        .map(|f| {
            let fi = *f;
            text(&f.name().to_uppercase())
                .style(
                    Style::new()
                        .padding(Edges::symmetric(14., 4.5))
                        .corner_radius(40.)
                        .bg_color(if state.active_filter.tag == *f {
                            clr!(ll_blue)
                        } else {
                            clr!(ll_blue).with_alpha(38)
                        })
                        .set_text_style(
                            TextStyle::new()
                                .font_size(16.)
                                .font_weight(FontWeight::BOLD)
                                .font_family(InterVariable.name())
                                .color(if state.active_filter.tag == *f {
                                    clr!(white)
                                } else {
                                    theme.fg()
                                }),
                        )
                        .on_active(|s| s.scale(0.96))
                        .transition_all(100., Curve::ease_in_out()),
                )
                .on_event(EventKind::Click, move |_: &LibraryState| {
                    Some(LibraryMsg::SetFilterTag(fi))
                })
        })
        .collect();

    let title = text("Library").style(
        Style::new().flex_shrink(0.).set_text_style(
            TextStyle::new()
                .font_size(26.)
                .font_weight(FontWeight::BLACK)
                .font_family(InterVariable.name())
                .color(clr!(ll_blue))
                .wrap(false),
        ),
    );

    let search = input_text()
        .placeholder(if song_count == 1 {
            "Search 1 song".to_string()
        } else {
            format!("Search {song_count} songs")
        })
        .style(
            Style::new()
                .width(Size::Fill)
                .min_width(140.)
                .max_width(300.)
                .height(Size::px(32.))
                .padding(Edges::symmetric(14., 0.))
                .corner_radius(40.)
                .bg_color(clr!(ll_blue).with_alpha(38))
                .border(1., clr!(ll_blue).with_alpha(0))
                .overflow(Overflow::Hidden)
                .set_text_style(
                    TextStyle::new()
                        .font_size(14.)
                        .font_family(InterVariable.name())
                        .color(theme.fg()),
                )
                .on_focus(|s| s.border(1., clr!(ll_blue))),
        )
        .adapt(LibraryState::search, LibraryMsg::Search);

    row((
        title,
        container(filters).style(
            Style::new()
                .gap(8.)
                .flex_shrink(0.)
                .flex_direction(FlexDirection::Row),
        ),
        row((
            search,
            row((
                container((svg_display!(
                    state.active_filter.metric.svg(),
                    theme.fg(),
                    18,
                    3.
                ),)),
                text(state.active_filter.metric.name()).style(
                    Style::new().set_text_style(
                        TextStyle::new()
                            .font_size(16.)
                            .font_family(InterVariable.name())
                            .font_weight(FontWeight::BOLD)
                            .color(theme.fg()),
                    ),
                ),
            ))
            .style(
                Style::new()
                    .padding(Edges::symmetric(18., 4.5))
                    .gap(4.)
                    .corner_radius(40.)
                    .bg_color(clr!(ll_blue).with_alpha(38))
                    .on_active(|s| s.scale(0.96))
                    .transition_all(100., Curve::ease_in_out()),
            )
            .on_event(EventKind::Click, |e: &LibraryState| {
                Some(LibraryMsg::SetSortMetric(e.active_filter.metric.cycle()))
            }),
            container((
                svg_display!(state.active_filter.order.svg(), theme.fg(), 18, 4.)
                    .tooltip(&state.active_filter.order.name())
                    // .delay_ms(250)
                    .override_style(
                        Style::new()
                            .bg_color(theme.bg())
                            .border(1., theme.border())
                            .corner_radius(4.)
                            .padding(Edges::symmetric(8., 4.))
                            .set_text_style(
                                TextStyle::new()
                                    .color(theme.fg())
                                    .font_family(InterVariable.name())
                                    .font_size(12.)
                                    .vertical_alignment(VerticalAlignment::Center),
                            ),
                    ),
            ))
            .style(
                Style::new()
                    .padding(Edges::all(4.))
                    .corner_radius(50.)
                    .bg_color(clr!(ll_blue).with_alpha(38))
                    .on_active(|s| s.scale(0.96))
                    .transition_all(100., Curve::ease_in_out()),
            )
            .on_event(EventKind::Click, |e: &LibraryState| {
                Some(LibraryMsg::SetFilterOrder(e.active_filter.order.flip()))
            }),
        ))
        .style(
            Style::new()
                .width(Size::Fill)
                .gap(8.)
                .align_items(AlignItems::Center)
                .justify_content(JustifyContent::End),
        ),
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .height(Size::px(super::BAR_HEIGHT))
            .gap(24.)
            .align_items(AlignItems::Center),
    )
}

/// "1 h 12 min", "44 min", "38 s".
fn album_length(total: Duration) -> String {
    let secs = total.as_secs();
    match (secs / 3600, (secs / 60) % 60) {
        (0, 0) => format!("{secs} s"),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// "2024 · 12 songs · 44 min": year when known, song count, total length.
fn album_meta_line(album: &Album, orchestra: &Orchestra) -> String {
    let count = album.songs.len();
    let total: Duration = album
        .songs
        .iter()
        .filter_map(|id| orchestra.get_song(id))
        .map(|song| song.duration)
        .sum();

    let mut parts = Vec::with_capacity(3);
    if let Some(date) = album.date.filter(|d| d.year > 0) {
        parts.push(date.year.to_string());
    }
    parts.push(if count == 1 {
        "1 song".to_string()
    } else {
        format!("{count} songs")
    });
    parts.push(album_length(total));
    parts.join(" · ")
}

/// Artists on an album, main artist first, then by songs they appear on.
fn album_artists(album: &Album, orchestra: &Orchestra) -> Vec<(Id, String, usize)> {
    let mut counts: Vec<(Id, usize)> = Vec::new();
    if let Some(main) = album.artist {
        counts.push((main, 0));
    }
    for song in album.songs.iter().filter_map(|id| orchestra.get_song(id)) {
        for &artist in &song.artists {
            match counts.iter_mut().find(|(id, _)| *id == artist) {
                Some((_, n)) => *n += 1,
                None => counts.push((artist, 1)),
            }
        }
    }

    let main = album.artist;
    let mut artists: Vec<(Id, String, usize)> = counts
        .into_iter()
        .filter_map(|(id, n)| {
            let artist = orchestra.get_artist(&id)?;
            (artist.name != orchestra::indexer::UNKNOWN_ARTIST)
                .then(|| (id, artist.name.clone(), n))
        })
        .collect();
    artists.sort_by(|a, b| {
        (Some(b.0) == main)
            .cmp(&(Some(a.0) == main))
            .then(b.2.cmp(&a.2))
            .then_with(|| a.1.cmp(&b.1))
    });
    artists
}

/// One floating artist chip. `index` staggers the entrance and gives each
/// chip its own bobbing rhythm so they never move in sync.
fn artist_chip(
    id: Id,
    name: &str,
    index: usize,
    is_main: bool,
    weight: f32,
    (bg, fg): (Color, Color),
    theme: Theme,
) -> impl View<LibraryState, Message = LibraryMsg> + use<> {
    const FLOAT: f32 = 5.0;

    let chip = text(name)
        .style(
            Style::new()
                .padding(Edges::symmetric(14., 6.))
                .corner_radius(40.)
                .bg_color(bg)
                // Keeps chips visible when the cover color is close to the
                // card's own (a white cover in the light theme).
                .border(1., theme.fg().with_alpha(40))
                .set_text_style(
                    TextStyle::new()
                        .font_size(13. + 9. * weight)
                        .font_family(InterVariable.name())
                        .font_weight(if is_main {
                            FontWeight::BOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .color(fg),
                )
                .on_hover(|s| s.scale(1.06))
                .on_active(|s| s.scale(0.96))
                .transition_all(140., Curve::ease_out()),
        )
        .on_event(EventKind::Click, move |_| Some(LibraryMsg::OpenArtist(id)));

    // Fade and grow in, one chip after the other; the whole group is in
    // place within ~370 ms however many chips there are.
    const ENTRANCE_MS: f64 = 220.0;
    let delay = (30.0 * index as f64).min(150.0);
    let entrance = Keyframes::new()
        .keyframe(0.0, Style::new().opacity(0.).scale(0.85))
        .keyframe(
            delay / (delay + ENTRANCE_MS),
            Style::new().opacity(0.).scale(0.85),
        )
        .keyframe(1.0, Style::new().opacity(1.).scale(1.0))
        .duration_ms(delay + ENTRANCE_MS)
        .curve(Curve::ease_out());

    // Bob up and down a couple of times, then settle at rest: moving padding
    // between bottom and top shifts the chip without changing the slot's
    // size. One cycle is rest -> up -> down -> rest.
    let rest = Style::new().padding(Edges::all(0.).top(FLOAT / 2.).bottom(FLOAT / 2.));
    let up = Style::new().padding(Edges::all(0.).bottom(FLOAT));
    let down = Style::new().padding(Edges::all(0.).top(FLOAT));
    let float = Keyframes::new()
        .keyframe(0.0, rest.clone())
        .keyframe_with_curve(0.25, up, Curve::ease_out())
        .keyframe_with_curve(0.75, down, Curve::ease_in_out())
        .keyframe_with_curve(1.0, rest, Curve::ease_in())
        .duration_ms(2600.0 + (index * 370 % 1300) as f64)
        .repeat(Repeat::Times(2));

    container((container((chip,)).animate_keyframes(entrance),)).animate_keyframes(float)
}

fn hovered_album_card(
    state: &LibraryState,
    orchestra: &Arc<Orchestra>,
    theme: Theme,
) -> impl View<LibraryState, Message = LibraryMsg> + use<> {
    let album = state.hovered_album.and_then(|id| orchestra.get_album(&id));
    let cover_color = album
        .and_then(|album| album.cover)
        .and_then(|cover| orchestra.get_cover(&cover))
        .and_then(|cover| cover.swatches.first())
        .map(|swatch| swatch.to_color());
    // Tint the border with the cover, unless that makes it fainter than the
    // neutral one (a white cover in the light theme).
    let neutral = theme.fg().with_alpha(38);
    let visibility = |c: Color| c.over(&theme.bg()).contrast_ratio(&theme.bg());
    let border = cover_color
        .map(|color| color.with_alpha(110))
        .filter(|&tint| visibility(tint) >= visibility(neutral))
        .unwrap_or(neutral);

    let content = album.map(|album| {
        let artists = album_artists(album, orchestra);
        let max = artists.iter().map(|a| a.2).max().unwrap_or(1).max(1) as f32;

        let swatches: Vec<Color> = album
            .cover
            .and_then(|c| orchestra.get_cover(&c))
            .map(|c| c.swatches.iter().map(|s| s.to_color()).collect())
            .unwrap_or_default();
        let colors = move |i: usize| match swatches.get(i % swatches.len().max(1)) {
            Some(&bg) => (bg, bg.get_tinted_contrast_text(4.5, 0.12)),
            None => (clr!(ll_blue).with_alpha(38), theme.fg()),
        };

        let album_id = album.id;
        let chips = keyed_sequence(artists.iter().enumerate().map(|(i, (id, name, n))| {
            let is_main = Some(*id) == album.artist;
            let weight = if is_main { 1.0 } else { *n as f32 / max };
            keyed(
                (album_id, *id),
                artist_chip(*id, name, i, is_main, weight, colors(i), theme),
            )
        }));

        let count = artists.len();
        column((
            column((
                text(&album.name).style(
                    Style::new().width(Size::Fill).set_text_style(
                        TextStyle::new()
                            .font_size(18.)
                            .font_weight(FontWeight::BOLD)
                            .font_family(InterVariable.name())
                            .color(theme.fg())
                            .wrap(true),
                    ),
                ),
                text(&if count == 1 {
                    "1 artist".to_string()
                } else {
                    format!("{count} artists")
                })
                .style(Style::new().apply(theme.subtitle(None))),
            ))
            .style(Style::new().gap(2.).width(Size::Fill)),
            // mtk has no align-content: center the wrapped chips vertically by
            // letting a column fill the space around a content-sized row.
            column((row(chips).style(
                Style::new()
                    .width(Size::Fill)
                    .flex_wrap(FlexWrap::Wrap)
                    .justify_content(JustifyContent::Center)
                    .align_items(AlignItems::Center)
                    .gap(10.),
            ),))
            .style(
                Style::new()
                    .width(Size::Fill)
                    .flex_grow(1.)
                    .justify_content(JustifyContent::Center),
            ),
            text(&album_meta_line(album, orchestra))
                .style(Style::new().width(Size::Fill).apply(theme.subtitle(None))),
        ))
        .style(Style::new().width(Size::Fill).height(Size::Fill).gap(16.))
    });

    container((
        content,
        album.is_none().then_some(
            text("Hover above an interactable element on the left").style(
                Style::new().width(Size::Fill).set_text_style(
                    TextStyle::new()
                        .italic()
                        .font_family(InterVariable.name())
                        .color(theme.fg().with_alpha(133))
                        .wrap(true),
                ),
            ),
        ),
    ))
    .style(
        Style::new()
            .width(Size::percent(0.4))
            .height(Size::percent(0.8))
            .padding(Edges::all(16.))
            .gap(10.)
            .corner_radius(12.)
            .border(2., border)
            .transition(TransitionProperty::BorderColor, 300., Curve::ease_in_out()),
    )
}

fn hovered_song_card(
    state: &LibraryState,
    orchestra: &Arc<Orchestra>,
    theme: Theme,
) -> impl View<LibraryState, Message = LibraryMsg> + use<> {
    column((
        state.hovered_song.as_ref().and_then(|id| {
            let song = orchestra.get_song(id)?;
            let album_id = song.album?;
            let album = orchestra.get_album(&album_id)?;
            let cover_id = album.cover.as_ref()?;
            let cover = orchestra.get_cover(cover_id)?;

            let main_color = cover
                .swatches
                .first()
                .map(|e| e.to_color())
                .unwrap_or(theme.fg());

            Some(
                async_image(cover.get_path())
                    .fit(ObjectFit::Cover)
                    .style(
                        Style::new()
                            .width(Size::Fill)
                            .aspect_ratio(1.0)
                            .bg_color(main_color)
                            .corner_radius(8.)
                            .border(0., main_color)
                            .on_hover(|s| s.border(5., main_color))
                            .on_active(|s| s.scale(0.96))
                            .transition(TransitionProperty::BorderColor, 200., Curve::ease_in_out())
                            .transition(TransitionProperty::Border, 200., Curve::ease_in_out())
                            .transition(TransitionProperty::Transform, 100., Curve::ease_in_out()),
                    )
                    .on_event(EventKind::Click, move |_| {
                        Some(LibraryMsg::ClickAlbum(album_id))
                    }),
            )
        }),
        state.hovered_song.is_none().then_some(
            Some(text("Hover above an interactable element on the left")).style(
                Style::new().width(Size::Fill).set_text_style(
                    TextStyle::new()
                        .italic()
                        .font_family(InterVariable.name())
                        .color(theme.fg().with_alpha(133))
                        .wrap(true),
                ),
            ),
        ),
        state.hovered_song.as_ref().and_then(|id| {
            let song = orchestra.get_song(id)?;
            let album_id = song.album?;
            let album = orchestra.get_album(&album_id)?;

            let (artist_names, artistlinks_spans) = get_artist_links(song, orchestra, theme);

            // let track_fmt = format!("Track N°{}", song.track);

            Some(
                column((
                    row((
                        svg_display!(SvgData::from_str(DISC_ALBUM).unwrap(), theme.fg(), 18, 3.),
                        text(&album.name).style(
                            Style::new().flex_grow(1.).width(Size::Fill).set_text_style(
                                TextStyle::new()
                                    .font_size(14.)
                                    .font_family(InterVariable.name())
                                    .font_weight(FontWeight::BOLD)
                                    .wrap(true)
                                    .color(theme.fg()),
                            ),
                        ),
                    ))
                    .style(
                        Style::new()
                            .gap(10.)
                            .align_items(AlignItems::Center)
                            .height(Size::Fit)
                            .width(Size::Fill),
                    ),
                    row((
                        svg_display!(SvgData::from_str(MIC_VOCAL).unwrap(), theme.fg(), 18, 3.),
                        rich_text(&artist_names)
                            .spans(artistlinks_spans)
                            .text_style(
                                TextStyle::new()
                                    .font_size(14.)
                                    .wrap(true)
                                    .color(theme.fg().with_alpha(180))
                                    .italic()
                                    .font_family(InterVariable.name()),
                            )
                            .on_span_click(|token, geom| match token {
                                ArtistLink::Separator => None,
                                ArtistLink::Link(id) => Some(LibraryMsg::ClickArtist(id, geom)),
                            })
                            .style(Style::new().flex_grow(1.).width(Size::Fill)),
                    ))
                    .style(
                        Style::new()
                            .gap(10.)
                            .align_items(AlignItems::Center)
                            .height(Size::Fit)
                            .width(Size::Fill),
                    ),
                ))
                .style(
                    Style::new()
                        .bg_color(clr!(ll_blue).with_alpha(38))
                        .corner_radius(8.)
                        .height(Size::Fit)
                        .width(Size::Fill)
                        .padding(Edges::all(10.)),
                ),
            )
        }),
    ))
    .style(
        Style::new()
            .width(Size::percent(0.4))
            .padding(Edges::all(10.))
            .gap(10.)
            .corner_radius(12.)
            .border(2., theme.fg().with_alpha(38)),
    )
}

pub fn albums_list(
    state: &LibraryState,
    orchestra: &Arc<Orchestra>,
    albums: Arc<Vec<Id>>,
    theme: Theme,
) -> impl View<LibraryState, Message = LibraryMsg> + use<> {
    const ITEM_HEIGHT: f32 = 50.0;

    let orch_clone = orchestra.clone();

    let scrollbar_style = ScrollbarStyle {
        thumb_color: clr!(ll_blue),
        track_color: Some(theme.fg().with_alpha(38)),
        ..Default::default()
    };

    let album_count = albums.len().div_ceil(2);
    let albums_clone = albums.clone();

    virtual_list_count(album_count, ITEM_HEIGHT, move |i| {
        let start = i * 2;
        let end = (start + 2).min(albums_clone.len());
        container((album_pair(&albums_clone[start..end], &orch_clone, theme),)).style(
            Style::new()
                .width(Size::percent(1.0))
                .height(Size::px(ITEM_HEIGHT))
                .min_height(ITEM_HEIGHT)
                .max_height(ITEM_HEIGHT)
                .flex_shrink(0.0)
                .padding(Edges::symmetric(10., 4.5)),
        )
    })
    .buffer(5)
    .scrollbar(scrollbar_style)
    .style(Style::new().width(Size::percent(1.0)).height(Size::Fill))
    .scroll_offset(ScrollOffset::Percent(state.list_run_offset))
    .on_scroll(|_, s| Some(LibraryMsg::SetListRunOffset(s.scroll_pct())))
}

/// One row of the albums list: the list is virtualized one row at a time,
/// so each row lays out its albums on a two-column grid.
pub fn album_pair(
    albums: &[Id],
    orchestra: &Arc<Orchestra>,
    theme: Theme,
) -> impl View<LibraryState, Message = LibraryMsg> + use<> {
    let pills: Vec<_> = albums
        .iter()
        .filter_map(|id| orchestra.get_album(id))
        .map(|album| album_pill(album, orchestra, theme))
        .collect();

    container(pills).style(
        Style::new()
            .grid_columns(GridTrack::repeat(2, GridTrack::Fr(1.)))
            .column_gap(10.)
            .width(Size::percent(1.0))
            .height(Size::percent(1.0)),
    )
}

pub fn album_pill(
    album: &Album,
    orchestra: &Arc<Orchestra>,
    theme: Theme,
) -> impl View<LibraryState, Message = LibraryMsg> + use<> {
    let cover_id = album.cover.as_ref().unwrap_or(&Id::Unresolved);
    let cover = orchestra.get_cover(cover_id).unwrap();

    let main_color = cover
        .swatches
        .first()
        .map(|e| e.to_color())
        .unwrap_or(theme.fg());

    let name = &album.name;
    let id = album.id;

    row((
        async_image(cover.get_path()).fit(ObjectFit::Cover).style(
            Style::new()
                .height(Size::px(35.))
                .aspect_ratio(1.0)
                .bg_color(main_color)
                .corner_radius(4.),
        ),
        text(name).style(
            Style::new()
                .set_text_style(
                    TextStyle::new()
                        .font_size(14.)
                        .font_family(InterVariable.name())
                        .font_style(FontStyle::Italic)
                        .color(theme.fg()),
                )
                .flex_grow(1.)
                .width(Size::Fill),
        ),
    ))
    .style(
        Style::new()
            .border(1., theme.border())
            .corner_radius(6.)
            .padding(Edges::tb(3.).left(2.).right(2.))
            .gap(12.)
            .overflow(Overflow::Hidden)
            .align_items(AlignItems::Center)
            .width(Size::Fill)
            .height(Size::Fill)
            .on_hover(|s| s.border(1.0, theme.teal_gray_accent())),
    )
    .on_event(EventKind::HoverIn, move |_| {
        Some(LibraryMsg::HoverAlbum(id))
    })
    .on_event(EventKind::HoverOut, move |_| {
        Some(LibraryMsg::HoverAlbumQuit(id))
    })
    .on_event(EventKind::Click, move |_| Some(LibraryMsg::ClickAlbum(id)))
}

pub fn songs_list(
    state: &LibraryState,
    orchestra: &Arc<Orchestra>,
    songs: Arc<Vec<Id>>,
    theme: Theme,
) -> impl View<LibraryState, Message = LibraryMsg> + use<> {
    const ITEM_HEIGHT: f32 = 45.0;

    let orch_clone = orchestra.clone();
    let hsid = state.hovered_song;

    let scrollbar_style = ScrollbarStyle {
        thumb_color: clr!(ll_blue),
        track_color: Some(theme.fg().with_alpha(38)),
        ..Default::default()
    };

    virtual_list_count(songs.len(), ITEM_HEIGHT, move |i| {
        // `songs` was sorted or searched from this very library (all are
        // replaced together on `Ready`), so every id resolves.
        let song = orch_clone
            .get_song(&songs[i])
            .expect("sorted song ids come from the rendered library");
        container((song_pill(song, hsid, &orch_clone, theme, i),)).style(
            Style::new()
                .width(Size::percent(1.0))
                .height(Size::px(ITEM_HEIGHT))
                .min_height(ITEM_HEIGHT)
                .max_height(ITEM_HEIGHT)
                .flex_shrink(0.0)
                .padding(Edges::tb(4.5)),
        )
    })
    .buffer(5)
    .scrollbar(scrollbar_style)
    .style(Style::new().width(Size::percent(1.0)).height(Size::Fill))
    .scroll_offset(ScrollOffset::Percent(state.list_run_offset))
    .on_scroll(|_, s| Some(LibraryMsg::SetListRunOffset(s.scroll_pct())))
}

pub fn render(
    state: &LibraryState,
    orchestra: &Arc<Orchestra>,
    theme: Theme,
) -> impl View<LibraryState, Message = LibraryMsg> + use<> {
    let song_count = orchestra.collection.songs.len();
    let songs = state
        .found_songs
        .clone()
        .unwrap_or_else(|| state.sorted_songs.clone());
    let albums = state
        .found_albums
        .clone()
        .unwrap_or_else(|| state.sorted_albums.clone());
    let nothing_found = match state.active_filter.tag {
        FilterTag::Songs => state.found_songs.as_ref().is_some_and(|f| f.is_empty()),
        FilterTag::Albums => state.found_albums.as_ref().is_some_and(|f| f.is_empty()),
        FilterTag::Artists => false,
    };
    // A long query is cut: an unbroken run of letters has nowhere to wrap.
    let query = state.search.trim();
    let shown = match query.char_indices().nth(40) {
        Some((cut, _)) => format!("{}\u{2026}", &query[..cut]),
        None => query.to_string(),
    };
    let no_results = text(&format!("Nothing matches \u{201c}{shown}\u{201d}")).style(
        Style::new()
            .width(Size::Fill)
            .padding(Edges::all(0.).top(12.))
            .set_text_style(
                TextStyle::new()
                    .font_size(14.)
                    .italic()
                    .wrap(true)
                    .color(theme.fg().with_alpha(150))
                    .font_family(InterVariable.name()),
            ),
    );

    column((
        top_bar(state, song_count, theme),
        row((
            column((switch! {
                match (state.active_filter.tag, nothing_found) {
                    (_, true) => no_results,
                    (FilterTag::Songs, _) => songs_list(state, orchestra, songs, theme),
                    (FilterTag::Albums, _) => albums_list(state, orchestra, albums, theme),
                    _ => text("")
                }
            },))
            .style(
                Style::new()
                    .height(Size::percent(1.0))
                    .width(Size::percent(0.6))
                    .padding(Edges::all(0.).bottom(20.))
                    .gap(20.),
            ),
            presence(
                state.active_filter.tag == FilterTag::Songs,
                hovered_song_card(state, orchestra, theme),
            ),
            presence(
                state.active_filter.tag == FilterTag::Albums,
                hovered_album_card(state, orchestra, theme),
            ),
        ))
        .style(
            Style::new()
                .width(Size::percent(1.0))
                .height(Size::Fill)
                .gap(30.),
        ),
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .height(Size::Fill)
            .gap(16.)
            .padding(Edges::lr(30.).top(20.).right(60.))
            .bg_color(theme.bg()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn album_length_format() {
        assert_eq!(album_length(Duration::from_secs(38)), "38 s");
        assert_eq!(album_length(Duration::from_secs(44 * 60 + 59)), "44 min");
        assert_eq!(album_length(Duration::from_secs(3600)), "1 h");
        assert_eq!(album_length(Duration::from_secs(4320)), "1 h 12 min");
    }
}
