//! The tag editor, opened from the menu of a track or an album. Nothing is
//! written until Save, and then only the fields that were changed.

mod suggest;

use std::{path::PathBuf, sync::Arc};

use mtk::{
    AlignItems, BoxShadow, Color, Edges, Ellipsis, Overflow, PointerEvents, PositionStrategy, Size,
    Style, TextStyle, TransitionProperty,
    animation::Curve,
    text_property::FontWeight,
    ui::{
        EventKind, KeyEventContext, View, ViewAdaptExt, ViewEventExt, ViewStyleExt,
        keyed::{keyed, keyed_sequence},
        widgets::{column, input_text, row, spacer, text},
    },
    winit::keyboard::{Key, NamedKey},
};

pub use self::suggest::SuggestMsg;
use self::suggest::{Names, Suggestions};
use super::{InterVariable, StageMsg, StageState, isles::album_songs, label, menu::Subject};
use crate::{
    orchestra::{
        Orchestra,
        tags::{self, Edit, Tags},
        track::Song,
    },
    pages::Theme,
};

const WIDTH: f32 = 440.;
const NAMES: f32 = 96.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    Title,
    Artists,
    Album,
    AlbumArtist,
    Genres,
    Year,
    Track,
    Disc,
}

impl Field {
    const OF_A_TRACK: [Field; 8] = [
        Field::Title,
        Field::Artists,
        Field::Album,
        Field::AlbumArtist,
        Field::Genres,
        Field::Year,
        Field::Track,
        Field::Disc,
    ];
    /// Those that are the same for all the tracks of an album.
    const OF_AN_ALBUM: [Field; 4] = [Field::Album, Field::AlbumArtist, Field::Genres, Field::Year];

    fn name(self) -> &'static str {
        match self {
            Field::Title => "Title",
            Field::Artists => "Artists",
            Field::Album => "Album",
            Field::AlbumArtist => "Album artist",
            Field::Genres => "Genres",
            Field::Year => "Year",
            Field::Track => "Track",
            Field::Disc => "Disc",
        }
    }

    /// Whether it holds several names, with a `;` between them.
    fn is_list(self) -> bool {
        matches!(self, Field::Artists | Field::Genres)
    }

    /// What a file says, as it is typed.
    fn of(self, tags: &Tags) -> String {
        let number = |n: u32| if n == 0 { String::new() } else { n.to_string() };
        match self {
            Field::Title => tags.title.clone(),
            Field::Artists => tags.artists.join("; "),
            Field::Album => tags.album.clone(),
            Field::AlbumArtist => tags.album_artist.clone(),
            Field::Genres => tags.genres.join("; "),
            Field::Year => number(tags.year.into()),
            Field::Track => number(tags.track),
            Field::Disc => number(tags.disc),
        }
    }
}

/// A field of the form.
#[derive(Clone, Debug)]
struct Entry {
    field: Field,
    text: String,
    /// What it held when it was opened.
    was: String,
    /// The tracks do not agree on it: it is left empty, and each keeps its
    /// own unless something is typed.
    mixed: bool,
}

impl Entry {
    fn changed(&self) -> bool {
        self.text.trim() != self.was
    }

    /// Zero when it is empty, `None` when it is not a number that fits.
    fn number(&self, max: u32) -> Option<u32> {
        match self.text.trim() {
            "" => Some(0),
            n => n.parse().ok().filter(|n| (1..=max).contains(n)),
        }
    }

    fn list(&self) -> Vec<String> {
        let parts = self.text.split(';').map(str::trim);
        parts.filter(|p| !p.is_empty()).map(String::from).collect()
    }

    /// Puts what was typed in `edit`, or says what is wrong with it.
    fn put_in(&self, edit: &mut Edit) -> Result<(), &'static str> {
        let text = || Some(self.text.trim().to_string());
        match self.field {
            Field::Title => edit.title = text(),
            Field::Artists => edit.artists = Some(self.list()),
            Field::Album => edit.album = text(),
            Field::AlbumArtist => edit.album_artist = text(),
            Field::Genres => edit.genres = Some(self.list()),
            Field::Year => {
                let year = self.number(9999).ok_or("A year, like 2024")?;
                edit.year = Some(year as u16);
            }
            Field::Track => edit.track = Some(self.number(9999).ok_or("A number, like 7")?),
            Field::Disc => edit.disc = Some(self.number(9999).ok_or("A number, like 1")?),
        }
        Ok(())
    }
}

