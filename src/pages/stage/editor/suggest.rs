//! Names the library already knows, offered while one is typed: the same one
//! picked again is spelled the same.

use std::{collections::HashMap, hash::Hash};

use crate::orchestra::{
    Orchestra,
    track::{Id, Song},
};

use super::Field;

/// How many are offered at once.
const SHOWN: usize = 5;

/// The library's names, those with the most tracks first.
#[derive(Debug, Default)]
pub struct Names {
    pub artists: Vec<String>,
    pub albums: Vec<String>,
    pub genres: Vec<String>,
}

impl Names {
    pub fn of(orchestra: &Orchestra) -> Names {
        let songs = || orchestra.collection.songs.values();
        let artist = |id: &Id| Some(orchestra.get_artist(id)?.name.clone());
        let album = |id: &Id| Some(orchestra.get_album(id)?.name.clone());
        let genre = |id: &Id| Some(orchestra.get_genre(id)?.name.clone());
        let artists = |song: &Song| song.artists.iter().filter_map(artist).collect::<Vec<_>>();
        let genres = |song: &Song| song.genres.iter().filter_map(genre).collect::<Vec<_>>();
        Names {
            artists: most_first(songs().flat_map(artists)),
            albums: most_first(songs().filter_map(|song| album(song.album.as_ref()?))),
            genres: most_first(songs().flat_map(genres)),
        }
    }

    /// Those that can go in `field`.
    fn for_field(&self, field: Field) -> &[String] {
        match field {
            Field::Artists | Field::AlbumArtist => &self.artists,
            Field::Album => &self.albums,
            Field::Genres => &self.genres,
            Field::Title | Field::Year | Field::Track | Field::Disc => &[],
        }
    }
}

/// Each of these once, the most frequent first.
fn most_first<T: Hash + Ord + Clone>(names: impl Iterator<Item = T>) -> Vec<T> {
    let mut counts: HashMap<T, usize> = HashMap::new();
    for name in names {
        *counts.entry(name).or_default() += 1;
    }
    let mut names: Vec<_> = counts.into_iter().collect();
    names.sort_by(|(a, n), (b, m)| m.cmp(n).then_with(|| a.cmp(b)));
    names.into_iter().map(|(name, _)| name).collect()
}

/// What is offered for the name being typed in a field.
#[derive(Clone, Debug)]
pub struct Suggestions {
    pub field: Field,
    pub names: Vec<String>,
    /// The one the arrows or the pointer are on.
    pub picked: Option<usize>,
    /// It is the pointer: about to be clicked, which first takes the focus
    /// away from the field.
    pointed: bool,
    /// Which of the field's names is typed, in one that holds several.
    part: usize,
}

#[derive(Clone, Copy, Debug)]
pub enum SuggestMsg {
    /// The arrows: to the next one, or the one before.
    Move(isize),
    PointAt(usize),
    PointAway(usize),
    Take(usize),
    /// The field is no longer typed in.
    Blur,
    Close,
}

impl Suggestions {
    /// What to offer once the text of `field` went from `before` to `now`.
    pub fn new(field: Field, before: &str, now: &str, known: &Names) -> Option<Suggestions> {
        let (part, typed, others) = if field.is_list() {
            // The name being typed is where the text changed.
            let same = before.bytes().zip(now.bytes()).take_while(|(a, b)| a == b);
            let part = now
                .bytes()
                .take(same.count())
                .filter(|b| *b == b';')
                .count();
            let mut parts: Vec<&str> = now.split(';').map(str::trim).collect();
            let typed = parts.remove(part);
            (part, typed, parts)
        } else {
            (0, now.trim(), Vec::new())
        };
        let names = matches(known.for_field(field), typed, &others);
        (!names.is_empty()).then_some(Suggestions {
            field,
            names,
            picked: None,
            pointed: false,
            part,
        })
    }

    /// Moves within them. Whether they stay.
    pub fn update(&mut self, msg: SuggestMsg) -> bool {
        match msg {
            SuggestMsg::Move(by) => {
                let count = self.names.len() as isize;
                let to = match self.picked {
                    Some(at) => at as isize + by,
                    None if by < 0 => count - 1,
                    None => 0,
                };
                self.picked = Some(to.rem_euclid(count) as usize);
            }
            SuggestMsg::PointAt(at) => {
                self.picked = Some(at);
                self.pointed = true;
            }
            // The next one may have been told first.
            SuggestMsg::PointAway(at) if self.picked == Some(at) => {
                self.picked = None;
                self.pointed = false;
            }
            SuggestMsg::PointAway(_) => {}
            SuggestMsg::Blur => return self.pointed,
            SuggestMsg::Take(_) | SuggestMsg::Close => return false,
        }
        true
    }

