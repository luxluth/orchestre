//! The lyrics of a track, on a page of their own in its form.

use std::path::{Path, PathBuf};

use mtk::{
    Color, Edges, Ellipsis, JustifyContent, LineHeight, Size, Style, TextStyle, TransitionProperty,
    animation::Curve,
    text_property::FontWeight,
    ui::{
        EventKind, View, ViewAdaptExt, ViewEventExt, ViewStyleExt,
        widgets::{column, row, text, text_area},
    },
};

use super::{FOCUS_RING, InterVariable, StageMsg, StageState, label, lens};
use crate::{
    orchestra::{lyrics::Lyrics, tags::NewLyrics, track::Id},
    pages::Theme,
};

const HEIGHT: f32 = 300.;

#[derive(Clone, Debug)]
pub(super) struct LyricsForm {
    /// Whether its page is the one shown.
    pub shown: bool,
    /// The file beside the song they come from, rather than its tags.
    file: Option<PathBuf>,
    text: String,
    was: String,
}

#[derive(Clone, Debug)]
pub enum LyricsMsg {
    Show(bool),
    Edit(String),
}

impl LyricsForm {
    /// Those shown for the song at `path`, which has `tagged` in its tags.
    pub fn read(path: &Path, tagged: &str) -> LyricsForm {
        let (file, text) = match Lyrics::file_of(path) {
            Some((file, text)) => (Some(file), text),
            None => (None, tagged.to_string()),
        };
        let text = text.replace("\r\n", "\n").trim_end().to_string();
        LyricsForm {
            shown: false,
            file,
            was: text.clone(),
            text,
        }
    }

    pub fn update(&mut self, msg: LyricsMsg) {
        match msg {
            LyricsMsg::Show(shown) => self.shown = shown,
            LyricsMsg::Edit(text) => self.text = text,
        }
    }

    /// What to write, if they were changed.
    pub fn edit(&self) -> Option<NewLyrics> {
        let text = self.text.trim_end();
        (text != self.was).then(|| NewLyrics {
            file: self.file.clone(),
            text: text.to_string(),
        })
    }

    fn origin(&self) -> String {
        match self.file.as_ref().and_then(|file| file.file_name()) {
            Some(name) => format!("In {}", name.to_string_lossy()),
            None => "In the tags of the file".into(),
        }
    }

    /// What the player makes of them.
    fn kind(&self) -> &'static str {
        match Lyrics::parse(Id::Unresolved, &self.text) {
            Some(lyrics) if lyrics.synced => "follow the song",
            Some(_) => "[01:23.45] before a line times it",
            None => "none",
        }
    }
}

/// Goes from the tags to the lyrics and back.
pub(super) fn tabs(
    form: &LyricsForm,
    fg: Color,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let tab = |name: &str, shows: bool| {
        let on = form.shown == shows;
        text(name)
            .style(
                Style::new()
                    .padding(Edges::symmetric(12., 5.))
                    .corner_radius(99.)
                    .bg_color(fg.with_alpha(if on { 22 } else { 0 }))
                    .on_hover(move |s| if on { s } else { s.bg_color(fg.with_alpha(10)) })
                    .transition(TransitionProperty::Background, 120., Curve::ease_out())
                    .set_text_style(label(
                        12.,
                        FontWeight::MEDIUM,
                        fg.with_alpha(if on { 255 } else { 140 }),
                    )),
            )
            .on_event(EventKind::Click, move |_| {
                Some(StageMsg::EditLyrics(LyricsMsg::Show(shows)))
            })
    };
    row((tab("Tags", false), tab("Lyrics", true))).style(Style::new().gap(4.))
}

pub(super) fn page(
    form: &LyricsForm,
    theme: Theme,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let fg = theme.fg();
    let small = |alpha| label(11., FontWeight::NORMAL, fg.with_alpha(alpha));
    let area = text_area()
        .style(
            Style::new()
                .width(Size::Fill)
                .height(Size::px(HEIGHT))
                .padding(Edges::symmetric(12., 10.))
                .corner_radius(9.)
                .bg_color(fg.with_alpha(10))
                .focus_ring(FOCUS_RING, theme.focus())
                .set_text_style(
                    TextStyle::new()
                        .font_size(13.)
                        .line_height(LineHeight::Relative(1.5))
                        .font_family(InterVariable.name())
                        .wrap(true)
                        .color(fg),
                ),
        )
        .adapt(lens(text_of), |text| {
            StageMsg::EditLyrics(LyricsMsg::Edit(text))
        });

    column((
        row((
            text(form.origin()).style(
                Style::new()
                    .flex_shrink(1.)
                    .set_text_style(small(150).ellipsis(Ellipsis::End)),
            ),
            text(form.kind()).style(Style::new().flex_shrink(0.).set_text_style(small(90))),
        ))
        .style(
            Style::new()
                .width(Size::Fill)
                .gap(12.)
                .padding(Edges::symmetric(2., 0.))
                .justify_content(JustifyContent::SpaceBetween),
        ),
        area,
    ))
    .style(Style::new().width(Size::Fill).gap(5.))
}

fn text_of(state: &StageState) -> &String {
    static NONE: String = String::new();
    let form = state.editor.as_ref().and_then(|e| e.lyrics.as_ref());
    form.map_or(&NONE, |form| &form.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn those_shown_are_those_edited() {
        let folder = std::env::temp_dir().join(format!("orchestre-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&folder).unwrap();
        let song = folder.join("song.flac");
        let mut form = LyricsForm::read(&song, "In the tags\r\nTwo\r\n");
        assert_eq!(form.text, "In the tags\nTwo");
        assert!(form.edit().is_none(), "nothing was typed");
        form.update(LyricsMsg::Edit("New\n\n".into()));
        let asked = form.edit().unwrap();
        assert_eq!((asked.file, asked.text.as_str()), (None, "New"));

        // A blank file is passed over, as the player does.
        let file = folder.join("song.lrc");
        std::fs::write(&file, "\n").unwrap();
        assert!(LyricsForm::read(&song, "Tags").file.is_none());
        std::fs::write(&file, "[00:01.00]Beside").unwrap();
        let mut form = LyricsForm::read(&song, "Tags");
        form.update(LyricsMsg::Edit("".into()));
        assert_eq!(form.edit().unwrap().file, Some(file));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
