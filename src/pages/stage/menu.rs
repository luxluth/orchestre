//! The menu of a track, an album, an artist or a genre, opened with a right click on it.
//! There is one for the whole stage, drawn over it: what is clicked only says
//! what the menu is for.

use std::sync::Arc;

use mtk::{
    AlignItems, BoxShadow, Color, Edges, Ellipsis, PointerEvents, Size, Style, TransitionProperty,
    animation::Curve,
    rgba,
    text_property::FontWeight,
    ui::{
        BoxedView, BoxedViewExt, EventKind, Motion, View, ViewEventExt, ViewOverlayExt,
        ViewStyleExt,
        widgets::{column, row, spacer, text},
    },
};
use uuid::Uuid;

use super::{
    IsleKind, StageMsg, StageState, icon,
    isles::{StageData, album_songs, artist_songs, genre_songs},
    label,
    layout::IsleId,
};
use crate::{
    icons,
    orchestra::{
        audio::{QueueItem, QueueKind},
        track::Id,
    },
    pages::{Theme, player::PlayerUiMsg},
};

const WIDTH: f32 = 200.;

/// What a menu is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Subject {
    Track(Id),
    /// A track at its place in the queue.
    Queued(QueueItem, QueueKind),
    Album(Id),
    Artist(Id),
    Genre(Id),
}

impl Subject {
    /// The isle that shows it in detail, if it has one.
    pub fn isle(self) -> Option<IsleKind> {
        match self {
            Subject::Track(_) | Subject::Queued(..) => None,
            Subject::Album(id) => Some(IsleKind::Album(id)),
            Subject::Artist(id) => Some(IsleKind::Artist(id)),
            Subject::Genre(id) => Some(IsleKind::Genre(id)),
        }
    }
}

/// What the menu is for, and where it opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Menu {
    pub of: Subject,
    /// The isle that was clicked in.
    pub from: IsleId,
    /// The pointer, in the window.
    pub at: (f32, f32),
}

/// Opens the menu of `of` on a right click on `view`.
pub(super) fn with_menu<V>(
    view: V,
    of: Subject,
    from: IsleId,
) -> impl View<StageState, Message = StageMsg> + use<V>
where
    V: View<StageState, Message = StageMsg>,
{
    view.on_right_click(move |_, mouse| {
        Some(StageMsg::OpenMenu(Menu {
            of,
            from,
            at: mouse.pos(),
        }))
    })
}

type Item = BoxedView<StageState, StageMsg>;

/// The menu, where it was opened. It keeps what it was for while it fades
/// out.
pub(super) fn view(
    state: &StageState,
    data: &StageData,
    theme: Theme,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let items = state
        .menu
        .map_or(Vec::new(), |menu| items(menu, state, data, theme.fg()));
    spacer()
        .style(Style::new().width(Size::px(0.)).height(Size::px(0.)))
        .context_menu(
            state.menu_open,
            state.menu.map(|m| m.at),
            panel(items, theme),
        )
        // Escape is the app's, which closes one thing at a time.
        .close_on_escape(false)
        .on_dismiss(|| StageMsg::CloseMenu)
        .enter(Motion::fade_in().combined(Motion::scale_in(0.96)))
        .duration_ms(120.)
}

fn items(menu: Menu, state: &StageState, data: &StageData, fg: Color) -> Vec<Item> {
    let library = data.library.get();
    let orchestra = &library.orchestra;
    match menu.of {
        Subject::Track(id) => {
            let Some(song) = orchestra.get_song(&id) else {
                return Vec::new();
            };
            let mut items = add_to_queue(vec![id], fg);
            items.push(separator(fg));
            items.push(like(id, data, fg));
            items.extend(places(
                song.album,
                &song.artists,
                menu.from,
                state,
                data,
                fg,
            ));
            items.push(edit_tags(Subject::Track(id), fg));
            items.push(separator(fg));
            items.push(trash(id, fg));
            items
        }
        Subject::Queued(queued, kind) => {
            let Some(song) = orchestra.get_song(&queued.song_id) else {
                return Vec::new();
            };
            let mut items = in_queue(queued.queue_id, kind, data, fg);
            items.push(separator(fg));
            items.push(like(song.id, data, fg));
            items.extend(places(
                song.album,
                &song.artists,
                menu.from,
                state,
                data,
                fg,
            ));
            items.push(edit_tags(Subject::Track(song.id), fg));
            items.push(separator(fg));
            let clear = StageMsg::Player(PlayerUiMsg::ClearUpNext);
            items.push(item(icons::BRUSH_CLEANING, "Clear queue", fg, clear));
            items.push(separator(fg));
            items.push(trash(song.id, fg));
            items
        }
        Subject::Album(id) => {
            let Some(album) = orchestra.get_album(&id) else {
                return Vec::new();
            };
            let songs = album_songs(album, orchestra);
            let mut items = play_all(songs.iter().map(|s| s.id).collect(), fg);
            let artist = places(None, album.artist.as_slice(), menu.from, state, data, fg);
            items.push(separator(fg));
            items.extend(artist);
            items.push(edit_tags(menu.of, fg));
            items
        }
        Subject::Artist(id) => {
            let songs = artist_songs(id, &library);
            play_all(songs.iter().map(|s| s.id).collect(), fg)
        }
        Subject::Genre(id) => {
            let songs = genre_songs(id, &library);
            play_all(songs.iter().map(|s| s.id).collect(), fg)
        }
    }
}

