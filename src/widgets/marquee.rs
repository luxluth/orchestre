//! A line of text that slides to show all of itself when it lacks room.
//!
//! It waits, slides to its end, waits, and slides back, fading out on the sides
//! where there is more of it. Text that fits stays still, and nothing is drawn while it waits: a sleeping thread wakes the
//! window for the next slide.

use std::{
    marker::PhantomData,
    sync::Arc,
    time::{Duration, Instant},
};

use mtk::{
    Background, BackgroundClip, Color, ColorStop, Context, LinearGradient, Node, Overflow, Size,
    Style, TextStyle,
    layout::types::{Computed, Length},
    ui::{Event, View, event::EventResult},
};

/// How long it waits at each end.
const REST: Duration = Duration::from_millis(2500);
/// Pixels per second.
const SPEED: f32 = 32.;
/// How wide the fade is on a side, in pixels.
const FADE: f32 = 28.;

pub struct Marquee<Msg> {
    label: String,
    style: TextStyle,
    width: Size,
    _marker: PhantomData<Msg>,
}

/// `label` on one line, as wide as it is unless there is less room.
pub fn marquee<Msg>(label: &str, style: TextStyle) -> Marquee<Msg> {
    Marquee {
        label: label.to_string(),
        style: style.wrap(false),
        width: Size::Fit,
        _marker: PhantomData,
    }
}

impl<Msg> Marquee<Msg> {
    pub fn width(mut self, width: Size) -> Self {
        self.width = width;
        self
    }
}

/// Where the text is on its way back and forth.
struct Slide {
    /// How much of the text fits.
    room: f32,
    /// How much of the text does not fit.
    hidden: f32,
    /// How far the text has moved to the left, up to `hidden`.
    offset: f32,
    returning: bool,
    rests_until: Instant,
}

impl Slide {
    /// At the start of the text, about to wait there.
    fn new(room: f32, hidden: f32, now: Instant) -> Self {
        Self {
            room,
            hidden,
            offset: 0.,
            returning: false,
            rests_until: now + REST,
        }
    }

    /// How long it still waits before it moves.
    fn rest(&self, now: Instant) -> Option<Duration> {
        (now < self.rests_until).then(|| self.rests_until - now)
    }

    fn advance(&mut self, dt: f32, now: Instant) {
        // The first frame after a rest spans all of it: no leap.
        let step = SPEED * dt.min(1. / 20.);
        let (offset, arrived) = if self.returning {
            (self.offset - step, self.offset <= step)
        } else {
            (self.offset + step, self.offset + step >= self.hidden)
        };
        self.offset = offset.clamp(0., self.hidden);
        if arrived {
            self.returning = !self.returning;
            self.rests_until = now + REST;
        }
    }

    /// The text's color along its whole length: `color`, fading out towards a
    /// side as more of the text lies beyond it.
    fn fade(&self, color: Color) -> LinearGradient {
        let width = FADE.min(self.room / 2.);
        let edge = |beyond: f32| Color {
            a: color.a * (1. - (beyond / FADE).min(1.)),
            ..color
        };
        let (left, right) = (self.offset, self.offset + self.room);
        let stop = |x: f32, color| ColorStop::new(x / (self.room + self.hidden), color);
        LinearGradient::new(
            90.,
            [
                stop(left, edge(self.offset)),
                stop(left + width, color),
                stop(right - width, color),
                stop(right, edge(self.hidden - self.offset)),
            ],
        )
    }
}

pub struct MarqueeElement {
    view: Node,
    text: Node,
    /// `None` while the text fits.
    slide: Option<Slide>,
    /// When the sleeping thread wakes the window, if there is one.
    wakes_at: Option<Instant>,
}

impl MarqueeElement {
    fn start(&mut self, ctx: &mut Context, slide: Option<Slide>, color: Color) {
        self.slide = slide;
        self.show(ctx, color);
        ctx.request_frame();
    }

    fn show(&self, ctx: &mut Context, color: Color) {
        self.text.update_effects(ctx, |e| {
            // The letters are painted with the gradient, so that they fade
            // over any background.
            let (x, background, clip) = match &self.slide {
                Some(slide) => (
                    -slide.offset,
                    slide.fade(color).into(),
                    BackgroundClip::Text,
                ),
                None => (0., Background::default(), BackgroundClip::default()),
            };
            e.transform.translate[0] = Length::Px(x);
            e.background = background;
            e.background_clip = clip;
        });
    }

