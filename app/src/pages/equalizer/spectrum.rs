//! The live spectrum behind the curve: a view of its own, so that its 30 frames per second do not
//! recompute the response. It also watches the peak level for the clip indicator.
//!
//! Pages that were left are kept in memory without being drawn, so the engine's analyzer is switched
//! off when nothing drew this view for a moment, and on again with the next drawing.

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    App, Bounds, ContentMask, Context, Global, Hsla, PathBuilder, Pixels, Window, canvas, div,
    point, px,
};
use musify_audio::api::SpectrumFrame;
use musify_core::equalizer::SpectrumDemand;
use musify_ui::*;

use crate::state::AppState as _;

/// Louder peaks light the clip indicator (dBFS).
const CLIP_THRESHOLD_DB: f32 = -0.1;
/// How long it stays lit after the last such frame.
const CLIP_HOLD: Duration = Duration::from_millis(1500);
/// Band units a bar falls per frame (0…255 = −90…0 dB).
const FALL: u8 = 5;
/// The engine sends about this often.
const TICK: Duration = Duration::from_millis(33);
/// Without a drawing for this long the page is not shown any more.
const HIDDEN_AFTER: Duration = Duration::from_millis(300);
/// While nothing changes, a drawing this often still tells whether the page is shown.
const HEARTBEAT: Duration = Duration::from_millis(200);

/// Several visits of the page can exist at once; the analyzer runs while one of them is shown.
#[derive(Default)]
struct Demand(SpectrumDemand);

impl Global for Demand {}

fn switch(cx: &mut App, on: bool) {
    let demand = cx.default_global::<Demand>();
    let command = if on {
        demand.0.listen()
    } else {
        demand.0.stop()
    };
    if let Some(command) = command {
        cx.services().engine.send(command);
    }
}

/// The smoothed bars and the clip indicator.
#[derive(Default)]
struct Meter {
    levels: Vec<u8>,
    clip_until: Option<Instant>,
}

impl Meter {
    /// Takes a frame: fast attack, slow fall, so the display stays readable. True if what is shown
    /// changed.
    fn feed(&mut self, frame: &SpectrumFrame, now: Instant) -> bool {
        let mut changed = self.levels.len() != frame.bands.len();
        self.levels.resize(frame.bands.len(), 0);
        for (level, &value) in self.levels.iter_mut().zip(&frame.bands) {
            let next = value.max(level.saturating_sub(FALL));
            changed |= next != *level;
            *level = next;
        }
        if frame.peak_db > CLIP_THRESHOLD_DB {
            changed |= self.clip_until.is_none();
            self.clip_until = Some(now + CLIP_HOLD);
        }
        changed
    }

    /// Puts the clip indicator out when its time is over. True if it did.
    fn expire(&mut self, now: Instant) -> bool {
        let over = self.clip_until.is_some_and(|until| now >= until);
        if over {
            self.clip_until = None;
        }
        over
    }
}

pub struct Spectrum {
    meter: Meter,
    listening: bool,
    drawn: Instant,
}

impl Default for Spectrum {
    fn default() -> Self {
        Self {
            meter: Meter::default(),
            listening: false,
            drawn: Instant::now(),
        }
    }
}

impl Spectrum {
    pub fn clipping(&self) -> bool {
        self.meter.clip_until.is_some()
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        self.listening = true;
        self.meter = Meter::default();
        let frames = cx.services().engine.spectrum();
        // What is still waiting is from the last time and would report an old peak.
        while frames.try_recv().is_ok() {}
        switch(cx, true);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let got: Vec<SpectrumFrame> = frames.try_iter().collect();
                match this.update(cx, |this, cx| this.tick(&got, cx)) {
                    Ok(true) => {}
                    Ok(false) => break,
                    // The page was dropped from the history.
                    Err(_) => {
                        cx.update(|cx| switch(cx, false));
                        break;
                    }
                }
            }
        })
        .detach();
    }

    /// False once the view is not shown any more.
    fn tick(&mut self, frames: &[SpectrumFrame], cx: &mut Context<Self>) -> bool {
        let now = Instant::now();
        let quiet = now.duration_since(self.drawn);
        if quiet > HIDDEN_AFTER {
            self.listening = false;
            switch(cx, false);
            // If it is shown after all (a window that was not drawn), this starts it again.
            cx.notify();
            return false;
        }
        let mut changed = false;
        for frame in frames {
            changed |= self.meter.feed(frame, now);
        }
        changed |= self.meter.expire(now);
        if changed || quiet >= HEARTBEAT {
            cx.notify();
        }
        true
    }
}

