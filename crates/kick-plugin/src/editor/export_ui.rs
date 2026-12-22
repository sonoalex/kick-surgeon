//! Export controls (M6): "Drag kick to DAW" in the header, "Export…" and "Reveal" in the
//! bottom bar.
//!
//! The drag pill arms on mouse-down; once the mouse has moved a few pixels with the button
//! still down, the kick is written to the Exports folder and handed to the system's
//! drag-and-drop ([`crate::dragout`]). A plain click explains that, or (where drag-out is not
//! available) opens "Export WAV…".

use nih_plug_vizia::vizia::prelude::*;
use std::path::{Path, PathBuf};

use super::{UiData, UiEvent};
use crate::{dragout, export};

/// How far the mouse moves (physical pixels) before a press on the pill becomes a drag.
const DRAG_THRESHOLD: f32 = 4.0;

/// "Export…" and "Reveal" (bottom bar, next to the export status).
pub fn file_controls(cx: &mut Context) {
    Label::new(cx, "Export…")
        .class("chip-button")
        .class("button")
        .cursor(CursorIcon::Hand)
        .on_press(|cx| cx.emit(UiEvent::ExportWav))
        .tooltip(|cx| {
            Label::new(cx, "Save the kick as a 24-bit WAV file");
        });
    Label::new(cx, "Reveal")
        .class("chip-button")
        .class("button")
        .cursor(CursorIcon::Hand)
        .on_press(|cx| cx.emit(UiEvent::RevealExport))
        .tooltip(|cx| {
            Label::new(cx, "Show the last exported kick (or the Exports folder)");
        });
}

/// The "Drag kick to DAW" pill (header).
pub fn drag_control(cx: &mut Context) {
    Label::new(cx, "Drag kick to DAW")
        .class("drag-out")
        .toggle_class("dragging", UiData::drag_armed.map(Option::is_some))
        .cursor(CursorIcon::Hand)
        .on_mouse_down(|cx, button| {
            if button == MouseButton::Left {
                cx.emit(UiEvent::DragOutArm);
            }
        })
        .tooltip(|cx| {
            Label::new(
                cx,
                if dragout::SUPPORTED {
                    "Drag onto a track, a Drum Rack pad or the desktop: a WAV of this kick"
                } else {
                    "Click to export a WAV (dragging out comes later on this system)"
                },
            );
        });
}

/// The session's sample rate (the fallback before the plugin has started).
fn rate(data: &UiData) -> f32 {
    let sr = data.shared.sample_rate();
    if sr > 0.0 {
        sr
    } else {
        export::FALLBACK_RATE
    }
}

pub fn arm(cx: &mut EventContext, data: &mut UiData) {
    data.drag_armed = Some((cx.mouse().cursorx, cx.mouse().cursory));
}

/// Mouse moved: start the drag once it has gone far enough with the button down.
pub fn mouse_moved(cx: &mut EventContext, data: &mut UiData, x: f32, y: f32) {
    let Some((x0, y0)) = data.drag_armed else {
        return;
    };
    if (x - x0).hypot(y - y0) < DRAG_THRESHOLD * cx.scale_factor() {
        return;
    }
    data.drag_armed = None;
    if !dragout::SUPPORTED {
        return;
    }
    match export::to_exports(&data.params, &data.preset_name, rate(data)) {
        Ok(written) => {
            let result = dragout::start(&written.path);
            data.export_status = match result {
                Ok(()) => written.summary(),
                Err(e) => format!("Drag-out failed: {e}. Use Export… instead."),
            };
            data.last_export = Some(written.path);
        }
        Err(e) => data.export_status = e,
    }
}

/// Mouse up without a drag: a click on the pill.
pub fn mouse_up(cx: &mut EventContext, data: &mut UiData) {
    if data.drag_armed.take().is_none() {
        return;
    }
    if dragout::SUPPORTED {
        data.export_status = "Hold and drag the button into your DAW".into();
    } else {
        save_as(cx, data);
    }
}

/// "Export…": a save dialog, then a WAV at the chosen path.
pub fn save_as(cx: &mut EventContext, data: &mut UiData) {
    let sr = rate(data);
    let kick = export::render(&data.params, sr);
    let name = export::file_name(&data.preset_name, &kick, sr.round() as u32);
    let dir = data
        .last_export
        .as_deref()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .or_else(export::exports_dir)
        .filter(|d| d.is_dir());

    #[cfg(target_os = "macos")]
    {
        let mut dialog = rfd::AsyncFileDialog::new()
            .set_title("Export the kick as WAV")
            .add_filter("WAV audio", &["wav"])
            .set_file_name(&name);
        if let Some(dir) = &dir {
            dialog = dialog.set_directory(dir);
        }
        let picked = dialog.save_file();
        cx.spawn(move |proxy| {
            if let Some(file) = super::kick_tab::block_on(picked) {
                let _ = proxy.emit(UiEvent::ExportPicked(file.path().to_path_buf()));
            }
        });
    }
    #[cfg(not(target_os = "macos"))]
    cx.spawn(move |proxy| {
        let mut dialog = rfd::FileDialog::new()
            .set_title("Export the kick as WAV")
            .add_filter("WAV audio", &["wav"])
            .set_file_name(&name);
        if let Some(dir) = &dir {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.save_file() {
            let _ = proxy.emit(UiEvent::ExportPicked(path));
        }
    });
}

/// The save dialog returned `path`: render (now, so it is the sound at this moment) and write.
pub fn picked(data: &mut UiData, path: &Path) {
    let path: PathBuf = if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("wav"))
    {
        path.to_path_buf()
    } else {
        path.with_extension("wav")
    };
    let sr = rate(data);
    let kick = export::render(&data.params, sr);
    match export::write_wav(&path, &kick, sr.round() as u32) {
        Ok(written) => {
            data.export_status = format!("Exported {}", written.summary());
            data.last_export = Some(written.path);
        }
        Err(e) => data.export_status = e,
    }
}

pub fn reveal(data: &mut UiData) {
    let target = data
        .last_export
        .clone()
        .filter(|p| p.is_file())
        .or_else(|| {
            let dir = export::exports_dir()?;
            std::fs::create_dir_all(&dir).ok()?;
            Some(dir)
        });
    let Some(target) = target else {
        data.export_status = "No folder for exports".into();
        return;
    };
    if let Err(e) = export::reveal(&target) {
        data.export_status = e;
    }
}