    /// Has the window drawn again after `rest`, with one thread at a time: one
    /// that wakes it too early is followed by another.
    fn wake_after(&mut self, ctx: &Context, rest: Duration, now: Instant) {
        if self.wakes_at.is_some_and(|at| now < at) {
            return;
        }
        let Some(window) = ctx.window() else { return };
        // Not to keep a closed window alive.
        let window = Arc::downgrade(&window);
        self.wakes_at = Some(now + rest);
        std::thread::spawn(move || {
            std::thread::sleep(rest);
            if let Some(window) = window.upgrade() {
                window.request_redraw();
            }
        });
    }
}

impl<State, Msg: 'static> View<State> for Marquee<Msg> {
    type Element = MarqueeElement;
    type Message = Msg;

    fn build(&self, ctx: &mut Context) -> Self::Element {
        let view = ctx.create_node();
        let text = ctx.create_node();
        Style::new()
            .width(self.width.clone())
            .flex_shrink(1.)
            .overflow(Overflow::Hidden)
            .apply_to_node(ctx, view);
        text.set_text_with_userdata(ctx, &self.label, self.style.clone());
        view.append(ctx, text);
        MarqueeElement {
            view,
            text,
            slide: None,
            wakes_at: None,
        }
    }

    fn rebuild(&self, prev: &Self, ctx: &mut Context, element: &mut Self::Element) {
        if self.width != prev.width {
            let width = self.width.clone();
            element.view.update_constraints(ctx, |c| c.width = width);
        }
        if self.label != prev.label || self.style != prev.style {
            element
                .text
                .set_text_with_userdata(ctx, &self.label, self.style.clone());
        }
        if self.label != prev.label {
            // From its start; the layout to come tells whether it fits.
            element.start(ctx, None, self.style.color);
        } else if self.style.color != prev.style.color {
            element.show(ctx, self.style.color);
        }
    }

    fn teardown(&self, ctx: &mut Context, element: &mut Self::Element) {
        for node in [element.text, element.view] {
            node.remove(ctx);
            ctx.destroy_node(node);
        }
    }

    fn get_node(&self, element: &Self::Element) -> Node {
        element.view
    }

    fn on_layout(&self, element: &mut Self::Element, view: Computed, ctx: &mut Context) {
        let Some(text) = element.text.get_computed(ctx) else {
            return;
        };
        // Less than a pixel is only rounding.
        let hidden = Some(text.w - view.w).filter(|w| *w >= 1.).unwrap_or(0.);
        let before = element.slide.as_ref().map_or(0., |s| s.hidden);
        if (hidden - before).abs() >= 0.5 {
            let slide = (hidden > 0.).then(|| Slide::new(view.w, hidden, Instant::now()));
            element.start(ctx, slide, self.style.color);
        }
    }

    fn handle_event(
        &self,
        element: &mut Self::Element,
        _state: &State,
        event: Event,
        ctx: &mut Context,
    ) -> (EventResult, Option<Self::Message>) {
        if let Event::Tick { dt } = event
            && let Some(slide) = &mut element.slide
        {
            let now = Instant::now();
            if slide.rest(now).is_none() {
                slide.advance(dt, now);
            }
            let rest = slide.rest(now);
            element.show(ctx, self.style.color);
            match rest {
                Some(rest) => element.wake_after(ctx, rest, now),
                None => ctx.request_frame(),
            }
        }
        (EventResult::Ignored, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_goes_to_the_end_and_back_with_a_rest_at_each() {
        let start = Instant::now();
        let mut slide = Slide::new(100., 40., start);
        assert_eq!(slide.rest(start), Some(REST));

        let mut now = start + REST;
        for (end, returning) in [(40., true), (0., false)] {
            assert_eq!(slide.rest(now), None);
            // The first frame spans the rest, and does not leap.
            slide.advance(REST.as_secs_f32(), now);
            assert!((slide.offset - end).abs() > 30.);
            let mut frames = 1;
            while slide.rest(now).is_none() {
                now += Duration::from_millis(16);
                slide.advance(0.016, now);
                frames += 1;
                assert!((0. ..=40.).contains(&slide.offset));
                assert!(frames < 200, "never arrives");
            }
            assert_eq!((slide.offset, slide.returning), (end, returning));
            now += REST;
        }
    }

    #[test]
    fn it_fades_only_where_there_is_more() {
        let mut slide = Slide::new(100., 40., Instant::now());
        // The alphas at its left edge, inside, and at its right edge.
        let alphas = |slide: &Slide| {
            let fade = slide.fade(Color::white);
            let at = |x: f32| fade.sample_at((slide.offset + x) / 140.).a / Color::white.a;
            [at(0.), at(50.), at(100.)].map(|a| (a * 100.).round() as i32)
        };
        assert_eq!(alphas(&slide), [100, 100, 0]);
        slide.offset = 7.;
        assert_eq!(alphas(&slide), [75, 100, 0]);
        slide.offset = 40.;
        assert_eq!(alphas(&slide), [0, 100, 100]);
    }
}
