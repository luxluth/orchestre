use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use mtk::{
    Color, Edges, JustifyContent, ObjectFit, Overflow, Size, Style, TransitionProperty,
    animation::Curve,
    text_property::FontWeight,
    ui::{
        BoxedViewExt, EventKind, ViewEventExt, ViewStyleExt,
        keyed::{keyed, keyed_sequence},
        memoize::memoize,
        widgets::{async_image, column, container, row, spacer, text, virtual_list_count},
    },
};

use super::{
    Body, Library, Room, StageData,
    common::{album_art, cell, hit, hit_genre, note, scrollbar, style_text},
};
use crate::{
    orchestra::{
        Orchestra,
        track::{Album, Genre, Id},
    },
    pages::{
        player::FLIGHT,
        stage::{
            IsleKind, StageMsg,
            menu::{Subject, with_menu},
        },
    },
};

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
    /// A genre, or the albums without one.
    Genre(Option<Id>),
    /// Ends a row early, so that the next group starts on its own row; its
    /// place in the grid tells it from the others.
    Gap(usize),
}

pub(super) fn meta(query: &str, data: &StageData) -> String {
    let library = data.library.get();
    if query.trim().is_empty() {
        return library.albums.len().to_string();
    }
    albums_matching(query, &library).len().to_string()
}

/// Every album matching the search, as a grid of covers sized to the isle:
/// by name, by year, by artist and by genre (each group opened by a tile with its
/// name), or by the color of the cover. Clicking one opens it.
pub(super) fn body(room: Room, by: u8, query: &str, data: &StageData) -> Body {
    let params = (by, query.to_string(), room.w, room.fg, room.id);
    let data = data.clone();
    memoize(params, move |(by, query, w, fg, from)| {
        let (by, w, fg, from) = (*by, *w, *fg, *from);
        let library = data.library.get();
        let orch = library.orchestra.clone();
        // Only the order by plays depends on them.
        let listening = (by == 5).then(|| data.listening.get());
        let plays_of = |a: &Album| listening.as_ref().map_or(0, |l| l.plays_of(&a.songs));
        let mut albums = albums_matching(query, &library);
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
            4 => albums.sort_by_cached_key(|a| {
                let (_, tint) = album_art(Some(a), &orch, fg);
                hue_key(tint)
            }),
            5 => albums
                .sort_by_cached_key(|a| (std::cmp::Reverse(plays_of(a)), a.name.to_lowercase())),
            _ => albums.sort_by_cached_key(|a| a.name.to_lowercase()),
        }
        // Under each cover, its plays when ordered by them, else its artist.
        let plays: Option<Arc<HashMap<Id, u32>>> =
            (by == 5).then(|| Arc::new(albums.iter().map(|a| (a.id, plays_of(a))).collect()));

        // Lay the tiles out, a group starting on a fresh row with its label.
        let mut tiles: Vec<Tile> = Vec::with_capacity(albums.len() + 16);
        let mut last: Option<Tile> = None;
        let placed: Vec<(Option<Tile>, &Album)> = match by {
            1 => heads(&albums, |a| Some(Tile::Year(year(a)))),
            2 => heads(&albums, |a| a.artist.map(Tile::Artist)),
            3 => by_genre(&albums, &orch),
            _ => heads(&albums, |_| None),
        };
        for (head, a) in placed {
            let new_group = match (head, last) {
                (Some(Tile::Year(y)), Some(Tile::Year(l))) => y != l,
                (Some(Tile::Artist(x)), Some(Tile::Artist(l))) => x != l,
                (Some(Tile::Genre(x)), Some(Tile::Genre(l))) => x != l,
                (Some(_), _) => true,
                (None, _) => false,
            };
            if new_group {
                while !tiles.len().is_multiple_of(per_row) {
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
                        let artist = match &plays {
                            Some(plays) => match plays.get(&id).copied().unwrap_or(0) {
                                1 => "1 play".to_string(),
                                n => format!("{n} plays"),
                            },
                            None => album
                                .and_then(|a| a.artist)
                                .and_then(|id| orch.get_artist(&id))
                                .map_or(String::new(), |a| a.name.clone()),
                        };
                        let (path, tint) = album_art(album, &orch, fg);
                        let tile = column((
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
                        });
                        with_menu(tile, Subject::Album(id), from).boxed()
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
                        let tile = group_tile(
                            &name,
                            Some(StageMsg::Open {
                                kind: IsleKind::Artist(id),
                                from,
                            }),
                            side,
                            fg,
                        );
                        with_menu(tile, Subject::Artist(id), from).boxed()
                    }
                    Tile::Genre(None) => group_tile("No genre", None, side, fg),
                    Tile::Genre(Some(id)) => {
                        let name = orch.get_genre(&id).map_or("", |g| g.name.as_str());
                        let open = StageMsg::Open {
                            kind: IsleKind::Genre(id),
                            from,
                        };
                        let tile = group_tile(name, Some(open), side, fg);
                        with_menu(tile, Subject::Genre(id), from).boxed()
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
    })
    .boxed()
}

/// Each album with the tile of the group it is in.
fn heads<'a>(
    albums: &[&'a Album],
    head: impl Fn(&Album) -> Option<Tile>,
) -> Vec<(Option<Tile>, &'a Album)> {
    albums.iter().map(|a| (head(a), *a)).collect()
}

/// The albums under each of their genres, by the genre's name, then those
/// without one.
fn by_genre<'a>(albums: &[&'a Album], orch: &Orchestra) -> Vec<(Option<Tile>, &'a Album)> {
    let mut genres: Vec<&Genre> = albums
        .iter()
        .flat_map(|a| &a.genres)
        .collect::<HashSet<_>>()
        .into_iter()
        .filter_map(|id| orch.get_genre(id))
        .collect();
    genres.sort_by_cached_key(|g| g.name.to_lowercase());

    let mut placed = Vec::with_capacity(albums.len());
    for genre in genres {
        let of_it = albums.iter().filter(|a| a.genres.contains(&genre.id));
        placed.extend(of_it.map(|a| (Some(Tile::Genre(Some(genre.id))), *a)));
    }
    let without = albums.iter().filter(|a| a.genres.is_empty());
    placed.extend(without.map(|a| (Some(Tile::Genre(None)), *a)));
    placed
}

