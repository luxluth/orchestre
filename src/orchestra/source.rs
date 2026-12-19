//! Audio output and the per-track playback pipeline.

use std::fs::File;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;

use rodio::Source;

use super::scope::Tap;

/// Playback speed applied to everything. With `tuning_432`, 432/440 retunes
/// A4 = 440 Hz to 432 Hz (about 1.8% slower and lower).
pub fn playback_speed(tuning_432: bool) -> f32 {
    if tuning_432 { 432.0 / 440.0 } else { 1.0 }
}

/// The audio device and the player feeding it, opened once and shared by
/// every track so consecutive tracks can play back to back.
pub struct Output {
    // Keeps the device open; dropping it stops all sound.
    _sink: rodio::stream::MixerDeviceSink,
    pub player: rodio::Player,
}

impl Output {
    pub fn open(speed: f32) -> Result<Self, rodio::DeviceSinkError> {
        let mut sink = rodio::DeviceSinkBuilder::open_default_sink()?;
        sink.log_on_drop(false);
        let player = rodio::Player::connect_new(sink.mixer());
        player.set_speed(speed);
        Ok(Self {
            _sink: sink,
            player,
        })
    }
}

/// Builds the playable source for one track: decoding is lazy, so this is
/// cheap and nothing is decoded ahead of playback.
///
/// While the track plays, its position (in the track's own time, before the
/// speed change) is written to `position` in microseconds.
pub fn track_source(
    path: &Path,
    agc_enabled: Arc<AtomicBool>,
    position: Arc<AtomicU64>,
) -> Result<impl Source + Send + 'static, Box<dyn std::error::Error>> {
    let decoder = rodio::Decoder::try_from(File::open(path)?)?;

    // The visualizer sees the track as it is decoded, before the gain
    // control: that one aims high (RMS 1, up to 7x) and would blow the
    // shape up into spikes.
    let source = Tap::new(decoder)
        .automatic_gain_control(Default::default())
        .periodic_access(Duration::from_millis(5), move |agc| {
            agc.set_enabled(agc_enabled.load(Ordering::Relaxed));
        })
        .track_position()
        .periodic_access(Duration::from_millis(1), move |source| {
            position.store(source.get_pos().as_micros() as u64, Ordering::Relaxed);
        });

    Ok(source)
}
