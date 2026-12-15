//! Audio output, per-track playback pipeline, and the visualizer data
//! (`CachedSoundShape`) kept for the future player view.

use std::fs::File;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;

use mtk::bytemuck;
use rodio::Source;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::formats::FormatOptions;
use symphonia::core::formats::TrackType;
use symphonia::core::formats::probe::Hint;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

#[allow(dead_code)] // for the future player view
pub const POINTS_PER_FRAME: usize = 1024;
#[allow(dead_code)] // for the future player view
pub const NUM_TRAIL_FRAMES: usize = 5;
#[allow(dead_code)] // for the future player view
pub const TARGET_FPS: u32 = 60;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[bytemuck(crate = "mtk::bytemuck")]
pub struct SoundBlobUniforms {
    pub time: f32,
    pub aspect: f32,
    pub base_radius: f32,
    pub amp_scale: f32,
    pub point_count: u32,
    pub trail_count: u32,
    pub _pad1: f32,
    pub _pad2: f32,
    pub flair_color: [f32; 4],
    pub secondary_color: [f32; 4],
}

#[allow(dead_code)] // for the future player view
#[derive(Clone, Debug)]
pub struct VisualFrame {
    pub displacements: [f32; POINTS_PER_FRAME],
}

#[allow(dead_code)] // for the future player view
#[derive(Clone, Debug)]
pub struct CachedSoundShape {
    pub sample_rate: u32,
    pub total_frames: usize,
    pub frames: Vec<VisualFrame>,
}

#[allow(dead_code)] // for the future player view
impl CachedSoundShape {
    pub fn from_audio_file<P: AsRef<Path>>(path: P) -> Result<Self, Box<dyn std::error::Error>> {
        let src = File::open(path)?;
        let mss = MediaSourceStream::new(Box::new(src), Default::default());

        let hint = Hint::new();
        let mut format = symphonia::default::get_probe().probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )?;

        let track = format
            .default_track(TrackType::Audio)
            .or_else(|| format.first_track_known_codec(TrackType::Audio))
            .or_else(|| format.first_track(TrackType::Audio))
            .ok_or("No audio track found")?;

        let audio_params = track
            .codec_params
            .as_ref()
            .and_then(|cp| cp.audio())
            .ok_or("No audio codec params found")?;

        let sample_rate = audio_params.sample_rate.unwrap_or(44100);
        let mut decoder = symphonia::default::get_codecs()
            .make_audio_decoder(audio_params, &AudioDecoderOptions::default())?;

        let track_id = track.id;
        let mut raw_mono_samples: Vec<f32> = Vec::new();

        while let Ok(Some(packet)) = format.next_packet() {
            if packet.track_id != track_id {
                continue;
            }

            match decoder.decode(&packet) {
                Ok(decoded) => {
                    let channels = decoded.spec().channels().count().max(1);
                    let mut interleaved = Vec::new();
                    decoded.copy_to_vec_interleaved(&mut interleaved);
                    for chunk in interleaved.chunks(channels) {
                        let sum: f32 = chunk.iter().sum();
                        raw_mono_samples.push(sum / channels as f32);
                    }
                }
                Err(symphonia::core::errors::Error::DecodeError(_)) => (),
                Err(e) => return Err(Box::new(e)),
            }
        }

        if raw_mono_samples.is_empty() {
            return Ok(CachedSoundShape {
                sample_rate,
                total_frames: 0,
                frames: Vec::new(),
            });
        }

        let samples_per_frame = (sample_rate / TARGET_FPS) as usize;
        let total_frames = raw_mono_samples.len() / samples_per_frame.max(1);
        let mut frames = Vec::with_capacity(total_frames);

        for f in 0..total_frames {
            let start_idx = f * samples_per_frame;
            let mut frame = VisualFrame {
                displacements: [0.0; POINTS_PER_FRAME],
            };

            let available = raw_mono_samples.len() - start_idx;
            let window_len = POINTS_PER_FRAME.min(available);

            for i in 0..window_len {
                frame.displacements[i] = raw_mono_samples[start_idx + i];
            }

            let blend_len = 32.min(POINTS_PER_FRAME / 2);
            for i in 0..blend_len {
                let t = i as f32 / blend_len as f32;
                let s_start = frame.displacements[i];
                let s_end = frame.displacements[POINTS_PER_FRAME - blend_len + i];
                frame.displacements[i] = s_start * t + s_end * (1.0 - t);
            }

            frames.push(frame);
        }

        Ok(CachedSoundShape {
            sample_rate,
            total_frames: frames.len(),
            frames,
        })
    }

    pub fn get_interpolated_frame_at_time(&self, seconds: f32) -> Option<VisualFrame> {
        if self.frames.is_empty() {
            return None;
        }
        let total_time_frames = seconds * TARGET_FPS as f32;
        let idx0 = (total_time_frames.floor() as usize).min(self.frames.len() - 1);
        let idx1 = (idx0 + 1).min(self.frames.len() - 1);
        let fract = total_time_frames.fract();

        let f0 = &self.frames[idx0];
        let f1 = &self.frames[idx1];

        let mut result = VisualFrame {
            displacements: [0.0; POINTS_PER_FRAME],
        };

        for i in 0..POINTS_PER_FRAME {
            result.displacements[i] =
                f0.displacements[i] * (1.0 - fract) + f1.displacements[i] * fract;
        }

        Some(result)
    }
}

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

    let source = decoder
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
