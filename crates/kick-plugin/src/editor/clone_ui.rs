//! Kick clone (Synth tab): pick a reference kick, and the synth is set to sound like it.
//!
//! The file is decoded and fitted off the GUI thread ([`kick_core::fit`], a couple of
//! seconds); the result comes back as [`UiEvent::Cloned`] and is applied as parameter changes,
//! so one Undo restores the kick from before. With "+ Attack" the reference's own attack also
//! goes into a free sample slot and the synth click is switched off.

use kick_core::{clone_kick, load_sample, Cloned, Sample, SampleRef};
use nih_plug::prelude::{util, BoolParam, Enum, EnumParam, FloatParam, Param, ParamPtr, Params};
use nih_plug_vizia::vizia::prelude::*;
use nih_plug_vizia::widgets::{ParamEvent, RawParamEvent};
use std::sync::Arc;

use super::{UiData, UiEvent};
use crate::params::{BodyWave, ClickKind};
use crate::KickSurgeonParams;

/// A finished clone: the fit, the reference (for "+ Attack") and its file name.
#[derive(Clone)]
pub struct CloneResult {
    pub fit: Cloned,
    pub reference: SampleRef,
}

const DIALOG_TITLE: &str = "Pick a kick to clone";
const AUDIO_EXTENSIONS: &[&str] = &["wav", "wave", "flac", "mp3"];

/// The "Clone…" button and its "+ Attack" option, for the Synth tab's display header.
pub fn controls(cx: &mut Context) {
    Label::new(
        cx,
        UiData::cloning.map(|&busy| if busy { "Cloning…" } else { "Clone…" }),
    )
    .class("chip")
    .class("button")
    .class("clone-button")
    .toggle_class("busy", UiData::cloning)
    .cursor(CursorIcon::Hand)
    .on_press(|cx| cx.emit(UiEvent::CloneStart))
    .tooltip(|cx| {
        Label::new(
            cx,
            "Pick a kick (WAV, FLAC, MP3) and set the synth to sound like it. Undo brings yours back.",
        );
    });
    Label::new(cx, "+ Attack")
        .class("chip")
        .class("button")
        .toggle_class("on", UiData::clone_attack)
        .cursor(CursorIcon::Hand)
        .on_press(|cx| cx.emit(UiEvent::CloneToggleAttack))
        .tooltip(|cx| {
            Label::new(
                cx,
                "Also put the reference's real attack in a free sample slot (the synth click goes off)",
            );
        });
}

/// Opens the file dialog; the pick is decoded and cloned on another thread.
pub fn start(cx: &mut EventContext, data: &mut UiData) {
    if data.cloning {
        return;
    }
    data.cloning = true;
    data.export_status = "Pick a kick to clone…".into();

    // As for loading a sample: no nested modal loop inside this handler (see kick_tab).
    #[cfg(target_os = "macos")]
    {
        let dialog = rfd::AsyncFileDialog::new()
            .set_title(DIALOG_TITLE)
            .add_filter("Audio", AUDIO_EXTENSIONS)
            .pick_file();
        cx.spawn(move |proxy| {
            let picked = super::kick_tab::block_on(dialog);
            let result = picked.map(|file| run(file.path()));
            let _ = proxy.emit(UiEvent::Cloned(result));
        });
    }
    #[cfg(not(target_os = "macos"))]
    cx.spawn(move |proxy| {
        let dialog = rfd::FileDialog::new()
            .set_title(DIALOG_TITLE)
            .add_filter("Audio", AUDIO_EXTENSIONS);
        let result = dialog.pick_file().map(|path| run(&path));
        let _ = proxy.emit(UiEvent::Cloned(result));
    });
}

fn run(path: &std::path::Path) -> Result<CloneResult, String> {
    let sample = load_sample(path)?;
    let fit = clone_kick(&sample)?;
    Ok(CloneResult {
        fit,
        reference: sample.into(),
    })
}

