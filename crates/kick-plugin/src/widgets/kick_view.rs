//! Waveform views of the Kick tab: the summed kick over the timeline, and the selected
//! slot's raw sample in the inspector.

use kick_core::render_kick;
use nih_plug_vizia::vizia::prelude::*;
use nih_plug_vizia::vizia::vg;
use nih_plug_vizia::widgets::RawParamEvent;
use std::sync::Arc;

use super::lane::timeline_seconds;
use super::theme::{self, Rgb};
use crate::KickSurgeonParams;

const PREVIEW_SR: f32 = 8_000.0;

pub enum Show {
    /// The whole kick (synth + samples), over the timeline.
    Sum,
    /// A slot's sample as loaded, whole.
    Sample(usize),
    /// The synth layers alone, as heard in the stack, over the timeline.
    Synth,
}

pub struct KickView {
    params: Arc<KickSurgeonParams>,
    show: Show,
    color: Rgb,
}

impl KickView {
    pub fn new(
        cx: &mut Context,
        params: Arc<KickSurgeonParams>,
        show: Show,
        color: Rgb,
    ) -> Handle<'_, Self> {
        Self {
            params,
            show,
            color,
        }
        .build(cx, |_| {})
    }
}

impl View for KickView {
    fn element(&self) -> Option<&'static str> {
        Some("kick-view")
    }

    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        event.map(|e: &RawParamEvent, _| {
            if matches!(e, RawParamEvent::ParametersChanged) {
                cx.needs_redraw();
            }
        });
    }

    fn draw(&self, cx: &mut DrawContext, canvas: &mut Canvas) {
        let b = cx.bounds();
        if b.w < 2.0 || b.h < 2.0 {
            return;
        }
        let s = cx.scale_factor();
        let mono: Vec<f32> = match self.show {
            Show::Sum => {
                let window = timeline_seconds(&self.params);
                let mut kick = render_kick(&self.params.patch(), PREVIEW_SR).mid();
                kick.resize((window * PREVIEW_SR) as usize, 0.0);
                kick
            }
            Show::Synth => {
                let window = timeline_seconds(&self.params);
                let mut patch = self.params.patch();
                for s in patch.slots.iter_mut() {
                    s.sample = None;
                }
                patch.auto_gain = false;
                let mut kick = render_kick(&patch, PREVIEW_SR).mid();
                kick.resize((window * PREVIEW_SR) as usize, 0.0);
                kick
            }
            Show::Sample(slot) => {
                let bank = self
                    .params
                    .samples
                    .read()
                    .unwrap_or_else(|e| e.into_inner());
                match &bank.slots[slot] {
                    Some(sample) => {
                        let peak = sample
                            .left
                            .iter()
                            .chain(&sample.right)
                            .fold(1e-6f32, |m, v| m.max(v.abs()));
                        // Normalised, so quiet samples are still visible.
                        sample
                            .left
                            .iter()
                            .zip(&sample.right)
                            .map(|(l, r)| (l + r) * 0.5 / peak)
                            .collect()
                    }
                    None => Vec::new(),
                }
            }
        };

        let mut centre = vg::Path::new();
        centre.move_to(b.x, b.y + b.h / 2.0);
        centre.line_to(b.x + b.w, b.y + b.h / 2.0);
        let mut paint = vg::Paint::color(theme::vg(theme::RULE));
        paint.set_line_width(1.0 * s);
        canvas.stroke_path(&centre, &paint);

        let wave = super::draw::min_max_path(&mono, b, 0.92);
        paint.set_color(theme::vg(self.color));
        paint.set_line_width(1.2 * s);
        canvas.stroke_path(&wave, &paint);
    }
}
