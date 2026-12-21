//! The sound's shape: a ring pushed in and out by what the speakers play,
//! with fading echoes of the last frames, sparks and rays around it
//! (`sound_blob.wgsl`).
//!
//! The samples come from the player's [`scope`]; the colors, from the view.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use mtk::{
    Color, bytemuck,
    ui::widgets::{PaintContext, WgpuPainter},
    wgpu,
};

use crate::orchestra::scope::scope;

/// Samples around the ring, and frames drawn: the current one and its
/// echoes.
const POINTS: usize = 1024;
const TRAIL: usize = 5;
/// The echoes are this far apart.
const TRAIL_STEP: f32 = 1. / 60.;
/// Sound older than this means it has stopped.
const FRESH: Duration = Duration::from_millis(150);
/// How fast the ring settles when the sound stops, and wakes when it comes
/// back (per second, as a share of the way left).
const SETTLE: f32 = 8.;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[bytemuck(crate = "mtk::bytemuck")]
struct Uniforms {
    time: f32,
    aspect: f32,
    base_radius: f32,
    amp_scale: f32,
    point_count: u32,
    trail_count: u32,
    on_light: f32,
    _pad: f32,
    flair_color: [f32; 4],
    secondary_color: [f32; 4],
}

/// The colors the blob is drawn in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub flair: Color,
    pub secondary: Color,
    /// Drawn on a light isle: kept as dark as its colors.
    pub on_light: bool,
}

impl Default for Look {
    fn default() -> Self {
        Look {
            flair: mtk::rgba!(89, 140, 255, 255),
            secondary: mtk::rgba!(166, 89, 242, 255),
            on_light: false,
        }
    }
}

struct Gpu {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    uniforms: wgpu::Buffer,
    samples: wgpu::Buffer,
}

#[derive(Clone, Default)]
pub struct SoundBlob {
    look: Look,
    gpu: Option<Arc<Gpu>>,
    aspect: f32,
    /// The sparks' clock: it runs only while there is sound.
    time: f32,
    last: Option<Instant>,
    /// How much of the sound shows, eased between 0 (still) and 1.
    level: f32,
    /// Still and settled: no need for more frames until something changes.
    idle: bool,
    playing: bool,
    data: Vec<f32>,
}

impl SoundBlob {
    pub fn new(look: Look, playing: bool) -> Self {
        Self {
            look,
            playing,
            aspect: 1.,
            data: vec![0.; POINTS * TRAIL],
            ..Default::default()
        }
    }
}

fn rgba(c: Color) -> [f32; 4] {
    c.to_linear_rgba_f32()
}

const SHADER: &str = include_str!("./sound_blob.wgsl");