/// Applies a finished clone (`None`: the dialog was cancelled).
pub fn done(
    cx: &mut EventContext,
    data: &mut UiData,
    result: &Option<Result<CloneResult, String>>,
) {
    data.cloning = false;
    let r = match result {
        None => {
            data.export_status = String::new();
            return;
        }
        Some(Err(e)) => {
            data.export_status = format!("Clone: {e}");
            return;
        }
        Some(Ok(r)) => r,
    };
    let params = data.params.clone();
    let p = &*params;
    let c = &r.fit;

    // Body.
    set_enum(
        cx,
        &p.body_wave,
        match c.body.wave {
            kick_core::Wave::Sine => BodyWave::Sine,
            kick_core::Wave::Triangle => BodyWave::Triangle,
        },
    );
    set_float(cx, &p.start_hz, c.body.start_hz);
    set_float(cx, &p.end_hz, c.body.end_hz);
    set_float(cx, &p.sweep_ms, c.body.sweep_s * 1000.0);
    set_float(cx, &p.curve, c.body.curve);
    set_float(cx, &p.decay_ms, c.body.decay_s * 1000.0);
    set_float(cx, &p.drive, c.body.drive);
    set_float(cx, &p.body_level, 1.0);
    set_bool(cx, &p.body_switches.on, true);

    // Click.
    set_enum(cx, &p.click_source, ClickKind::Noise);
    set_float(cx, &p.click_tone, c.click.tone_hz);
    set_float(cx, &p.click_decay_ms, c.click.decay_s * 1000.0);
    set_float(cx, &p.click_offset_ms, c.click.offset_s * 1000.0);
    set_float(cx, &p.click_hp, c.click.hp_hz);
    set_float(cx, &p.click_width, c.click.width);
    set_float(cx, &p.click_level, c.click_level);
    set_bool(cx, &p.click_switches.on, true);

    // Rumble: the fit uses the default space, send, drive and ducking.
    for param in [
        p.rumble_space.as_ptr(),
        p.rumble_send.as_ptr(),
        p.rumble_drive.as_ptr(),
        p.rumble_duck.as_ptr(),
        p.rumble_release_ms.as_ptr(),
    ] {
        reset(cx, param);
    }
    set_float(cx, &p.rumble_decay_s, c.rumble.decay_s);
    set_float(cx, &p.rumble_lowpass, c.rumble.lowpass_hz);
    match c.rumble_level {
        Some(level) => {
            set_float(cx, &p.rumble_level, level);
            set_bool(cx, &p.rumble_switches.on, true);
        }
        None => set_bool(cx, &p.rumble_switches.on, false),
    }

    // To Kick neutral, the synth heard, the FX chain bypassed (the reference has its own).
    let neutral = kick_core::fit::neutral_to_kick();
    set_bool(cx, &p.to_kick_on, neutral.on);
    set_float(cx, &p.to_kick_level, neutral.level);
    set_float(cx, &p.to_kick_tilt, neutral.tilt_db);
    set_float(cx, &p.to_kick_low_cut, neutral.low_cut_hz);
    set_float(cx, &p.to_kick_width, neutral.width);
    set_bool(cx, &p.synth_mute, false);
    set_bool(cx, &p.fx.on, false);

    let mut status = format!(
        "Cloned {} · match {:.0} % · FX bypassed",
        r.reference.name,
        c.score * 100.0
    );
    if data.clone_attack {
        match add_attack(cx, &params, r) {
            Some(slot) => {
                set_bool(cx, &p.click_switches.on, false);
                status.push_str(&format!(" · attack in slot {}", slot + 1));
            }
            None => status.push_str(" · no free slot for the attack"),
        }
    }
    data.export_status = status;
}

/// Puts the reference's attack (from its onset, with a short fade and the lows cut, so the
/// synth body carries the low end) into the first free slot. Returns the slot.
fn add_attack(
    cx: &mut EventContext,
    params: &Arc<KickSurgeonParams>,
    r: &CloneResult,
) -> Option<usize> {
    let target = params
        .samples
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .first_free()?;
    let c = &r.fit;
    let s: &Sample = &r.reference;
    let peak = s
        .left
        .iter()
        .chain(&s.right)
        .fold(0.0f32, |m, v| m.max(v.abs()));
    let name = format!("{} (attack)", r.reference.name);
    let sample: SampleRef =
        Sample::new(name, s.sample_rate, s.left.clone(), s.right.clone()).into();
    params
        .samples
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .slots[target] = Some(sample);

    let slot = &params.slots[target];
    for (_, ptr, _) in slot.param_map() {
        reset(cx, ptr);
    }
    let fade_ms = 10.0;
    set_float(cx, &slot.trim_ms, c.onset_s * 1000.0);
    set_float(
        cx,
        &slot.length_ms,
        (c.attack_s * 1000.0 + fade_ms).max(15.0),
    );
    set_float(cx, &slot.fade_out_ms, fade_ms);
    set_float(cx, &slot.highpass, 250.0);
    // The clone matched the reference at a peak of 1.0: bring the attack to the same scale.
    if peak > 1e-6 {
        set_float(cx, &slot.volume, -util::gain_to_db(peak));
    }
    Some(target)
}

fn set_float(cx: &mut EventContext, p: &FloatParam, v: f32) {
    cx.emit(ParamEvent::BeginSetParameter(p).upcast());
    cx.emit(ParamEvent::SetParameter(p, v).upcast());
    cx.emit(ParamEvent::EndSetParameter(p).upcast());
}

fn set_bool(cx: &mut EventContext, p: &BoolParam, v: bool) {
    cx.emit(ParamEvent::BeginSetParameter(p).upcast());
    cx.emit(ParamEvent::SetParameter(p, v).upcast());
    cx.emit(ParamEvent::EndSetParameter(p).upcast());
}

fn set_enum<T: Enum + PartialEq + 'static>(cx: &mut EventContext, p: &EnumParam<T>, v: T) {
    cx.emit(ParamEvent::BeginSetParameter(p).upcast());
    cx.emit(ParamEvent::SetParameter(p, v).upcast());
    cx.emit(ParamEvent::EndSetParameter(p).upcast());
}

/// Back to the parameter's default.
fn reset(cx: &mut EventContext, ptr: ParamPtr) {
    // SAFETY: the pointer comes from the editor's parameters, which outlive this call.
    let default = unsafe { ptr.default_normalized_value() };
    cx.emit(RawParamEvent::BeginSetParameter(ptr));
    cx.emit(RawParamEvent::SetParameterNormalized(ptr, default));
    cx.emit(RawParamEvent::EndSetParameter(ptr));
}
