//! A song's lyrics: from a lyrics file beside it (`.lrc`, `.ttml` or
//! `.lyricsfile.yaml`), or from its tags.

use std::time::Duration;

use crate::orchestra::track::{Id, Song};

#[derive(Debug, Clone, PartialEq)]
pub struct LyricLine {
    /// When the line starts; `None` in unsynced lyrics.
    pub at: Option<Duration>,
    pub text: String,
    /// When each word starts, in lyrics timed word by word (empty
    /// otherwise): the text is these words put together.
    pub words: Vec<(Duration, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Lyrics {
    pub song: Id,
    pub lines: Vec<LyricLine>,
    /// Every line has a time, in order.
    pub synced: bool,
}

impl Lyrics {
    /// The lyrics of `song`: a lyrics file with the same name beside it
    /// first (`.lrc`, then `.ttml`, then `.lyricsfile.yaml`), then the
    /// lyrics in its tags. `None` when it has none, or they are blank.
    pub fn load(song: &Song) -> Option<Lyrics> {
        let path = &song.file_path;
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned());
        let sidecars = [
            Some(path.with_extension("lrc")),
            Some(path.with_extension("ttml")),
            stem.map(|stem| path.with_file_name(format!("{stem}.lyricsfile.yaml"))),
        ];
        sidecars
            .into_iter()
            .flatten()
            .filter_map(|p| std::fs::read_to_string(p).ok())
            .chain(song.embedded_lyrics.clone())
            .find_map(|text| Lyrics::parse(song.id, &text))
    }

    /// Timed lines when the text holds any (LRC, TTML or Lyricsfile, told
    /// apart by `alrc`), plain lines otherwise.
    pub fn parse(song: Id, text: &str) -> Option<Lyrics> {
        let parsed = alrc::Lyrics::parse(text).ok();
        if let Some(doc) = parsed.as_ref().filter(|d| !d.lines.is_empty()) {
            let mut lines: Vec<LyricLine> = doc
                .lines
                .iter()
                .map(|l| {
                    let words: Vec<(Duration, String)> =
                        l.words.iter().map(|w| (w.start, w.text.clone())).collect();
                    let text = if l.is_instrumental {
                        String::new()
                    } else if words.is_empty() {
                        l.text.trim().to_string()
                    } else {
                        words
                            .iter()
                            .map(|(_, w)| w.as_str())
                            .collect::<String>()
                            .trim()
                            .to_string()
                    };
                    LyricLine {
                        at: Some(l.start),
                        text,
                        words,
                    }
                })
                .collect();
            lines.sort_by_key(|l| l.at);
            return Some(Lyrics {
                song,
                lines,
                synced: true,
            });
        }

        // Plain lyrics: those a format carries apart from its timed lines,
        // or the text itself.
        let text = parsed
            .and_then(|d| d.plain)
            .unwrap_or_else(|| text.to_string());
        let lines: Vec<LyricLine> = text
            .lines()
            .map(str::trim)
            // A tag line of a file with no timed line: `[ar: …]`.
            .filter(|l| !(l.starts_with('[') && l.ends_with(']')))
            .map(|l| LyricLine {
                at: None,
                text: l.to_string(),
                words: Vec::new(),
            })
            .collect();
        let first = lines.iter().position(|l| !l.text.is_empty())?;
        let last = lines.iter().rposition(|l| !l.text.is_empty())?;
        Some(Lyrics {
            song,
            lines: lines[first..=last].to_vec(),
            synced: false,
        })
    }

    /// The line being sung at `t`: the last one started by then.
    pub fn line_at(&self, t: Duration) -> Option<usize> {
        if !self.synced {
            return None;
        }
        self.lines
            .partition_point(|l| l.at.is_some_and(|at| at <= t))
            .checked_sub(1)
    }

    /// When the line after the one at `t` starts.
    pub fn next_change(&self, t: Duration) -> Option<Duration> {
        if !self.synced {
            return None;
        }
        self.lines.iter().filter_map(|l| l.at).find(|&at| at > t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LRC: &str = "[00:01.50]First\n[00:04.00]Second\n[00:07.25]Third\n";

    fn lrc() -> Lyrics {
        Lyrics::parse(Id::Unresolved, LRC).unwrap()
    }

    #[test]
    fn reads_hundredths() {
        let l = lrc();
        assert!(l.synced);
        assert_eq!(l.lines[0].at, Some(Duration::from_millis(1500)));
        assert_eq!(l.lines[2].at, Some(Duration::from_millis(7250)));
        assert_eq!(l.lines[1].text, "Second");
    }

    #[test]
    fn finds_the_current_line() {
        let l = lrc();
        let at = |ms| l.line_at(Duration::from_millis(ms));
        assert_eq!(at(0), None);
        assert_eq!(at(1500), Some(0));
        assert_eq!(at(5000), Some(1));
        assert_eq!(at(90_000), Some(2));
        assert_eq!(
            l.next_change(Duration::from_millis(5000)),
            Some(Duration::from_millis(7250))
        );
        assert_eq!(l.next_change(Duration::from_millis(8000)), None);
    }

    #[test]
    fn word_timed_lines_read_as_text() {
        let l = Lyrics::parse(
            Id::Unresolved,
            "[00:07.96]<00:07.96>We <00:08.07>at <00:08.19>war\n",
        )
        .unwrap();
        assert_eq!(l.lines[0].text, "We at war");
        assert_eq!(
            l.lines[0].words[1],
            (Duration::from_millis(8070), "at ".to_string())
        );
    }

    #[test]
    fn reads_thousandths() {
        let l = Lyrics::parse(Id::Unresolved, "[01:02.345]Late\n").unwrap();
        assert_eq!(l.lines[0].at, Some(Duration::from_millis(62_345)));
    }

    #[test]
    fn plain_text_is_unsynced() {
        let l = Lyrics::parse(Id::Unresolved, "\n\nOne line\n\nAnother\n\n").unwrap();
        assert!(!l.synced);
        assert_eq!(l.lines.len(), 3);
        assert_eq!(l.line_at(Duration::from_secs(3)), None);
        assert!(Lyrics::parse(Id::Unresolved, "  \n ").is_none());
    }
}
