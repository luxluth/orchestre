use std::{collections::HashMap, sync::Arc};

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
    Body, Room, StageData, color_bits,
    common::{album_art, cell, hit, note, scrollbar, style_text},
};
use crate::{
    orchestra::{
        Orchestra,
        track::{Album, Id},
    },
    pages::{
        player::FLIGHT,
        stage::{IsleKind, StageMsg},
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
    /// Ends a row early, so that the next group starts on its own row; its
    /// place in the grid tells it from the others.
    Gap(usize),
}

pub(super) fn meta(query: &str, data: &StageData) -> String {
    if query.trim().is_empty() {
        return data.albums.len().to_string();
    }
    albums_matching(query, &data.albums, data.orchestra)
        .len()
        .to_string()
}

/// Every album matching the search, as a grid of covers sized to the isle:
/// by name, by year and by artist (each group opened by a tile with its
/// name), or by the color of the cover. Clicking one opens it.
pub(super) fn body(room: Room, by: u8, query: &str, data: &StageData) -> Body {
    let key = (
        data.library_rev,
        (by == 4).then_some(data.listening_rev),
        by,
        query.to_string(),
        room.w.to_bits(),
        color_bits(room.fg),
        room.id,
    );
    let orch = data.orchestra.clone();
    let album_ids = data.albums.clone();
    let listening = data.listening.clone();
    let query = query.to_string();

    memoize(key, move |_| {
        let Room {
            w, fg, id: from, ..
        } = room;
        let orch = orch.clone();
        let mut albums = albums_matching(&query, &album_ids, &orch);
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
            4 => albums.sort_by_cached_key(|a| {
                (
                    std::cmp::Reverse(listening.plays_of(&a.songs)),
                    a.name.to_lowercase(),
                )
            }),
            _ => albums.sort_by_cached_key(|a| a.name.to_lowercase()),
        }
        // Under each cover, its plays when ordered by them, else its artist.
        let plays: Option<Arc<HashMap<Id, u32>>> = (by == 4).then(|| {
            Arc::new(
                albums
                    .iter()
                    .map(|a| (a.id, listening.plays_of(&a.songs)))
                    .collect(),
            )
        });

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
    })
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

fn albums_matching<'a>(query: &str, album_ids: &[Id], orch: &'a Orchestra) -> Vec<&'a Album> {
    let q = query.trim().to_lowercase();
    album_ids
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