/// What is to be edited, before its files are read.
pub struct Request {
    title: String,
    fields: &'static [Field],
    /// Each file, and its artists as the library tells them apart: a file may
    /// hold them all in one line.
    files: Vec<(PathBuf, Vec<String>)>,
    names: Names,
}

impl Request {
    pub fn new(of: Subject, orchestra: &Orchestra) -> Option<Request> {
        let file = |song: &Song| {
            let artists = song
                .artists
                .iter()
                .filter_map(|id| orchestra.get_artist(id));
            let artists = artists.map(|a| a.name.clone()).collect();
            (song.file_path.clone(), artists)
        };
        match of {
            Subject::Track(id) => {
                let song = orchestra.get_song(&id)?;
                Some(Request {
                    title: song.title.clone(),
                    fields: &Field::OF_A_TRACK,
                    files: vec![file(song)],
                    names: Names::of(orchestra),
                })
            }
            Subject::Album(id) => {
                let album = orchestra.get_album(&id)?;
                let songs = album_songs(album, orchestra);
                Some(Request {
                    title: album.name.clone(),
                    fields: &Field::OF_AN_ALBUM,
                    files: songs.into_iter().map(file).collect(),
                    names: Names::of(orchestra),
                })
            }
            Subject::Queued(..) | Subject::Artist(_) | Subject::Genre(_) => None,
        }
    }

    /// Reads the files, which can take a while.
    pub fn read(self) -> Editor {
        let mut files = Vec::new();
        let mut read = Vec::new();
        let mut failed = Vec::new();
        for (path, artists) in self.files {
            match tags::read(&path) {
                Ok(tags) => {
                    read.push(Tags { artists, ..tags });
                    files.push(path);
                }
                Err(e) => failed.push((path, tags::reason(&*e))),
            }
        }
        let mut editor = Editor::new(self.title, self.fields, files, &read, failed);
        editor.names = Arc::new(self.names);
        editor
    }
}

/// The form, and the files it is for.
#[derive(Clone, Debug)]
pub struct Editor {
    title: String,
    files: Vec<PathBuf>,
    entries: Vec<Entry>,
    saving: bool,
    /// The files that could not be read or written, and why.
    failed: Vec<(PathBuf, String)>,
    /// The names to suggest from.
    names: Arc<Names>,
    suggestions: Option<Suggestions>,
}

impl Editor {
    fn new(
        title: String,
        fields: &[Field],
        files: Vec<PathBuf>,
        read: &[Tags],
        failed: Vec<(PathBuf, String)>,
    ) -> Editor {
        let entries = fields.iter().map(|&field| {
            let mut all = read.iter().map(|tags| field.of(tags));
            let first = all.next().unwrap_or_default();
            let mixed = all.any(|other| other != first);
            let was = if mixed { String::new() } else { first };
            Entry {
                field,
                text: was.clone(),
                was,
                mixed,
            }
        });
        Editor {
            title,
            files,
            entries: entries.collect(),
            saving: false,
            failed,
            names: Arc::default(),
            suggestions: None,
        }
    }

    pub fn is_saving(&self) -> bool {
        self.saving
    }

    pub fn set(&mut self, field: Field, text: String) {
        if self.saving {
            return;
        }
        if let Some(entry) = self.entries.iter_mut().find(|e| e.field == field) {
            self.suggestions = Suggestions::new(field, &entry.text, &text, &self.names);
            entry.text = text;
        }
    }

    pub fn is_suggesting(&self) -> bool {
        self.suggestions.is_some()
    }

    pub fn suggest(&mut self, msg: SuggestMsg) {
        let Some(suggestions) = &mut self.suggestions else {
            return;
        };
        if let SuggestMsg::Take(at) = msg {
            let field = suggestions.field;
            let entry = self.entries.iter_mut().find(|e| e.field == field);
            if let Some(entry) = entry
                && let Some(text) = suggestions.put_in(&entry.text, at)
            {
                entry.text = text;
            }
        }
        if !suggestions.update(msg) {
            self.suggestions = None;
        }
    }