    /// `text` with the one at this index in place of what was typed.
    pub fn put_in(&self, text: &str, at: usize) -> Option<String> {
        let name = self.names.get(at)?;
        if !self.field.is_list() {
            return Some(name.clone());
        }
        let mut parts: Vec<&str> = text.split(';').map(str::trim).collect();
        *parts.get_mut(self.part)? = name;
        Some(parts.join("; "))
    }
}

/// The names that go with what is typed, but for `others`: those that begin
/// with it, then those with a word that does, then those that hold it.
fn matches(known: &[String], typed: &str, others: &[&str]) -> Vec<String> {
    if typed.is_empty() {
        return Vec::new();
    }
    let bare = letters(typed);
    // A name can be all signs, as "¥$" is.
    let plain = bare.is_empty();
    let read = |s: &str| if plain { s.to_lowercase() } else { letters(s) };
    let typed_as = if plain { typed.to_lowercase() } else { bare };

    let rank = |name: &str| {
        let starts = |s: &str| read(s).starts_with(&typed_as);
        let mut words = name.match_indices(' ').map(|(i, _)| &name[i + 1..]);
        if starts(name) {
            Some(0)
        } else if words.any(starts) {
            Some(1)
        } else {
            read(name).contains(&typed_as).then_some(2)
        }
    };
    let mut found: Vec<(i32, &String)> = known
        .iter()
        .filter(|name| *name != typed && !others.contains(&name.as_str()))
        .filter_map(|name| Some((rank(name)?, name)))
        .collect();
    // Stable: among equals, the most frequent stays first.
    found.sort_by_key(|(rank, _)| *rank);
    found
        .into_iter()
        .take(SHOWN)
        .map(|(_, name)| name.clone())
        .collect()
}

/// A name without its case, spaces and signs: "hiphop" finds "Hip-Hop".
fn letters(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known() -> Names {
        let genres = ["Trap", "Hip-Hop", "Jazz Rap", "Rap", "K-Pop", "Pop"];
        Names {
            genres: genres.map(String::from).to_vec(),
            artists: vec!["¥$".into(), "Tyler, The Creator".into()],
            ..Default::default()
        }
    }

    fn offered(field: Field, before: &str, now: &str) -> Vec<String> {
        Suggestions::new(field, before, now, &known()).map_or(vec![], |s| s.names)
    }

    #[test]
    fn the_closest_come_first() {
        assert_eq!(
            offered(Field::Genres, "", "rap"),
            ["Rap", "Jazz Rap", "Trap"]
        );
        assert_eq!(offered(Field::Genres, "", "hiph"), ["Hip-Hop"]);
        assert_eq!(
            offered(Field::Artists, "", "the cr"),
            ["Tyler, The Creator"]
        );
        assert_eq!(offered(Field::Artists, "", "¥"), ["¥$"]);
        assert!(offered(Field::Genres, "", " ").is_empty());
        assert!(offered(Field::Title, "", "rap").is_empty());
        assert!(offered(Field::Genres, "Po", "K-Pop").is_empty());
    }

    #[test]
    fn it_completes_the_name_being_typed() {
        let names = known();
        let text = "Rap; ja; Pop";
        let s = Suggestions::new(Field::Genres, "Rap; j; Pop", text, &names).unwrap();
        assert_eq!(s.names, ["Jazz Rap"]);
        assert_eq!(s.put_in(text, 0).unwrap(), "Rap; Jazz Rap; Pop");
        // What is already there is not offered again.
        assert_eq!(
            offered(Field::Genres, "Rap; ra", "Rap; rap"),
            ["Jazz Rap", "Trap"]
        );

        let s = Suggestions::new(Field::Artists, "ty", "tyl", &names).unwrap();
        assert_eq!(s.put_in("tyl", 0).unwrap(), "Tyler, The Creator");
    }

    #[test]
    fn the_arrows_go_round_and_a_click_is_waited_for() {
        let mut s = Suggestions::new(Field::Genres, "", "rap", &known()).unwrap();
        assert!(s.update(SuggestMsg::Move(-1)));
        assert_eq!(s.picked, Some(2));
        s.update(SuggestMsg::Move(1));
        assert_eq!(s.picked, Some(0));
        assert!(!s.update(SuggestMsg::Blur));

        s.update(SuggestMsg::PointAt(1));
        s.update(SuggestMsg::PointAway(0));
        assert_eq!(s.picked, Some(1));
        assert!(s.update(SuggestMsg::Blur));
    }
}
