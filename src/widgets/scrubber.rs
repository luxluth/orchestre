//! A progress capsule you can drag to seek.
//!
//! While the pointer holds it, the fill follows the pointer and nothing is
//! sought: the position only goes out on release ([`Scrubber::on_seek`]), so
//! dragging never stutters the audio. [`Scrubber::on_scrub`] reports the
//! position under the pointer meanwhile, for a time label to preview it.

use std::{
    rc::Rc,
    time::{Duration, Instant},
};

use mtk::{
    Color, Context, Node, Overflow, PositionStrategy, Size, Style,
    effects::Radius,
    ui::{Event, View, event::EventResult},
    winit::event::MouseButton,
};

/// How long a released position wins over the reported one, while the player
/// catches up with the seek.
const SEEK_SETTLE: Duration = Duration::from_millis(900);

pub struct Scrubber<Msg> {
    progress: f32,
    thickness: f32,
    active_thickness: f32,
    fill: Color,
    track: Color,
    on_scrub: Option<Rc<dyn Fn(f32) -> Msg>>,
    on_seek: Option<Rc<dyn Fn(f32) -> Msg>>,
}

/// A scrubber at `progress`, between 0 and 1.
pub fn scrubber<Msg>(progress: f32) -> Scrubber<Msg> {
    Scrubber {
        progress: progress.clamp(0.0, 1.0),
        thickness: 4.0,
        active_thickness: 4.0,
        fill: Color::white,
        track: Color::white.with_alpha(60),
        on_scrub: None,
        on_seek: None,
    }
}

impl<Msg> Scrubber<Msg> {
    /// Height at rest, and while hovered or dragged.
    pub fn thickness(mut self, rest: f32, active: f32) -> Self {
        self.thickness = rest;
        self.active_thickness = active.max(rest);
        self
    }

    pub fn colors(mut self, fill: Color, track: Color) -> Self {
        self.fill = fill;
        self.track = track;
        self
    }

    /// Position under the pointer while dragging.
    pub fn on_scrub(mut self, f: impl Fn(f32) -> Msg + 'static) -> Self {
        self.on_scrub = Some(Rc::new(f));
        self
    }

    /// Position where the pointer was released.
    pub fn on_seek(mut self, f: impl Fn(f32) -> Msg + 'static) -> Self {
        self.on_seek = Some(Rc::new(f));
        self
    }

    fn interactive(&self) -> bool {
        self.on_scrub.is_some() || self.on_seek.is_some()
    }

    /// The box that takes the pointer: as tall as the capsule at its
    /// thickest, plus some slack, so a thin bar is still easy to grab.
    fn hit_height(&self) -> f32 {
        if self.interactive() {
            self.active_thickness.max(12.0) + 8.0
        } else {
            self.thickness
        }
    }
}

pub struct ScrubberElement {
    hit: Node,
    track: Node,
    fill: Node,
    /// Fill position while the pointer holds the bar.
    drag: Option<f32>,
    /// Released position, shown until the player reports it or it times out.
    settling: Option<(f32, Instant)>,
    hovered: bool,
    /// Current thickness and its speed, for the spring.
    height: f32,
    velocity: f32,
}

impl ScrubberElement {
    /// The fill is square-ended; the track's rounded clip gives it the
    /// track's round start and end.
    fn show(&mut self, ctx: &mut Context, progress: f32) {
        self.fill
            .update_constraints(ctx, |c| c.width = Size::Percent(progress));
    }

    fn set_height(&mut self, ctx: &mut Context, height: f32) {
        self.height = height;
        let h = height.round().max(1.0) as u32;
        self.track
            .update_constraints(ctx, |c| c.height = Size::Fixed(h));
        self.track
            .update_effects(ctx, |e| e.border.radius = Radius::all(height / 2.0));
    }
}

impl<Msg> Scrubber<Msg> {
    fn position_at(&self, element: &ScrubberElement, ctx: &Context, x: f32) -> Option<f32> {
        let rect = element.track.get_computed(ctx)?;
        (rect.w > 0.0).then(|| ((x - rect.x) / rect.w).clamp(0.0, 1.0))
    }

    fn scrub(&self, element: &mut ScrubberElement, ctx: &mut Context, at: f32) -> Option<Msg> {
        element.drag = Some(at);
        element.show(ctx, at);
        ctx.request_frame();
        self.on_scrub.as_ref().map(|f| f(at))
    }

    fn target_height(&self, element: &ScrubberElement) -> f32 {
        if element.hovered || element.drag.is_some() {
            self.active_thickness
        } else {
            self.thickness
        }
    }
}

