//! A song's lyrics: from a lyrics file beside it (`.lrc`, `.ttml` or
//! `.lyricsfile.yaml`), or from its tags.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use crate::orchestra::track::{Id, Song};

/// Gaps shorter than this are ordinary pauses and are not displayed as
/// musical interludes.
pub const INTERLUDE_MIN: Duration = Duration::from_secs(5);

/// Words held at least this long get gentle emphasis while sung and schedule
/// a settle wakeup when they end.
pub const HELD_WORD_MIN: Duration = Duration::from_millis(1000);

#[derive(Debug, Clone, PartialEq)]
pub struct LyricWord {
    pub start: Duration,
    pub end: Duration,
    pub text: String,
    /// True when a word space follows this segment (false for mid-word
    /// syllables and CJK scripts).
    pub space_after: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LyricLine {
    /// When the line starts; `None` in unsynced lyrics.
    pub at: Option<Duration>,
    /// When the line ends; `None` in unsynced lyrics.
    pub end: Option<Duration>,
    pub text: String,
    /// Timed words or syllables in word-synced lines (empty for line-synced
    /// or interlude lines).
    pub words: Vec<LyricWord>,
    /// A musical interlude (`>= 5s` intro or gap between lines) drawn as
    /// three animated dots.
    pub interlude: bool,
}

impl LyricLine {
    /// Start and end of dot `k` (`0..3`) in an interlude line.
    pub fn dot_span(&self, k: usize) -> Option<(Duration, Duration)> {
        if !self.interlude || k >= 3 {
            return None;
        }
        let (start, end) = (self.at?, self.end?);
        if end <= start {
            return None;
        }
        let step = (end - start) / 3;
        let a = start + step * (k as u32);
        let b = if k == 2 {
            end
        } else {
            start + step * ((k + 1) as u32)
        };
        Some((a, b))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Lyrics {
    pub song: Id,
    pub lines: Vec<LyricLine>,
    /// Every line has a time, in order.
    pub synced: bool,
}

struct RawLine {
    start: Duration,
    end: Option<Duration>,
    text: String,
    words: Vec<alrc::LyricWord>,
}

impl Lyrics {
    /// The lyrics of `song`: a lyrics file with the same name beside it
    /// first (`.lrc`, then `.ttml`, then `.lyricsfile.yaml`), then the
    /// lyrics in its tags. `None` when it has none, or they are blank.
    pub fn load(song: &Song) -> Option<Lyrics> {
        files_beside(&song.file_path)
            .map(|(_, text)| text)
            .chain(song.embedded_lyrics.clone())
            .find_map(|text| Lyrics::parse(song.id, &text))
    }

    /// The lyrics file that [`Lyrics::load`] takes for the song at `path`,
    /// and what it holds.
    pub fn file_of(path: &Path) -> Option<(PathBuf, String)> {
        files_beside(path).find(|(_, text)| Lyrics::parse(Id::Unresolved, text).is_some())
    }

    /// Timed lines when the text holds any (LRC, TTML or Lyricsfile, told
    /// apart by `alrc`), plain lines otherwise.
    pub fn parse(song: Id, text: &str) -> Option<Lyrics> {
        let parsed = alrc::Lyrics::parse(text).ok();
        if let Some(doc) = parsed.as_ref().filter(|d| !d.lines.is_empty()) {
            let mut raw = doc.lines.clone();
            raw.sort_by_key(|l| l.start);

            let doc_has_word_timing = raw
                .iter()
                .any(|l| l.words.len() > 1 || (l.words.len() == 1 && l.words[0].start != l.start));

            // Drop blank/instrumental lines as display items (a line of music
            // notes is one too); record their start as the previous line's
            // end so genuine >= 5s gaps become interludes while shorter
            // pauses vanish cleanly.
            let mut sung: Vec<RawLine> = Vec::with_capacity(raw.len());
            for l in raw {
                let text = if l.is_instrumental {
                    String::new()
                } else if l.words.is_empty() {
                    l.text.trim().to_string()
                } else {
                    l.words
                        .iter()
                        .map(|w| w.text.as_str())
                        .collect::<String>()
                        .trim()
                        .to_string()
                };
                if text.is_empty() || only_notes(&text) {
                    if let Some(prev) = sung.last_mut()
                        && prev.end.is_none()
                        && l.start > prev.start
                    {
                        prev.end = Some(l.start);
                    }
                    continue;
                }
                let words = if doc_has_word_timing {
                    l.words
                } else {
                    Vec::new()
                };
                sung.push(RawLine {
                    start: l.start,
                    end: l.end.filter(|&e| e > l.start),
                    text,
                    words,
                });
            }

            if sung.is_empty() {
                return None;
            }

            let mut lines: Vec<LyricLine> = Vec::with_capacity(sung.len() + 4);
            if sung[0].start >= INTERLUDE_MIN {
                lines.push(interlude(Duration::ZERO, sung[0].start));
            }

            for i in 0..sung.len() {
                let next_start = sung.get(i + 1).map(|n| n.start);
                let cur = &sung[i];
                let words = build_words(&cur.words, cur.end, next_start);
                let line_end = cur
                    .end
                    .or_else(|| words.last().map(|w| w.end))
                    .or(next_start);
                lines.push(LyricLine {
                    at: Some(cur.start),
                    end: line_end,
                    text: cur.text.clone(),
                    words,
                    interlude: false,
                });

                if let (Some(gap_start), Some(gap_end)) = (cur.end, next_start)
                    && gap_end.saturating_sub(gap_start) >= INTERLUDE_MIN
                {
                    lines.push(interlude(gap_start, gap_end));
                }
            }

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
                end: None,
                text: l.to_string(),
                words: Vec::new(),
                interlude: false,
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

    /// When the next visual transition happens after `t`: the next line, the
    /// next word (or held-word end) in the active line, or the next dot in an
    /// active interlude.
    pub fn next_change(&self, t: Duration) -> Option<Duration> {
        if !self.synced {
            return None;
        }
        let next_line = self.lines.iter().filter_map(|l| l.at).find(|&at| at > t);
        let in_line = self.line_at(t).and_then(|i| {
            let line = &self.lines[i];
            if line.interlude {
                (0..3)
                    .filter_map(|k| line.dot_span(k))
                    .flat_map(|(a, b)| [a, b])
                    .filter(|&at| at > t)
                    .min()
            } else if !line.words.is_empty() {
                line.words
                    .iter()
                    .flat_map(|w| {
                        let held_end =
                            (w.end.saturating_sub(w.start) >= HELD_WORD_MIN).then_some(w.end);
                        [Some(w.start), held_end]
                    })
                    .flatten()
                    .filter(|&at| at > t)
                    .min()
            } else {
                None
            }
        });
        match (next_line, in_line) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
}

/// The lyrics files beside the song at `path`, the one to take first first.
fn files_beside(path: &Path) -> impl Iterator<Item = (PathBuf, String)> {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned());
    [
        Some(path.with_extension("lrc")),
        Some(path.with_extension("ttml")),
        stem.map(|stem| path.with_file_name(format!("{stem}.lyricsfile.yaml"))),
    ]
    .into_iter()
    .flatten()
    .filter_map(|p| std::fs::read_to_string(&p).ok().map(|text| (p, text)))
}

/// A line of music notes only, as `♪` or `♫ ♫`: an instrumental passage
/// written out.
fn only_notes(text: &str) -> bool {
    let mut notes = text.chars().filter(|c| !c.is_whitespace()).peekable();
    notes.peek().is_some()
        && notes.all(|c| {
            matches!(
                c,
                '♩' | '♪' | '♫' | '♬' | '♭' | '♮' | '♯' | '🎵' | '🎶' | '🎼' | '.'
            )
        })
}

fn interlude(start: Duration, end: Duration) -> LyricLine {
    LyricLine {
        at: Some(start),
        end: Some(end),
        text: String::new(),
        words: Vec::new(),
        interlude: true,
    }
}

fn build_words(
    raw: &[alrc::LyricWord],
    line_end: Option<Duration>,
    next_line: Option<Duration>,
) -> Vec<LyricWord> {
    if raw.is_empty() {
        return Vec::new();
    }
    let mut cleaned: Vec<(Duration, Option<Duration>, String, bool)> =
        Vec::with_capacity(raw.len());
    for w in raw {
        let trimmed = w.text.trim();
        if trimmed.is_empty() {
            if let Some(prev) = cleaned.last_mut() {
                prev.3 = true;
            }
            continue;
        }
        let space_after = w.text.ends_with(char::is_whitespace);
        cleaned.push((w.start, w.end, trimmed.to_string(), space_after));
    }
    let len = cleaned.len();
    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        let (start, explicit_end, ref text, space_after) = cleaned[i];
        let next_word_start = cleaned.get(i + 1).map(|n| n.0);
        let end = explicit_end
            .filter(|&e| e > start)
            .or_else(|| next_word_start.filter(|&s| s > start))
            .or_else(|| line_end.filter(|&e| e > start))
            .or_else(|| {
                next_line
                    .filter(|&s| s > start)
                    .map(|s| s.min(start + Duration::from_secs(2)))
            })
            .unwrap_or(start + Duration::from_millis(600));
        out.push(LyricWord {
            start,
            end,
            text: text.clone(),
            space_after: space_after && i + 1 < len,
        });
    }
    out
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
            "[00:01.96]<00:01.96>We <00:02.07>at <00:02.19>war\n",
        )
        .unwrap();
        assert_eq!(l.lines.len(), 1);
        assert_eq!(l.lines[0].text, "We at war");
        assert_eq!(l.lines[0].words.len(), 3);
        assert_eq!(l.lines[0].words[0].text, "We");
        assert!(l.lines[0].words[0].space_after);
        assert_eq!(l.lines[0].words[1].start, Duration::from_millis(2070));
        assert_eq!(l.lines[0].words[1].end, Duration::from_millis(2190));
        assert_eq!(l.lines[0].words[1].text, "at");
        assert!(l.lines[0].words[1].space_after);
        assert_eq!(l.lines[0].words[2].text, "war");
        assert!(!l.lines[0].words[2].space_after);
    }

    #[test]
    fn short_pauses_are_discarded_and_long_gaps_become_interludes() {
        let l = Lyrics::parse(
            Id::Unresolved,
            "[00:02.00]Intro line\n[00:04.50] \n[00:07.60]After short pause\n[00:10.00] \n[00:16.00]After instrumental\n",
        )
        .unwrap();
        // Intro is 2s (< 5s): no intro interlude.
        // 4.50..7.60 is 3.1s (< 5s): discarded.
        // 10.00..16.00 is 6s (>= 5s): interlude.
        assert_eq!(l.lines.len(), 4);
        assert_eq!(l.lines[0].text, "Intro line");
        assert_eq!(l.lines[1].text, "After short pause");
        assert!(l.lines[2].interlude);
        assert_eq!(l.lines[2].at, Some(Duration::from_secs(10)));
        assert_eq!(l.lines[2].end, Some(Duration::from_secs(16)));
        assert_eq!(l.lines[3].text, "After instrumental");
        // Dot wakeups split the 6s interlude into 2s thirds.
        assert_eq!(
            l.next_change(Duration::from_secs(10)),
            Some(Duration::from_secs(12))
        );
        assert_eq!(
            l.next_change(Duration::from_secs(12)),
            Some(Duration::from_secs(14))
        );
        assert_eq!(
            l.next_change(Duration::from_secs(14)),
            Some(Duration::from_secs(16))
        );
    }

    #[test]
    fn a_line_of_notes_is_instrumental() {
        let l = Lyrics::parse(
            Id::default(),
            "[00:01.00]Sung\n[00:03.00]♪\n[00:10.00]Sung again\n[00:12.00] ♫ 🎶 \n[00:14.00]End\n",
        )
        .unwrap();
        let texts: Vec<&str> = l.lines.iter().map(|l| l.text.as_str()).collect();
        // 3..10 is 7s: an interlude; 12..14 is too short and just goes.
        assert_eq!(texts, ["Sung", "", "Sung again", "End"]);
        assert!(l.lines[1].interlude);
        assert!(only_notes("♪ ♪") && !only_notes("♪ la") && !only_notes("  "));
    }

    #[test]
    fn long_intro_starts_with_interlude() {
        let l = Lyrics::parse(Id::Unresolved, "[00:12.00]First line\n").unwrap();
        assert_eq!(l.lines.len(), 2);
        assert!(l.lines[0].interlude);
        assert_eq!(l.lines[0].at, Some(Duration::ZERO));
        assert_eq!(l.lines[0].end, Some(Duration::from_secs(12)));
        assert_eq!(l.lines[1].text, "First line");
        assert_eq!(l.line_at(Duration::ZERO), Some(0));
    }

    #[test]
    fn reads_thousandths() {
        let l = Lyrics::parse(Id::Unresolved, "[01:02.345]Late\n").unwrap();
        // Intro > 5s creates an interlude before the line.
        assert!(l.lines[0].interlude);
        assert_eq!(l.lines[1].at, Some(Duration::from_millis(62_345)));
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
