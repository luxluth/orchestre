//! A song's lyrics: from an `.lrc` file beside it, or from its tags.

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
    /// The lyrics of `song`: the `.lrc` file with the same name beside it
    /// first, then the lyrics in its tags. `None` when it has neither, or
    /// they are blank.
    pub fn load(song: &Song) -> Option<Lyrics> {
        let sidecar = std::fs::read_to_string(song.file_path.with_extension("lrc")).ok();
        [sidecar.as_deref(), song.embedded_lyrics.as_deref()]
            .into_iter()
            .flatten()
            .find_map(|text| Lyrics::parse(song.id, text))
    }

    /// Timed LRC when at least one line carries a time, plain lines
    /// otherwise.
    pub fn parse(song: Id, text: &str) -> Option<Lyrics> {
        if let Ok(lrc) = alrc::AdvancedLrc::parse(text)
            && !lrc.lines.is_empty()
        {
            let mut lines: Vec<LyricLine> = lrc
                .lines
                .iter()
                .map(|l| {
                    let words: Vec<(Duration, String)> = l
                        .syllables
                        .iter()
                        .map(|s| (lrc_time(&s.start), s.text.clone()))
                        .collect();
                    let text = if words.is_empty() {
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
                        at: Some(lrc_time(&l.time)),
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

/// An LRC time. `alrc` 0.1.0 keeps the digits after the dot as a number of
/// milliseconds, so `[00:57.58]` would be 57.058 s: read them as the
/// hundredths of a second that LRC files hold.
fn lrc_time(t: &alrc::RawTimestamp) -> Duration {
    let secs = t.minutes as u64 * 60 + t.seconds as u64;
    Duration::from_millis(secs * 1000 + t.millis.unwrap_or(0) as u64 * 10)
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
    fn plain_text_is_unsynced() {
        let l = Lyrics::parse(Id::Unresolved, "\n\nOne line\n\nAnother\n\n").unwrap();
        assert!(!l.synced);
        assert_eq!(l.lines.len(), 3);
        assert_eq!(l.line_at(Duration::from_secs(3)), None);
        assert!(Lyrics::parse(Id::Unresolved, "  \n ").is_none());
    }
}