    /// What a key does to the suggestions.
    fn suggest_on(&self, key: &KeyEventContext) -> Option<SuggestMsg> {
        let picked = self.suggestions.as_ref()?.picked;
        match key.logical_key.as_ref() {
            Key::Named(NamedKey::ArrowDown) => Some(SuggestMsg::Move(1)),
            Key::Named(NamedKey::ArrowUp) => Some(SuggestMsg::Move(-1)),
            Key::Named(NamedKey::Enter) => picked.map(SuggestMsg::Take),
            // It goes on to the next field, too.
            Key::Named(NamedKey::Tab) => Some(picked.map_or(SuggestMsg::Close, SuggestMsg::Take)),
            _ => None,
        }
    }

    /// What Save would write: `None` if nothing changed, or if a field is not
    /// right.
    fn edit(&self) -> Option<Edit> {
        let mut edit = Edit::default();
        for entry in self.entries.iter().filter(|e| e.changed()) {
            entry.put_in(&mut edit).ok()?;
        }
        (edit != Edit::default() && !self.files.is_empty()).then_some(edit)
    }

    /// Starts saving: the files to write, and what in them.
    pub fn save(&mut self) -> Option<(Vec<PathBuf>, Edit)> {
        if self.saving {
            return None;
        }
        let edit = self.edit()?;
        self.saving = true;
        self.suggestions = None;
        self.failed.clear();
        Some((self.files.clone(), edit))
    }

    /// It is done but for these files, which Save then tries again. Whether
    /// there is nothing left to do.
    pub fn saved(&mut self, failed: Vec<(PathBuf, String)>) -> bool {
        self.saving = false;
        self.files = failed.iter().map(|(path, _)| path.clone()).collect();
        self.failed = failed;
        self.failed.is_empty()
    }
}

/// The text of `field`, for its input.
fn text_of(state: &StageState, field: Field) -> &String {
    static NONE: String = String::new();
    let entries = state.editor.as_ref().map(|e| &e.entries);
    entries
        .and_then(|entries| entries.iter().find(|e| e.field == field))
        .map_or(&NONE, |entry| &entry.text)
}

/// The panel. It keeps what it was for while it fades out.
pub(super) fn panel(
    editor: Option<&Editor>,
    theme: Theme,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let fg = theme.fg();
    let title = editor.map_or(String::new(), |e| e.title.clone());
    let about = editor.map_or(String::new(), about);
    let entries = editor.map_or(&[][..], |e| &e.entries);
    let has_lists = entries.iter().any(|e| e.field.is_list());
    let saving = editor.is_some_and(|e| e.saving);
    let ready = !saving && editor.is_some_and(|e| e.edit().is_some());

    let rows = keyed_sequence(entries.iter().map(|entry| {
        let suggestions = editor.and_then(|e| e.suggestions.as_ref());
        let suggestions = suggestions.filter(|s| s.field == entry.field);
        keyed(entry.field, entry_row(entry, suggestions, theme))
    }));
    let small = move |alpha| label(11., FontWeight::NORMAL, fg.with_alpha(alpha));
    let failed = keyed_sequence(editor.map_or(&[][..], |e| &e.failed).iter().take(4).map(
        |(path, why)| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let line = text(format!("{name}: {why}")).style(
                Style::new()
                    .width(Size::Fill)
                    .set_text_style(small(200).wrap(true)),
            );
            keyed(path.clone(), line)
        },
    ));

    column((
        column((
            text(title).style(
                Style::new()
                    .width(Size::Fill)
                    .set_text_style(label(15., FontWeight::SEMI_BOLD, fg).ellipsis(Ellipsis::End)),
            ),
            text(about).style(Style::new().set_text_style(small(130))),
        ))
        .style(Style::new().width(Size::Fill).gap(2.)),
        column(rows).style(Style::new().width(Size::Fill).gap(8.)),
        has_lists.then(|| {
            text("Put a ; between one and the next, if there are several.").style(
                Style::new()
                    .padding(Edges::all(0.).left(NAMES + 10.))
                    .set_text_style(small(120)),
            )
        }),
        column(failed).style(Style::new().width(Size::Fill).gap(2.)),
        row((
            spacer().style(Style::new().width(Size::Fill)),
            button(
                "Cancel",
                !saving,
                false,
                fg,
                theme.bg(),
                StageMsg::CloseEditor,
            ),
            button(
                if saving { "Saving…" } else { "Save" },
                ready,
                true,
                fg,
                theme.bg(),
                StageMsg::SaveTags,
            ),
        ))
        .style(
            Style::new()
                .width(Size::Fill)
                .gap(8.)
                .align_items(AlignItems::Center),
        ),
    ))
    .style(
        Style::new()
            .width(Size::px(WIDTH))
            .padding(Edges::all(18.))
            .gap(14.)
            .bg_color(theme.bg())
            .border(1., theme.border())
            .corner_radius(14.)
            .pointer_events(PointerEvents::Auto),
    )
    // From the whole panel: Tab has left the field by the time it is told.
    .on_global_key_down(|state: &StageState, key| {
        let msg = state.editor.as_ref()?.suggest_on(&key)?;
        Some(StageMsg::Suggest(msg))
    })
}

