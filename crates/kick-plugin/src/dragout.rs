//! Drag-out (M6): drags a file from the plugin window into the DAW, as Finder does.
//!
//! macOS only for now: AppKit's `beginDraggingSessionWithItems:event:source:` on the view
//! under the mouse, with the file's URL on the pasteboard. vizia handles mouse events a frame
//! later, so this does not get the event that started the drag: it finds the window and view
//! under the mouse itself, and uses the app's current event if it is a left-button press or
//! drag in that window (or makes one). Elsewhere [`start`] returns an error and the editor
//! falls back to "Export WAV…".

use std::path::Path;

/// Starts dragging `path` from wherever the mouse is. Must run on the GUI (main) thread, while
/// the left button is down.
#[cfg(target_os = "macos")]
pub fn start(path: &Path) -> Result<(), String> {
    mac::start(path)
}

#[cfg(not(target_os = "macos"))]
pub fn start(_path: &Path) -> Result<(), String> {
    Err("Dragging files out is not available on this system yet".into())
}

/// Can [`start`] work here?
pub const SUPPORTED: bool = cfg!(target_os = "macos");

#[cfg(target_os = "macos")]
mod mac {
    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::{AnyClass, AnyObject, ClassBuilder, NSObject, Sel};
    use objc2::{class, msg_send, sel, ClassType};
    use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize, NSString, NSURL};
    use std::ffi::CString;
    use std::path::Path;
    use std::sync::OnceLock;

    const LEFT_MOUSE_DOWN: usize = 1;
    const LEFT_MOUSE_DRAGGED: usize = 6;
    const DRAG_OPERATION_COPY: usize = 1;
    /// Size of the file icon under the mouse while dragging, points.
    const ICON: f64 = 48.0;

    /// `NSDraggingSource`'s one required method: the DAW may copy the file.
    extern "C-unwind" fn operation_mask(
        _this: &AnyObject,
        _cmd: Sel,
        _session: *mut AnyObject,
        _context: isize,
    ) -> usize {
        DRAG_OPERATION_COPY
    }

    /// The drag source: one object of a class registered at run time. The VST3 and CLAP
    /// builds may both be loaded in one host, so the class name includes this copy's address.
    fn source() -> Result<&'static AnyObject, String> {
        static SOURCE: OnceLock<usize> = OnceLock::new();
        let ptr = *SOURCE.get_or_init(|| {
            let name = format!(
                "KickSurgeonDragSource_{:x}",
                operation_mask as *const () as usize
            );
            let name = CString::new(name).expect("no NUL in the class name");
            let class: &AnyClass = AnyClass::get(&name).unwrap_or_else(|| {
                let mut builder = ClassBuilder::new(&name, NSObject::class())
                    .expect("the class name is unique to this binary");
                // SAFETY: the function's signature matches the selector's.
                unsafe {
                    builder.add_method(
                        sel!(draggingSession:sourceOperationMaskForDraggingContext:),
                        operation_mask as extern "C-unwind" fn(_, _, _, _) -> _,
                    );
                }
                builder.register()
            });
            // SAFETY: plain NSObject subclass; `new` returns a retained object, kept forever.
            let obj: Retained<AnyObject> = unsafe { msg_send![class, new] };
            Retained::into_raw(obj) as usize
        });
        // SAFETY: never released (above).
        Ok(unsafe { &*(ptr as *const AnyObject) })
    }

    pub fn start(path: &Path) -> Result<(), String> {
        MainThreadMarker::new().ok_or("Drag-out must start on the main thread")?;
        let path = path
            .to_str()
            .ok_or("The file path is not valid UTF-8")?
            .to_owned();
        let source = source()?;

        // SAFETY: AppKit calls on the main thread with the documented argument types; every
        // object is checked for nil before use.
        unsafe {
            let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
            let mouse: NSPoint = msg_send![class!(NSEvent), mouseLocation];
            let number: isize = msg_send![
                class!(NSWindow),
                windowNumberAtPoint: mouse,
                belowWindowWithWindowNumber: 0isize
            ];
            let window: Option<Retained<AnyObject>> =
                msg_send![&*app, windowWithWindowNumber: number];
            let window = window.ok_or("No plugin window under the mouse")?;
            let on_screen = NSRect::new(mouse, NSSize::new(0.0, 0.0));
            let in_window: NSRect = msg_send![&*window, convertRectFromScreen: on_screen];
            let point = in_window.origin;

            let content: Option<Retained<AnyObject>> = msg_send![&*window, contentView];
            let content = content.ok_or("The window has no content view")?;
            // The content view's superview uses window coordinates.
            let hit: Option<Retained<AnyObject>> = msg_send![&*content, hitTest: point];
            let view = hit.unwrap_or(content);

            let current: Option<Retained<AnyObject>> = msg_send![&*app, currentEvent];
            let usable = current.filter(|e| {
                let kind: usize = msg_send![&**e, type];
                let in_window: isize = msg_send![&**e, windowNumber];
                (kind == LEFT_MOUSE_DOWN || kind == LEFT_MOUSE_DRAGGED) && in_window == number
            });
            let event = match usable {
                Some(e) => e,
                None => {
                    let info: Retained<AnyObject> = msg_send![class!(NSProcessInfo), processInfo];
                    let uptime: f64 = msg_send![&*info, systemUptime];
                    let made: Option<Retained<AnyObject>> = msg_send![
                        class!(NSEvent),
                        mouseEventWithType: LEFT_MOUSE_DRAGGED,
                        location: point,
                        modifierFlags: 0usize,
                        timestamp: uptime,
                        windowNumber: number,
                        context: std::ptr::null_mut::<AnyObject>(),
                        eventNumber: 0isize,
                        clickCount: 1isize,
                        pressure: 1.0f32
                    ];
                    made.ok_or("Could not make a mouse event for the drag")?
                }
            };

            let url = NSURL::fileURLWithPath(&NSString::from_str(&path));
            let item: Allocated<AnyObject> = msg_send![class!(NSDraggingItem), alloc];
            let item: Option<Retained<AnyObject>> =
                msg_send![item, initWithPasteboardWriter: &*url];
            let item = item.ok_or("Could not make the drag item")?;

            let workspace: Retained<AnyObject> = msg_send![class!(NSWorkspace), sharedWorkspace];
            let icon: Retained<AnyObject> =
                msg_send![&*workspace, iconForFile: &*NSString::from_str(&path)];
            let local: NSPoint =
                msg_send![&*view, convertPoint: point, fromView: std::ptr::null_mut::<AnyObject>()];
            let frame = NSRect::new(
                NSPoint::new(local.x - ICON / 2.0, local.y - ICON / 2.0),
                NSSize::new(ICON, ICON),
            );
            let _: () = msg_send![&*item, setDraggingFrame: frame, contents: &*icon];

            let items: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*item];
            let session: Option<Retained<AnyObject>> = msg_send![
                &*view,
                beginDraggingSessionWithItems: &*items,
                event: &*event,
                source: source
            ];
            session
                .map(drop)
                .ok_or_else(|| "AppKit did not start the drag".into())
        }
    }
}