/// Plays all of these, now or later.
fn play_all(songs: Vec<Id>, fg: Color) -> Vec<Item> {
    let all = Arc::new(songs.clone());
    let play = |shuffle| StageMsg::PlaySongs {
        songs: all.clone(),
        start: 0,
        shuffle,
    };
    let mut items = vec![
        item(icons::PLAY, "Play", fg, play(false)),
        item(icons::SHUFFLE, "Shuffle", fg, play(true)),
        separator(fg),
    ];
    items.extend(add_to_queue(songs, fg));
    items
}

fn add_to_queue(songs: Vec<Id>, fg: Color) -> Vec<Item> {
    let next = StageMsg::Player(PlayerUiMsg::PlayNext(songs.clone()));
    let last = StageMsg::Player(PlayerUiMsg::Enqueue(songs));
    vec![
        item(icons::LIST_START, "Play next", fg, next),
        item(icons::LIST_END, "Add to queue", fg, last),
    ]
}

/// What can be done with a track's place in the queue.
fn in_queue(id: Uuid, kind: QueueKind, data: &StageData, fg: Color) -> Vec<Item> {
    let player = StageMsg::Player;
    let next = data.player.up_next.get();
    let is_first = next.first().is_some_and(|(first, _)| first.queue_id == id);

    let play = player(PlayerUiMsg::PlayQueued(id, kind));
    let mut items = vec![item(icons::PLAY, "Play now", fg, play)];
    if !is_first {
        let first = player(PlayerUiMsg::MoveToNext(id, kind));
        items.push(item(icons::LIST_START, "Move to next", fg, first));
    }
    let remove = player(PlayerUiMsg::Dequeue(id, kind));
    items.push(item(icons::LIST_X, "Remove from queue", fg, remove));
    items
}

fn like(song: Id, data: &StageData, fg: Color) -> Item {
    let (icon, name) = if data.listening.get().liked(&song) {
        (icons::HEART_OFF, "Unlike")
    } else {
        (icons::HEART, "Like")
    };
    item(icon, name, fg, StageMsg::ToggleLike(song))
}

fn edit_tags(of: Subject, fg: Color) -> Item {
    item(icons::PENCIL, "Edit tags…", fg, StageMsg::EditTags(of))
}

fn trash(song: Id, fg: Color) -> Item {
    item(icons::TRASH, "Move to trash", fg, StageMsg::Trash(song))
}

/// An album and artists to go to, but for the one the click was already in.
fn places(
    album: Option<Id>,
    artists: &[Id],
    from: IsleId,
    state: &StageState,
    data: &StageData,
    fg: Color,
) -> Vec<Item> {
    let here = state.isles.iter().find(|i| i.id == from).map(|i| i.kind);
    let library = data.library.get();
    let open = |kind| StageMsg::Open { kind, from };
    let mut items = Vec::new();

    if let Some(album) = album.map(IsleKind::Album)
        && here != Some(album)
    {
        items.push(item(icons::DISC_ALBUM, "Go to album", fg, open(album)));
    }

    let artists: Vec<(&str, IsleKind)> = artists
        .iter()
        .filter_map(|id| library.orchestra.get_artist(id))
        .map(|a| (a.name.as_str(), IsleKind::Artist(a.id)))
        .filter(|(_, artist)| here != Some(*artist))
        .collect();
    // Among several, which one is asked for by name.
    let alone = artists.len() == 1;
    items.extend(artists.into_iter().map(|(name, artist)| {
        let name = if alone { "Go to artist" } else { name };
        item(icons::MIC_VOCAL, name, fg, open(artist))
    }));
    items
}

fn panel(items: Vec<Item>, theme: Theme) -> impl View<StageState, Message = StageMsg> + use<> {
    column(items).style(
        Style::new()
            .width(Size::px(WIDTH))
            .padding(Edges::all(5.))
            .bg_color(theme.bg())
            .border(1., theme.border())
            .corner_radius(12.)
            .box_shadow(BoxShadow::new(rgba!(0, 0, 0, 60)).offset(0., 8.).blur(24.))
            .pointer_events(PointerEvents::Auto),
    )
}

fn item(glyph: &str, name: &str, fg: Color, msg: StageMsg) -> Item {
    row((
        icon(glyph, fg.with_alpha(170), 14.),
        text(name).style(Style::new().set_text_style(
            label(12., FontWeight::MEDIUM, fg.with_alpha(230)).ellipsis(Ellipsis::End),
        )),
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .gap(10.)
            .align_items(AlignItems::Center)
            .padding(Edges::symmetric(9., 7.))
            .corner_radius(8.)
            .on_hover(move |s| s.bg_color(fg.with_alpha(16)))
            .transition(TransitionProperty::Background, 90., Curve::ease_out()),
    )
    .on_event(EventKind::Click, move |_| {
        Some(StageMsg::Pick(Box::new(msg.clone())))
    })
    .boxed()
}

fn separator(fg: Color) -> Item {
    spacer()
        .style(
            Style::new()
                .width(Size::Fill)
                .height(Size::px(1.))
                .flex_shrink(0.)
                .margin(Edges::symmetric(9., 5.))
                .bg_color(fg.with_alpha(20)),
        )
        .boxed()
}