impl WgpuPainter for SoundBlob {
    fn init(&mut self, device: &wgpu::Device, _queue: &wgpu::Queue, format: wgpu::TextureFormat) {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Sound blob shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Sound blob uniforms"),
            size: size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let samples = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Sound blob samples"),
            size: (POINTS * TRAIL * size_of::<f32>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Sound blob layout"),
            entries: &[
                entry(0, wgpu::BufferBindingType::Uniform),
                entry(1, wgpu::BufferBindingType::Storage { read_only: true }),
            ],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Sound blob bind group"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: samples.as_entire_binding(),
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Sound blob pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Sound blob pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        self.gpu = Some(Arc::new(Gpu {
            pipeline,
            bind_group,
            uniforms,
            samples,
        }));
    }

    /// A later view's painter: only its colors are taken, the GPU objects
    /// and the motion carry on.
    fn update(&mut self, new: Self) {
        self.look = new.look;
        self.playing = new.playing;
    }

    fn resize(&mut self, _device: &wgpu::Device, _queue: &wgpu::Queue, width: u32, height: u32) {
        self.aspect = width.max(1) as f32 / height.max(1) as f32;
    }

    fn prepare(&mut self, _device: &wgpu::Device, queue: &wgpu::Queue) {
        let Some(gpu) = self.gpu.clone() else {
            return;
        };
        let now = Instant::now();
        let dt = self.last.map_or(0., |t| (now - t).as_secs_f32().min(0.1));
        self.last = Some(now);

        // The latest sound, then the echoes, each a little further back.
        let mut live = false;
        let mut rate = 44_100;
        for t in 0..TRAIL {
            let back = (t as f32 * TRAIL_STEP * rate as f32) as usize;
            let frame = &mut self.data[t * POINTS..(t + 1) * POINTS];
            let (r, l) = scope().window(POINTS, back, FRESH, frame);
            if t == 0 {
                (rate, live) = (r, l);
            }
            close_the_loop(frame);
        }

        let target = if live { 1. } else { 0. };
        self.level += (target - self.level) * (1. - (-SETTLE * dt).exp());
        if (target - self.level).abs() < 0.002 {
            self.level = target;
        }
        if live {
            self.time += dt;
        }
        for s in &mut self.data {
            *s *= self.level;
        }
        self.idle = !self.playing && !live && self.level == 0.;

        let look = self.look;
        let uniforms = Uniforms {
            time: self.time,
            aspect: self.aspect,
            base_radius: 0.38,
            amp_scale: 0.28,
            point_count: POINTS as u32,
            trail_count: TRAIL as u32,
            on_light: if look.on_light { 1. } else { 0. },
            _pad: 0.,
            flair_color: rgba(look.flair),
            secondary_color: rgba(look.secondary),
        };
        queue.write_buffer(&gpu.uniforms, 0, bytemuck::bytes_of(&uniforms));
        queue.write_buffer(&gpu.samples, 0, bytemuck::cast_slice(&self.data));
    }

    fn paint(&mut self, ctx: &mut PaintContext) {
        let Some(gpu) = self.gpu.as_ref() else {
            return;
        };
        {
            let mut pass = ctx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Sound blob pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: ctx.target,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&gpu.pipeline);
            pass.set_bind_group(0, &gpu.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        // Still and silent: the next frame would be the same.
        if !self.idle {
            ctx.request_frame();
        }
    }
}

/// The window is drawn around a circle: its two ends meet at the top. The
/// last few samples fade into the first, so the ring has no step there.
fn close_the_loop(frame: &mut [f32]) {
    let n = frame.len();
    let blend = 32.min(n / 2).max(2);
    let first = frame[0];
    for i in 0..blend {
        let t = i as f32 / (blend - 1) as f32;
        let s = &mut frame[n - blend + i];
        *s += (first - *s) * t;
    }
}

/// The blob's colors for a cover color: the cover's own, brightened enough
/// to glow on a dark isle or darkened enough to read on a light one, and a
/// second one a little further round the color wheel for the echoes.
pub fn look_for(cover: Color, on_light: bool) -> Look {
    let (l, c, h, a) = cover.to_oklch();
    let l = if on_light { l.min(0.55) } else { l.max(0.7) };
    // Grey covers would give a grey blob: a little color, always.
    let c = c.max(0.08);
    let shift = |deg: f32| (h + deg).rem_euclid(360.);
    Look {
        flair: Color::from_oklch(l, c, h, a),
        secondary: Color::from_oklch(l, c, shift(48.), a),
        on_light,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_loop_closes() {
        // A ramp: its ends are as far apart as can be.
        let mut frame: Vec<f32> = (0..256).map(|i| i as f32).collect();
        close_the_loop(&mut frame);
        assert_eq!(frame[255], frame[0]);
        // Untouched before the blend, and no step anywhere after.
        assert_eq!(frame[100], 100.);
        let steepest = frame
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0., f32::max);
        assert!(steepest < 256. / 31. + 1.);
    }

    #[test]
    fn colors_read_on_their_isle() {
        let pale = mtk::rgba!(242, 230, 160, 255);
        let dark = mtk::rgba!(40, 20, 60, 255);
        assert!(look_for(pale, true).flair.to_oklch().0 <= 0.551);
        assert!(look_for(dark, false).flair.to_oklch().0 >= 0.699);
    }
}