/// What Save applies to, or how the last one went.
fn about(editor: &Editor) -> String {
    let count = |n| super::isles::plural(n, "track");
    match editor.failed.len() {
        0 if editor.files.len() == 1 => "Changes this file".into(),
        0 => format!("Changes all {}", count(editor.files.len())),
        n => format!("{} could not be changed", count(n)),
    }
}

fn entry_row(
    entry: &Entry,
    suggestions: Option<&Suggestions>,
    theme: Theme,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let fg = theme.fg();
    let field = entry.field;
    let wrong = entry
        .changed()
        .then(|| entry.put_in(&mut Edit::default()).err())
        .flatten();
    let edge = if wrong.is_some() {
        mtk::rgba!(220, 60, 60, 255)
    } else {
        theme.slot_edge()
    };

    let input = input_text()
        .placeholder(if entry.mixed { "Several values" } else { "" })
        .style(
            Style::new()
                .width(Size::Fill)
                .flex_shrink(1.)
                .height(Size::px(30.))
                .padding(Edges::symmetric(10., 0.))
                .corner_radius(8.)
                .bg_color(fg.with_alpha(10))
                .border(1., edge.with_alpha(if wrong.is_some() { 255 } else { 0 }))
                .overflow(Overflow::Hidden)
                .set_text_style(
                    TextStyle::new()
                        .font_size(13.)
                        .font_family(InterVariable.name())
                        .color(fg),
                )
                .on_focus(move |s| s.border(1., edge)),
        )
        .adapt(lens(move |state| text_of(state, field)), move |text| {
            StageMsg::EditField(field, text)
        })
        .on_focus_lost(|_| Some(StageMsg::Suggest(SuggestMsg::Blur)));
    let input = column((input, suggestions.map(|s| suggestion_list(s, theme))))
        .style(Style::new().width(Size::Fill).flex_shrink(1.));
    let hint = wrong.map(|hint| {
        text(hint).style(Style::new().flex_shrink(0.).set_text_style(label(
            11.,
            FontWeight::NORMAL,
            edge,
        )))
    });

    row((
        text(field.name()).style(
            Style::new()
                .width(Size::px(NAMES))
                .flex_shrink(0.)
                .set_text_style(label(12., FontWeight::MEDIUM, fg.with_alpha(160))),
        ),
        input,
        hint,
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .gap(10.)
            .align_items(AlignItems::Center),
    )
}

/// The suggestions, over what is under the field.
fn suggestion_list(
    suggestions: &Suggestions,
    theme: Theme,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let fg = theme.fg();
    let suggest = |msg| Some(StageMsg::Suggest(msg));
    let names = suggestions.names.iter().enumerate().map(|(i, name)| {
        let picked = suggestions.picked == Some(i);
        let item = text(name)
            .style(
                Style::new()
                    .width(Size::Fill)
                    .padding(Edges::symmetric(9., 6.))
                    .corner_radius(7.)
                    .bg_color(fg.with_alpha(if picked { 18 } else { 0 }))
                    .set_text_style(
                        label(12., FontWeight::MEDIUM, fg.with_alpha(230)).ellipsis(Ellipsis::End),
                    ),
            )
            .on_event(EventKind::HoverIn, move |_| suggest(SuggestMsg::PointAt(i)))
            .on_event(EventKind::HoverOut, move |_| {
                suggest(SuggestMsg::PointAway(i))
            })
            .on_event(EventKind::Press, move |_| suggest(SuggestMsg::Take(i)));
        keyed(i, item)
    });
    column(keyed_sequence(names)).style(
        Style::new()
            .position(PositionStrategy::absolute().top(34.).left(0.))
            .width(Size::percent(1.))
            .padding(Edges::all(4.))
            .bg_color(theme.bg())
            .border(1., theme.border())
            .corner_radius(10.)
            .box_shadow(
                BoxShadow::new(mtk::rgba!(0, 0, 0, 60))
                    .offset(0., 8.)
                    .blur(24.),
            )
            // Over the modal, which is at 9000.
            .z_index(9010)
            .pointer_events(PointerEvents::Auto),
    )
}

/// Tells the compiler what this closure lends.
fn lens<F: Fn(&StageState) -> &String>(f: F) -> F {
    f
}

fn button(
    word: &str,
    on: bool,
    main: bool,
    fg: Color,
    bg: Color,
    msg: StageMsg,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let (ink, fill, hover) = if main {
        (bg, fg, fg.with_alpha(210))
    } else {
        (fg, fg.with_alpha(14), fg.with_alpha(26))
    };
    text(word)
        .style(
            Style::new()
                .padding(Edges::symmetric(16., 7.))
                .corner_radius(99.)
                .bg_color(fill)
                .opacity(if on { 1. } else { 0.35 })
                .on_hover(move |s| if on { s.bg_color(hover) } else { s })
                .transition(TransitionProperty::Background, 120., Curve::ease_out())
                .set_text_style(label(12., FontWeight::SEMI_BOLD, ink)),
        )
        .on_event(EventKind::Click, move |_| on.then(|| msg.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(genres: &[&str], year: u16) -> Tags {
        Tags {
            album: "Album".into(),
            genres: genres.iter().map(|g| g.to_string()).collect(),
            year,
            ..Default::default()
        }
    }

    fn album(read: &[Tags]) -> Editor {
        let files = (0..read.len()).map(|i| format!("{i}").into()).collect();
        Editor::new("Album".into(), &Field::OF_AN_ALBUM, files, read, vec![])
    }

    #[test]
    fn only_what_changed_is_written() {
        let mut editor = album(&[tags(&["Jazz"], 2020), tags(&["Soul"], 2020)]);
        assert!(editor.save().is_none(), "nothing changed");

        editor.set(Field::Genres, " Hip-Hop ; R&B;; ".into());
        let (files, edit) = editor.save().unwrap();
        assert_eq!(files.len(), 2);
        let genres = Some(vec!["Hip-Hop".into(), "R&B".into()]);
        let asked = Edit {
            genres,
            ..Default::default()
        };
        assert_eq!(edit, asked);
        assert!(editor.save().is_none(), "it is already saving");
    }

    #[test]
    fn tracks_that_differ_keep_their_own() {
        let mut editor = album(&[tags(&["Jazz"], 2020), tags(&["Soul"], 2021)]);
        let mixed = |e: &Editor| e.entries.iter().filter(|e| e.mixed).count();
        assert_eq!(mixed(&editor), 2);
        editor.set(Field::Year, "2022".into());
        editor.set(Field::Year, "".into());
        assert!(editor.edit().is_none());
    }

    #[test]
    fn a_wrong_number_is_not_saved() {
        let mut editor = album(&[tags(&[], 2020)]);
        for wrong in ["20x", "-3", "0", "99999"] {
            editor.set(Field::Year, wrong.into());
            assert!(editor.edit().is_none(), "{wrong}");
        }
        editor.set(Field::Year, "".into());
        assert_eq!(editor.edit().unwrap().year, Some(0));
    }

    #[test]
    fn what_failed_is_tried_again_alone() {
        let mut editor = album(&[tags(&[], 0), tags(&[], 0)]);
        editor.set(Field::Year, "1999".into());
        editor.save().unwrap();
        assert!(!editor.saved(vec![("1".into(), "no room".into())]));
        let (files, _) = editor.save().unwrap();
        assert_eq!(files, [PathBuf::from("1")]);
        assert!(editor.saved(vec![]));
    }
}