impl<State, Msg: 'static> View<State> for Scrubber<Msg> {
    type Element = ScrubberElement;
    type Message = Msg;

    fn build(&self, ctx: &mut Context) -> Self::Element {
        let hit = ctx.create_node();
        let track = ctx.create_node();
        let fill = ctx.create_node();

        Style::new()
            .width(Size::Fill)
            .height(Size::Fixed(self.hit_height().round() as u32))
            .align_items(mtk::AlignItems::Center)
            .justify_content(mtk::JustifyContent::Center)
            .apply_to_node(ctx, hit);

        Style::new()
            .width(Size::Fill)
            .height(Size::Fixed(self.thickness.round().max(1.0) as u32))
            .corner_radius(self.thickness / 2.0)
            .bg_color(self.track)
            .overflow(Overflow::Hidden)
            .apply_to_node(ctx, track);

        Style::new()
            .position(PositionStrategy::absolute().top(0.).left(0.).bottom(0.))
            .width(Size::Percent(self.progress))
            .bg_color(self.fill)
            .apply_to_node(ctx, fill);

        track.append(ctx, fill);
        hit.append(ctx, track);

        ScrubberElement {
            hit,
            track,
            fill,
            drag: None,
            settling: None,
            hovered: false,
            height: self.thickness,
            velocity: 0.0,
        }
    }

    fn rebuild(&self, prev: &Self, ctx: &mut Context, element: &mut Self::Element) {
        if self.fill != prev.fill || self.track != prev.track {
            let (fill, track) = (self.fill, self.track);
            element
                .fill
                .update_effects(ctx, |e| e.background = fill.into());
            element
                .track
                .update_effects(ctx, |e| e.background = track.into());
        }
        if self.hit_height() != prev.hit_height() {
            let h = self.hit_height().round() as u32;
            element
                .hit
                .update_constraints(ctx, |c| c.height = Size::Fixed(h));
        }
        if self.thickness != prev.thickness || self.active_thickness != prev.active_thickness {
            ctx.request_frame();
        }

        if element.drag.is_some() {
            return;
        }
        if let Some((at, since)) = element.settling {
            let caught_up = (self.progress - at).abs() < 0.01;
            if !caught_up && since.elapsed() < SEEK_SETTLE {
                return;
            }
            element.settling = None;
        }
        if (self.progress - prev.progress).abs() > 1e-4 || element.settling.is_none() {
            element.show(ctx, self.progress);
        }
    }

    fn teardown(&self, ctx: &mut Context, element: &mut Self::Element) {
        for node in [element.fill, element.track, element.hit] {
            node.remove(ctx);
            ctx.destroy_node(node);
        }
    }

    fn get_node(&self, element: &Self::Element) -> Node {
        element.hit
    }

    fn handle_event(
        &self,
        element: &mut Self::Element,
        _state: &State,
        event: Event,
        ctx: &mut Context,
    ) -> (EventResult, Option<Self::Message>) {
        match event {
            Event::Tick { dt } => {
                let target = self.target_height(element);
                if (element.height - target).abs() < 0.05 && element.velocity.abs() < 0.05 {
                    if element.height != target {
                        element.set_height(ctx, target);
                    }
                    return (EventResult::Ignored, None);
                }
                // A slightly underdamped spring: the capsule swells a touch
                // past its size, then settles.
                let dt = dt.min(1.0 / 30.0);
                let accel = 520.0 * (target - element.height) - 30.0 * element.velocity;
                element.velocity += accel * dt;
                let height = element.height + element.velocity * dt;
                element.set_height(ctx, height);
                ctx.request_frame();
                (EventResult::Ignored, None)
            }
            _ if !self.interactive() => (EventResult::Ignored, None),
            Event::CursorMoved { x, hit_nodes, .. } => {
                let hovered = hit_nodes.contains(&element.hit);
                if hovered != element.hovered {
                    element.hovered = hovered;
                    ctx.request_frame();
                }
                if element.drag.is_some()
                    && let Some(at) = self.position_at(element, ctx, x)
                {
                    let msg = self.scrub(element, ctx, at);
                    return (EventResult::Handled, msg);
                }
                (EventResult::Ignored, None)
            }
            Event::MouseInput {
                button: MouseButton::Left,
                pressed,
                x,
                hit_nodes,
                ..
            } => {
                if pressed && hit_nodes.contains(&element.hit) {
                    let msg = self
                        .position_at(element, ctx, x)
                        .and_then(|at| self.scrub(element, ctx, at));
                    return (EventResult::Handled, msg);
                }
                if !pressed && let Some(at) = element.drag.take() {
                    element.settling = Some((at, Instant::now()));
                    ctx.request_frame();
                    return (EventResult::Handled, self.on_seek.as_ref().map(|f| f(at)));
                }
                (EventResult::Ignored, None)
            }
            _ => (EventResult::Ignored, None),
        }
    }
}