impl Render for Spectrum {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn = Instant::now();
        if !self.listening {
            self.start(cx);
        }
        let levels = self.meter.levels.clone();
        let color = cx.accent().base;
        div().size_full().child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        paint(&levels, color, bounds, window);
                    });
                },
            )
            .size_full(),
        )
    }
}

/// A soft filled area with its outline over it.
fn paint(levels: &[u8], color: Hsla, bounds: Bounds<Pixels>, window: &mut Window) {
    let count = levels.len();
    let width = bounds.size.width / px(1.);
    let height = bounds.size.height / px(1.);
    if count < 2 || width <= 0. || height <= 0. {
        return;
    }
    let at = |x: f32, level: u8| {
        let y = height - f32::from(level) / 255. * height;
        point(bounds.left() + px(x), bounds.top() + px(y))
    };
    let x_of = |i: usize| (i as f32 + 0.5) / count as f32 * width;

    let mut area = PathBuilder::fill();
    area.move_to(point(bounds.left(), bounds.bottom()));
    area.line_to(at(0., levels[0]));
    for (i, &level) in levels.iter().enumerate() {
        area.line_to(at(x_of(i), level));
    }
    area.line_to(at(width, levels[count - 1]));
    area.line_to(point(bounds.right(), bounds.bottom()));
    area.close();
    if let Ok(path) = area.build() {
        window.paint_path(path, color.opacity(0.22));
    }

    // At least one screen pixel, a little more on very wide plots.
    let scale = window.scale_factor();
    let mut line = PathBuilder::stroke(px((width * scale / 900.).max(1.) / scale));
    for (i, &level) in levels.iter().enumerate() {
        if i == 0 {
            line.move_to(at(x_of(i), level));
        } else {
            line.line_to(at(x_of(i), level));
        }
    }
    if let Ok(path) = line.build() {
        window.paint_path(path, color.opacity(0.5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(bands: &[u8], peak_db: f32) -> SpectrumFrame {
        SpectrumFrame {
            bands: bands.to_vec(),
            peak_db,
        }
    }

    #[test]
    fn bars_rise_at_once_and_fall_slowly() {
        let mut meter = Meter::default();
        let now = Instant::now();
        assert!(meter.feed(&frame(&[100, 3], -20.), now));
        assert!(meter.feed(&frame(&[0, 0], -20.), now));
        assert_eq!(meter.levels, [95, 0]);
        assert!(meter.feed(&frame(&[200, 0], -20.), now));
        assert_eq!(meter.levels, [200, 0]);
        assert!(!meter.feed(&frame(&[200, 0], -20.), now));
    }

    #[test]
    fn the_clip_indicator_holds_after_the_last_peak() {
        let mut meter = Meter::default();
        let start = Instant::now();
        meter.feed(&frame(&[], -0.1), start);
        assert_eq!(meter.clip_until, None);
        assert!(meter.feed(&frame(&[], 0.), start));
        let later = start + Duration::from_secs(1);
        assert!(!meter.feed(&frame(&[], 0.), later));
        assert!(!meter.expire(start + CLIP_HOLD));
        assert!(meter.expire(later + CLIP_HOLD));
        assert_eq!(meter.clip_until, None);
    }
}