/// The tile that opens a group in the albums grid: its name, large, in a
/// cover-sized square. An artist's or a genre's
/// opens it.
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
    let (r, g, b) = (c.r / 255., c.g / 255., c.b / 255.);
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

fn albums_matching<'a>(query: &str, library: &'a Library) -> Vec<&'a Album> {
    let orch = &library.orchestra;
    let q = query.trim().to_lowercase();
    library
        .albums
        .iter()
        .filter_map(|id| orch.get_album(id))
        .filter(|a| {
            q.is_empty()
                || hit(&q, &a.name)
                || hit_genre(&q, &a.genres, orch)
                || a.artist
                    .and_then(|id| orch.get_artist(&id))
                    .is_some_and(|ar| hit(&q, &ar.name))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_album_is_under_each_of_its_genres() {
        let mut orch = Orchestra::new();
        let id = |s: &str| Id::from_bytes(s);
        for name in ["Rock", "Jazz"] {
            let genre = Genre {
                id: id(name),
                name: name.into(),
            };
            orch.collection.genres.insert(genre.id, genre);
        }
        let album = |name: &str, genres: &[&str]| {
            let mut album = Album::new(id(name));
            album.genres = genres.iter().map(|g| id(g)).collect();
            album
        };
        let (a, b, c) = (
            album("a", &[]),
            album("b", &["Rock", "Jazz"]),
            album("c", &["Rock"]),
        );
        let placed: Vec<(Option<Id>, Id)> = by_genre(&[&a, &b, &c], &orch)
            .into_iter()
            .map(|(head, album)| match head {
                Some(Tile::Genre(genre)) => (genre, album.id),
                _ => unreachable!(),
            })
            .collect();
        let (rock, jazz) = (Some(id("Rock")), Some(id("Jazz")));
        assert_eq!(
            placed,
            [(jazz, b.id), (rock, b.id), (rock, c.id), (None, a.id)]
        );
    }
}
