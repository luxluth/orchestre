//! What the speakers are playing, for the visualizer: the last few thousand
//! samples of the track being heard, mixed down to mono.
//!
//! The audio thread writes them through [`Tap`], a pass-through source in
//! each track's chain; the UI reads them at its own pace with
//! [`Scope::window`]. The audio thread never waits for the UI: it hands
//! samples over in chunks and drops a chunk when the UI holds the lock.

use std::{
    collections::VecDeque,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use rodio::{ChannelCount, SampleRate, Source, source::SeekError};

/// How many samples are kept: enough for the visualizer's window and its
/// trail, a little over a tenth of a second at 44.1 kHz.
const KEPT: usize = 8192;

/// Samples gathered before they are handed over.
const CHUNK: usize = 256;

pub struct Scope {
    inner: Mutex<Ring>,
}

struct Ring {
    samples: VecDeque<f32>,
    rate: u32,
    /// When samples last came in: the sound has stopped when this is old.
    written_at: Option<Instant>,
}

/// The one scope: there is one output.
pub fn scope() -> &'static Scope {
    static SCOPE: OnceLock<Scope> = OnceLock::new();
    SCOPE.get_or_init(|| Scope {
        inner: Mutex::new(Ring {
            samples: VecDeque::with_capacity(KEPT),
            rate: 44_100,
            written_at: None,
        }),
    })
}

impl Scope {
    fn push(&self, chunk: &[f32], rate: u32) {
        // Never block the audio thread: a chunk the UI is in the way of is
        // only missing from the picture, not from the sound.
        let Ok(mut ring) = self.inner.try_lock() else {
            return;
        };
        ring.rate = rate;
        ring.written_at = Some(Instant::now());
        let have = ring.samples.len();
        let over = (have + chunk.len()).saturating_sub(KEPT).min(have);
        ring.samples.drain(..over);
        ring.samples.extend(chunk.iter().copied());
    }

    /// The `len` samples heard `back` samples ago (0: the latest), oldest
    /// first, padded with silence where there are not enough. Along with
    /// the sample rate, and whether sound came in within `fresh`.
    pub fn window(&self, len: usize, back: usize, fresh: Duration, out: &mut [f32]) -> (u32, bool) {
        out[..len].fill(0.);
        let Ok(ring) = self.inner.lock() else {
            return (44_100, false);
        };
        let have = ring.samples.len();
        let end = have.saturating_sub(back);
        let start = end.saturating_sub(len);
        let pad = len - (end - start);
        for (o, s) in out[pad..len].iter_mut().zip(ring.samples.range(start..end)) {
            *o = *s;
        }
        let live = ring.written_at.is_some_and(|t| t.elapsed() < fresh);
        (ring.rate, live)
    }
}

/// Passes a source through unchanged, sending its sound, mixed to mono, to
/// the [`scope`].
pub struct Tap<S> {
    inner: S,
    channels: u16,
    /// Position in the current frame, and the frame's sum so far.
    at: u16,
    sum: f32,
    chunk: Vec<f32>,
}

impl<S: Source> Tap<S> {
    pub fn new(inner: S) -> Self {
        Self {
            channels: inner.channels().get(),
            inner,
            at: 0,
            sum: 0.,
            chunk: Vec::with_capacity(CHUNK),
        }
    }
}

impl<S: Source> Iterator for Tap<S> {
    type Item = S::Item;

    fn next(&mut self) -> Option<Self::Item> {
        let sample = self.inner.next()?;
        // The channel count can change between spans; it is read again at
        // each frame's start.
        if self.at == 0 {
            self.channels = self.inner.channels().get();
        }
        self.sum += sample as f32;
        self.at += 1;
        if self.at >= self.channels {
            self.chunk.push(self.sum / self.channels as f32);
            self.at = 0;
            self.sum = 0.;
            if self.chunk.len() == CHUNK {
                scope().push(&self.chunk, self.inner.sample_rate().get());
                self.chunk.clear();
            }
        }
        Some(sample)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl<S: Source> Source for Tap<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.inner.current_span_len()
    }

    fn channels(&self) -> ChannelCount {
        self.inner.channels()
    }

    fn sample_rate(&self) -> SampleRate {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        self.at = 0;
        self.sum = 0.;
        self.chunk.clear();
        self.inner.try_seek(pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_is_the_latest_sound_padded_with_silence() {
        let scope = Scope {
            inner: Mutex::new(Ring {
                samples: VecDeque::new(),
                rate: 48_000,
                written_at: None,
            }),
        };
        scope.push(&[1., 2., 3., 4.], 48_000);
        let mut out = [9.; 6];
        let (rate, live) = scope.window(6, 0, Duration::from_secs(1), &mut out);
        assert_eq!((rate, live), (48_000, true));
        assert_eq!(out, [0., 0., 1., 2., 3., 4.]);
        // Two samples back: what was heard before the last two.
        scope.window(3, 2, Duration::from_secs(1), &mut out);
        assert_eq!(out[..3], [0., 1., 2.]);
    }

    #[test]
    fn the_ring_keeps_only_the_latest() {
        let scope = Scope {
            inner: Mutex::new(Ring {
                samples: VecDeque::new(),
                rate: 44_100,
                written_at: None,
            }),
        };
        let many: Vec<f32> = (0..KEPT + 10).map(|i| i as f32).collect();
        scope.push(&many, 44_100);
        let mut out = [0.; 1];
        scope.window(1, KEPT - 1, Duration::from_secs(1), &mut out);
        assert_eq!(out[0], 10.);
    }
}
