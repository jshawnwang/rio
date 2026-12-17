// Copyright (c) 2023-present, Raphael Amorim.
//
// This source code is licensed under the MIT license found in the
// LICENSE file in the root directory of this source tree.

//! X-window capture: show a live, view-only copy of an X11 window
//! inside a rectangle of the terminal grid.
//!
//! A program asks through the private APC protocol
//! `ESC _ XW;v=1;op=query|start|rect|stop;... ESC \` (parsed in
//! rio-vt, documented in `specs/x-window-capture.md`). Rio confirms
//! with the user before the first capture of a window — showing
//! title/class/size fetched by Rio itself, never client-supplied
//! strings — then a dedicated thread captures with XComposite +
//! XDamage + XShm and sends damage-only frames (capped ~12 fps) to
//! the UI thread, which draws them through the existing image
//! overlay store. No input is ever injected into the window.
//!
//! Honesty note: Rio cannot tell which program in the pane sent a
//! request; the confirm dialog is the gate. A multiplexer that
//! wants owner-only control strips this sequence from pane output
//! and emits it itself only after its own user picks a window.

use crate::event::{EventProxy, RioEvent, RioEventType, WindowId};
use rio_backend::event::{XWindowOp, XWindowRequest};
use rio_backend::sugarloaf::text::DrawOpts;
use rio_backend::sugarloaf::{GraphicOverlay, Sugarloaf};
use rustc_hash::FxHashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Image-store key (below the route shift) reserved for capture
/// frames. Atlas ids count up from 0 above `1 << 32` and kitty ids
/// fill the u32 space, so the top of the 33-bit key space is the
/// one slot neither allocator reaches in practice.
pub const XWINDOW_IMAGE_KEY: u64 = (1 << 33) - 1;

/// Reserved `image_overlays` panel key per route. The kitty/atlas
/// rebuild clears the panel's own vec; a disjoint key keeps the
/// capture overlay from being wiped (or wiping placements).
pub fn overlay_panel_key(route_id: usize) -> usize {
    usize::MAX - route_id
}

const MAX_FRAME_WIDTH: u32 = 1920;
const MAX_FRAME_HEIGHT: u32 = 1200;
const FRAME_INTERVAL: std::time::Duration = std::time::Duration::from_millis(83);

#[cfg(all(feature = "x11", target_os = "linux"))]
const COMPILED_IN: bool = true;
#[cfg(not(all(feature = "x11", target_os = "linux")))]
const COMPILED_IN: bool = false;

/// Whether capture can run at all: compiled in, an X display is
/// reachable, and Rio itself is an X11 window (`own_xid`), which is
/// what rules out a native Wayland session with `DISPLAY` set for
/// XWayland clients.
pub fn supported(own_xid: Option<u32>) -> bool {
    COMPILED_IN
        && own_xid.is_some()
        && std::env::var_os("DISPLAY").is_some_and(|d| !d.is_empty())
}

/// Title/class/size of the target window, fetched by Rio over its
/// own X connection for the confirm dialog.
#[derive(Debug, Clone)]
pub struct WindowInfo {
    pub title: String,
    pub class: String,
    pub width: u16,
    pub height: u16,
}

struct Capture {
    col: u16,
    row: u16,
    cols: u16,
    rows: u16,
    hidden: bool,
    stop: Arc<AtomicBool>,
    /// Rect size in physical pixels, updated by the renderer; the
    /// capture thread scales frames to fit it.
    target_px: Arc<Mutex<(u32, u32)>>,
    frame_size: Option<(u32, u32)>,
}

struct Pending {
    route_id: usize,
    request: XWindowRequest,
    info: WindowInfo,
    proxy: EventProxy,
    window_id: WindowId,
}

/// Per-window capture state, owned by the renderer.
#[derive(Default)]
pub struct XWindowState {
    captures: FxHashMap<usize, Capture>,
    /// Last window id the user confirmed in this Rio window;
    /// starting capture of a different window re-confirms.
    confirmed_xid: Option<u32>,
    pending: Option<Pending>,
}

impl XWindowState {
    pub fn is_confirm_active(&self) -> bool {
        self.pending.is_some()
    }

    pub fn has_capture(&self, route_id: usize) -> bool {
        self.captures.contains_key(&route_id)
    }

    /// Handle one protocol request. Never replies: the synchronous
    /// `op=query` ack in rio-vt is the only reply in the protocol.
    /// A `start` ack would arrive asynchronously during TUI
    /// runtime and leak into the program as typed input, so
    /// success and failure (unsupported / self / nowindow /
    /// denied) are all silent — the confirm dialog and the
    /// capture appearing (or not) are the feedback.
    pub fn handle_request(
        &mut self,
        route_id: usize,
        request: XWindowRequest,
        proxy: EventProxy,
        window_id: WindowId,
        own_xid: Option<u32>,
    ) {
        match request.op {
            // `op=query` is acked synchronously in rio-vt (parser
            // order, ahead of the client's DA1 fence) and never
            // reaches the frontend; this arm is defensive only.
            XWindowOp::Query => {}
            XWindowOp::Start => {
                if !supported(own_xid) || own_xid == Some(request.xid) {
                    return;
                }
                let Ok(info) = fetch_window_info(request.xid) else {
                    return;
                };
                if self.confirmed_xid == Some(request.xid) {
                    self.start_capture(route_id, request, proxy, window_id);
                } else {
                    self.pending = Some(Pending {
                        route_id,
                        request,
                        info,
                        proxy,
                        window_id,
                    });
                }
            }
            XWindowOp::Rect => {
                if let Some(capture) = self.captures.get_mut(&route_id) {
                    capture.col = request.col;
                    capture.row = request.row;
                    capture.cols = request.cols;
                    capture.rows = request.rows;
                    capture.hidden = request.hidden;
                }
            }
            XWindowOp::Stop => {
                self.stop_capture(route_id);
            }
        }
    }

    /// The user confirmed the pending capture. Starts it silently;
    /// returns whether a capture was pending.
    pub fn confirm_pending(&mut self) -> bool {
        let Some(pending) = self.pending.take() else {
            return false;
        };
        self.confirmed_xid = Some(pending.request.xid);
        self.start_capture(
            pending.route_id,
            pending.request,
            pending.proxy,
            pending.window_id,
        );
        true
    }

    /// The user refused the pending capture. Silent; returns
    /// whether a capture was pending.
    pub fn cancel_pending(&mut self) -> bool {
        self.pending.take().is_some()
    }

    fn start_capture(
        &mut self,
        route_id: usize,
        request: XWindowRequest,
        proxy: EventProxy,
        window_id: WindowId,
    ) {
        self.stop_capture(route_id);
        let stop = Arc::new(AtomicBool::new(false));
        let target_px = Arc::new(Mutex::new((0, 0)));
        spawn_capture_thread(
            route_id,
            request.xid,
            proxy,
            window_id,
            stop.clone(),
            target_px.clone(),
        );
        self.captures.insert(
            route_id,
            Capture {
                col: request.col,
                row: request.row,
                cols: request.cols,
                rows: request.rows,
                hidden: request.hidden,
                stop,
                target_px,
                frame_size: None,
            },
        );
    }

    /// Stop the capture on `route_id`, if any. Returns whether one
    /// was running (the caller then clears the overlay + pixels).
    pub fn stop_capture(&mut self, route_id: usize) -> bool {
        if let Some(capture) = self.captures.remove(&route_id) {
            capture.stop.store(true, Ordering::Relaxed);
            true
        } else {
            false
        }
    }

    pub fn on_frame(&mut self, route_id: usize, width: u32, height: u32) {
        if let Some(capture) = self.captures.get_mut(&route_id) {
            capture.frame_size = Some((width, height));
        }
    }

    /// Routes with a running capture (for tab-close pruning).
    pub fn capture_routes(&self) -> Vec<usize> {
        self.captures.keys().copied().collect()
    }

    /// The overlay for `route_id`'s panel this frame, letterboxed
    /// into the requested cell rect, or `None` when hidden, not
    /// started, or no frame has arrived yet. Also publishes the
    /// rect's pixel size as the capture thread's scale target.
    pub fn overlay_for(
        &self,
        route_id: usize,
        origin_x: f32,
        origin_y: f32,
        cell_width: f32,
        cell_height: f32,
    ) -> Option<GraphicOverlay> {
        let capture = self.captures.get(&route_id)?;
        let rect_w = capture.cols as f32 * cell_width;
        let rect_h = capture.rows as f32 * cell_height;
        if let Ok(mut target) = capture.target_px.lock() {
            *target = (rect_w.max(0.0) as u32, rect_h.max(0.0) as u32);
        }
        if capture.hidden {
            return None;
        }
        let (frame_w, frame_h) = capture.frame_size?;
        let (x, y, width, height) = letterbox(
            origin_x + capture.col as f32 * cell_width,
            origin_y + capture.row as f32 * cell_height,
            rect_w,
            rect_h,
            frame_w,
            frame_h,
        );
        Some(GraphicOverlay {
            image_id: rio_backend::sugarloaf::route_image_key(
                route_id,
                XWINDOW_IMAGE_KEY,
            ),
            x,
            y,
            width,
            height,
            // Above text, below modal overlays (drawn later).
            z_index: 1,
            source_rect: GraphicOverlay::FULL_SOURCE_RECT,
        })
    }

    /// Draw the first-capture confirm dialog, if one is pending.
    /// `dimensions` is `(window_width, window_height, scale_factor)`.
    pub fn render_confirm(&self, sugarloaf: &mut Sugarloaf, dimensions: (f32, f32, f32)) {
        let Some(pending) = &self.pending else {
            return;
        };
        let (width, height, scale) = dimensions;
        let win_w = width / scale;
        let win_h = height / scale;

        let title = if pending.info.title.is_empty() {
            "(untitled window)".to_string()
        } else {
            pending.info.title.clone()
        };
        let lines = [
            "Share this window in the pane?".to_string(),
            title,
            format!(
                "{}  ·  {}×{}  ·  view only",
                if pending.info.class.is_empty() {
                    "unknown class"
                } else {
                    &pending.info.class
                },
                pending.info.width,
                pending.info.height
            ),
            "yes (y)  /  no (n)".to_string(),
        ];

        let opts = |font_size: f32, color: [u8; 4], bold: bool| DrawOpts {
            font_size,
            color,
            bold,
            ..DrawOpts::default()
        };
        let heading_opts = opts(14.0, [255, 255, 255, 255], true);
        let body_opts = opts(13.0, [237, 237, 237, 255], false);
        let dim_opts = opts(12.0, [166, 166, 166, 255], false);

        let padding = 16.0;
        let line_h = 20.0;
        let ui = sugarloaf.text_mut();
        let text_w = lines
            .iter()
            .enumerate()
            .map(|(i, line)| {
                ui.measure(line, if i == 0 { &heading_opts } else { &body_opts })
            })
            .fold(0.0_f32, f32::max);
        let box_w = (text_w + padding * 2.0).min((win_w - 32.0).max(0.0));
        let box_h = line_h * lines.len() as f32 + padding * 2.0;
        let box_x = ((win_w - box_w) / 2.0).max(0.0);
        let box_y = ((win_h - box_h) / 2.0).max(0.0);

        sugarloaf.rect(None, 0.0, 0.0, win_w, win_h, [0.0, 0.0, 0.0, 0.55], 0.0, 20);
        sugarloaf.rounded_rect(
            None,
            box_x,
            box_y,
            box_w,
            box_h,
            [0.08, 0.08, 0.08, 0.98],
            0.0,
            8.0,
            20,
        );

        let ui = sugarloaf.text_mut();
        for (i, line) in lines.iter().enumerate() {
            let line_opts = match i {
                0 => &heading_opts,
                2 | 3 => &dim_opts,
                _ => &body_opts,
            };
            ui.draw(
                box_x + padding,
                box_y + padding + line_h * i as f32,
                line,
                line_opts,
            );
        }
    }
}

/// Fit `frame_w`×`frame_h` inside the rect, preserving aspect,
/// centered. Returns `(x, y, width, height)`.
pub fn letterbox(
    rect_x: f32,
    rect_y: f32,
    rect_w: f32,
    rect_h: f32,
    frame_w: u32,
    frame_h: u32,
) -> (f32, f32, f32, f32) {
    if rect_w <= 0.0 || rect_h <= 0.0 || frame_w == 0 || frame_h == 0 {
        return (rect_x, rect_y, 0.0, 0.0);
    }
    let scale = (rect_w / frame_w as f32).min(rect_h / frame_h as f32);
    let width = frame_w as f32 * scale;
    let height = frame_h as f32 * scale;
    (
        rect_x + (rect_w - width) / 2.0,
        rect_y + (rect_h - height) / 2.0,
        width,
        height,
    )
}

/// Output size for a `src_w`×`src_h` frame: fit inside the target
/// rect (when known) and inside the hard cap, never upscale.
pub fn scaled_size(src_w: u32, src_h: u32, target: (u32, u32)) -> (u32, u32) {
    let box_w = if target.0 > 0 {
        target.0.min(MAX_FRAME_WIDTH)
    } else {
        MAX_FRAME_WIDTH
    };
    let box_h = if target.1 > 0 {
        target.1.min(MAX_FRAME_HEIGHT)
    } else {
        MAX_FRAME_HEIGHT
    };
    if src_w <= box_w && src_h <= box_h {
        return (src_w.max(1), src_h.max(1));
    }
    let scale = (box_w as f64 / src_w as f64).min(box_h as f64 / src_h as f64);
    (
        ((src_w as f64 * scale) as u32).clamp(1, box_w),
        ((src_h as f64 * scale) as u32).clamp(1, box_h),
    )
}

/// Convert a ZPixmap BGRX/BGRA buffer (`stride` bytes per row) to
/// RGBA at `out_w`×`out_h`, nearest-neighbor. Alpha is forced
/// opaque for depth 24; depth 32 keeps the source alpha.
pub fn convert_scale_bgrx(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    stride: usize,
    depth: u8,
    out_w: u32,
    out_h: u32,
) -> Vec<u8> {
    let mut out = vec![0u8; (out_w * out_h * 4) as usize];
    if src_w == 0 || src_h == 0 || out_w == 0 || out_h == 0 {
        return out;
    }
    for oy in 0..out_h {
        let sy = (oy as u64 * src_h as u64 / out_h as u64) as usize;
        let row = sy * stride;
        for ox in 0..out_w {
            let sx = (ox as u64 * src_w as u64 / out_w as u64) as usize;
            let si = row + sx * 4;
            let di = ((oy * out_w + ox) * 4) as usize;
            if si + 3 < src.len() {
                out[di] = src[si + 2];
                out[di + 1] = src[si + 1];
                out[di + 2] = src[si];
                out[di + 3] = if depth == 32 { src[si + 3] } else { 255 };
            }
        }
    }
    out
}

#[cfg(all(feature = "x11", target_os = "linux"))]
fn fetch_window_info(xid: u32) -> Result<WindowInfo, String> {
    x11::fetch_window_info(xid)
}

#[cfg(not(all(feature = "x11", target_os = "linux")))]
fn fetch_window_info(_xid: u32) -> Result<WindowInfo, String> {
    Err("unsupported".to_string())
}

#[cfg(all(feature = "x11", target_os = "linux"))]
fn spawn_capture_thread(
    route_id: usize,
    xid: u32,
    proxy: EventProxy,
    window_id: WindowId,
    stop: Arc<AtomicBool>,
    target_px: Arc<Mutex<(u32, u32)>>,
) {
    std::thread::Builder::new()
        .name(format!("rio-xwindow-{route_id}"))
        .spawn(move || {
            x11::capture_loop(route_id, xid, proxy, window_id, stop, target_px)
        })
        .ok();
}

#[cfg(not(all(feature = "x11", target_os = "linux")))]
fn spawn_capture_thread(
    _route_id: usize,
    _xid: u32,
    _proxy: EventProxy,
    _window_id: WindowId,
    _stop: Arc<AtomicBool>,
    _target_px: Arc<Mutex<(u32, u32)>>,
) {
}

#[cfg(all(feature = "x11", target_os = "linux"))]
mod x11 {
    use super::*;
    use x11rb::connection::Connection;
    use x11rb::protocol::composite::{ConnectionExt as _, Redirect};
    use x11rb::protocol::damage::{ConnectionExt as _, ReportLevel};
    use x11rb::protocol::shm::{ConnectionExt as _, Seg};
    use x11rb::protocol::xproto::{
        AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, EventMask,
    };
    use x11rb::protocol::Event;
    use x11rb::rust_connection::RustConnection;

    fn connect() -> Result<RustConnection, String> {
        RustConnection::connect(None)
            .map(|(conn, _screen)| conn)
            .map_err(|e| format!("connect: {e}"))
    }

    fn sanitize(text: &str) -> String {
        text.chars()
            .filter(|c| !c.is_control())
            .take(120)
            .collect::<String>()
            .trim()
            .to_string()
    }

    fn get_text_property(
        conn: &RustConnection,
        xid: u32,
        property: u32,
        type_: u32,
    ) -> Option<String> {
        let reply = conn
            .get_property(false, xid, property, type_, 0, 1024)
            .ok()?
            .reply()
            .ok()?;
        if reply.value.is_empty() {
            return None;
        }
        Some(sanitize(&String::from_utf8_lossy(&reply.value)))
    }

    pub fn fetch_window_info(xid: u32) -> Result<WindowInfo, String> {
        let conn = connect()?;
        let geometry = conn
            .get_geometry(xid)
            .map_err(|e| e.to_string())?
            .reply()
            .map_err(|e| e.to_string())?;
        let utf8_string = conn
            .intern_atom(false, b"UTF8_STRING")
            .map_err(|e| e.to_string())?
            .reply()
            .map_err(|e| e.to_string())?
            .atom;
        let net_wm_name = conn
            .intern_atom(false, b"_NET_WM_NAME")
            .map_err(|e| e.to_string())?
            .reply()
            .map_err(|e| e.to_string())?
            .atom;
        let title = get_text_property(&conn, xid, net_wm_name, utf8_string)
            .filter(|t| !t.is_empty())
            .or_else(|| {
                get_text_property(
                    &conn,
                    xid,
                    u32::from(AtomEnum::WM_NAME),
                    u32::from(AtomEnum::STRING),
                )
            })
            .unwrap_or_default();
        // WM_CLASS is "instance\0class\0"; show the class half.
        let class = conn
            .get_property(
                false,
                xid,
                u32::from(AtomEnum::WM_CLASS),
                u32::from(AtomEnum::STRING),
                0,
                256,
            )
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map(|reply| {
                let parts: Vec<&[u8]> = reply.value.split(|b| *b == 0).collect();
                let raw = parts.get(1).copied().unwrap_or(&reply.value);
                sanitize(&String::from_utf8_lossy(raw))
            })
            .unwrap_or_default();
        Ok(WindowInfo {
            title,
            class,
            width: geometry.width,
            height: geometry.height,
        })
    }

    struct ShmSegment {
        seg: Seg,
        shmid: i32,
        ptr: *mut u8,
        size: usize,
    }

    // The segment is only touched from the capture thread that
    // owns it; the raw pointer never leaves that thread.
    unsafe impl Send for ShmSegment {}

    impl ShmSegment {
        fn new(conn: &RustConnection, size: usize) -> Result<Self, String> {
            let shmid =
                unsafe { libc::shmget(libc::IPC_PRIVATE, size, libc::IPC_CREAT | 0o600) };
            if shmid < 0 {
                return Err("shmget failed".to_string());
            }
            let ptr = unsafe { libc::shmat(shmid, std::ptr::null(), 0) };
            if ptr == (-1isize) as *mut libc::c_void {
                unsafe { libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut()) };
                return Err("shmat failed".to_string());
            }
            // Mark for destruction now; it lives until both we and
            // the X server detach, so no segment leaks on crash.
            unsafe { libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut()) };
            let seg = conn.generate_id().map_err(|e| e.to_string())?;
            conn.shm_attach(seg, shmid as u32, false) // server writes pixels into the segment
                .map_err(|e| e.to_string())?
                .check()
                .map_err(|e| e.to_string())?;
            Ok(Self {
                seg,
                shmid,
                ptr: ptr as *mut u8,
                size,
            })
        }

        fn as_slice(&self, len: usize) -> &[u8] {
            unsafe { std::slice::from_raw_parts(self.ptr, len.min(self.size)) }
        }

        fn destroy(self, conn: &RustConnection) {
            let _ = conn.shm_detach(self.seg);
            unsafe { libc::shmdt(self.ptr as *const libc::c_void) };
            let _ = self.shmid;
        }
    }

    pub struct CaptureSession {
        conn: RustConnection,
        xid: u32,
        pixmap: u32,
        damage: u32,
        width: u16,
        height: u16,
        shm: Option<ShmSegment>,
    }

    impl CaptureSession {
        pub fn open(xid: u32) -> Result<Self, String> {
            let conn = connect()?;
            conn.composite_query_version(0, 4)
                .map_err(|e| e.to_string())?
                .reply()
                .map_err(|e| e.to_string())?;
            conn.damage_query_version(1, 1)
                .map_err(|e| e.to_string())?
                .reply()
                .map_err(|e| e.to_string())?;
            conn.shm_query_version()
                .map_err(|e| e.to_string())?
                .reply()
                .map_err(|e| e.to_string())?;

            let geometry = conn
                .get_geometry(xid)
                .map_err(|e| e.to_string())?
                .reply()
                .map_err(|e| e.to_string())?;

            // Automatic: the window stays visible where it is;
            // Rio only reads its off-screen pixmap. This is what
            // keeps move/occlude/other-workspace live.
            conn.composite_redirect_window(xid, Redirect::AUTOMATIC)
                .map_err(|e| e.to_string())?
                .check()
                .map_err(|e| e.to_string())?;

            let pixmap = conn.generate_id().map_err(|e| e.to_string())?;
            conn.composite_name_window_pixmap(xid, pixmap)
                .map_err(|e| e.to_string())?
                .check()
                .map_err(|e| e.to_string())?;

            let damage = conn.generate_id().map_err(|e| e.to_string())?;
            conn.damage_create(damage, xid, ReportLevel::NON_EMPTY)
                .map_err(|e| e.to_string())?
                .check()
                .map_err(|e| e.to_string())?;

            let aux =
                ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY);
            conn.change_window_attributes(xid, &aux)
                .map_err(|e| e.to_string())?
                .check()
                .map_err(|e| e.to_string())?;

            Ok(Self {
                conn,
                xid,
                pixmap,
                damage,
                width: geometry.width,
                height: geometry.height,
                shm: None,
            })
        }

        fn refresh_pixmap(&mut self) -> Result<(), String> {
            let geometry = self
                .conn
                .get_geometry(self.xid)
                .map_err(|e| e.to_string())?
                .reply()
                .map_err(|e| e.to_string())?;
            self.width = geometry.width;
            self.height = geometry.height;
            let pixmap = self.conn.generate_id().map_err(|e| e.to_string())?;
            self.conn
                .composite_name_window_pixmap(self.xid, pixmap)
                .map_err(|e| e.to_string())?
                .check()
                .map_err(|e| e.to_string())?;
            let _ = self.conn.free_pixmap(self.pixmap);
            self.pixmap = pixmap;
            Ok(())
        }

        /// Grab one frame, scaled to fit `target` pixels.
        /// Returns `(width, height, rgba)`.
        pub fn grab(
            &mut self,
            target: (u32, u32),
        ) -> Result<(u32, u32, Vec<u8>), String> {
            let (w, h) = (self.width as u32, self.height as u32);
            if w == 0 || h == 0 {
                return Err("window has no size".to_string());
            }
            // Rows may be padded; budget 4 bytes/px plus padding.
            let needed = ((w + 8) * h * 4) as usize;
            if needed > 256 * 1024 * 1024 {
                return Err("window too large to capture".to_string());
            }
            if self.shm.as_ref().is_none_or(|shm| shm.size < needed) {
                if let Some(old) = self.shm.take() {
                    old.destroy(&self.conn);
                }
                self.shm = Some(ShmSegment::new(&self.conn, needed)?);
            }
            let shm = self.shm.as_ref().unwrap();
            let reply = self
                .conn
                .shm_get_image(
                    self.pixmap,
                    0,
                    0,
                    self.width,
                    self.height,
                    u32::MAX,
                    2, // ZPixmap
                    shm.seg,
                    0,
                )
                .map_err(|e| e.to_string())?
                .reply()
                .map_err(|e| e.to_string())?;
            if reply.depth != 24 && reply.depth != 32 {
                return Err(format!("unsupported depth {}", reply.depth));
            }
            let stride = if h > 0 {
                (reply.size as usize) / (h as usize)
            } else {
                (w * 4) as usize
            };
            let src = shm.as_slice(reply.size as usize);
            let (out_w, out_h) = scaled_size(w, h, target);
            let rgba = convert_scale_bgrx(src, w, h, stride, reply.depth, out_w, out_h);
            Ok((out_w, out_h, rgba))
        }

        pub(crate) fn close(mut self) {
            if let Some(shm) = self.shm.take() {
                shm.destroy(&self.conn);
            }
            let _ = self.conn.damage_destroy(self.damage);
            let _ = self.conn.free_pixmap(self.pixmap);
            let _ = self
                .conn
                .composite_unredirect_window(self.xid, Redirect::AUTOMATIC);
            let _ = self.conn.flush();
        }
    }

    pub fn capture_loop(
        route_id: usize,
        xid: u32,
        proxy: EventProxy,
        window_id: WindowId,
        stop: Arc<AtomicBool>,
        target_px: Arc<Mutex<(u32, u32)>>,
    ) {
        let mut session = match CaptureSession::open(xid) {
            Ok(session) => session,
            Err(reason) => {
                proxy.send_event(
                    RioEventType::Rio(RioEvent::XWindowEnded { route_id, reason }),
                    window_id,
                );
                return;
            }
        };

        let mut dirty = true; // first frame
        let mut last_frame: Option<std::time::Instant> = None;
        let mut ended: Option<String> = None;

        while !stop.load(Ordering::Relaxed) {
            // Drain pending X events without blocking, so the
            // stop flag and the fps cap stay responsive. A static
            // window produces no events and no frames.
            match session.conn.poll_for_event() {
                Ok(Some(Event::DamageNotify(_))) => {
                    dirty = true;
                    let _ = session.conn.damage_subtract(session.damage, 0u32, 0u32);
                }
                Ok(Some(Event::ConfigureNotify(event))) => {
                    if event.window == xid
                        && (event.width != session.width
                            || event.height != session.height)
                    {
                        if let Err(reason) = session.refresh_pixmap() {
                            ended = Some(reason);
                            break;
                        }
                        dirty = true;
                    }
                }
                Ok(Some(Event::DestroyNotify(event))) => {
                    if event.window == xid {
                        ended = Some("window closed".to_string());
                        break;
                    }
                }
                Ok(Some(_)) => {}
                Ok(None) => {
                    if !dirty {
                        std::thread::sleep(std::time::Duration::from_millis(16));
                    }
                }
                Err(e) => {
                    ended = Some(format!("x connection: {e}"));
                    break;
                }
            }

            if dirty && last_frame.is_none_or(|t| t.elapsed() >= FRAME_INTERVAL) {
                let target = target_px.lock().map(|t| *t).unwrap_or((0, 0));
                match session.grab(target) {
                    Ok((width, height, pixels)) => {
                        proxy.send_event(
                            RioEventType::Rio(RioEvent::XWindowFrame {
                                route_id,
                                width,
                                height,
                                pixels: Arc::new(pixels),
                            }),
                            window_id,
                        );
                        dirty = false;
                        last_frame = Some(std::time::Instant::now());
                    }
                    Err(reason) => {
                        // A grab can fail transiently while the
                        // window is being resized/unmapped; keep
                        // the last frame and retry on next damage
                        // unless the window is simply gone.
                        log::debug!("xwindow grab failed: {reason}");
                        dirty = false;
                        last_frame = Some(std::time::Instant::now());
                    }
                }
            } else if dirty {
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
        }

        session.close();
        if let Some(reason) = ended {
            if !stop.load(Ordering::Relaxed) {
                proxy.send_event(
                    RioEventType::Rio(RioEvent::XWindowEnded { route_id, reason }),
                    window_id,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letterbox_centers_and_preserves_aspect() {
        // 16:9 frame in a square rect: full width, centered rows.
        let (x, y, w, h) = letterbox(100.0, 50.0, 200.0, 200.0, 1600, 900);
        assert_eq!((x, w), (100.0, 200.0));
        assert!((h - 112.5).abs() < 0.01);
        assert!((y - 93.75).abs() < 0.01);
        assert_eq!(letterbox(0.0, 0.0, 0.0, 10.0, 10, 10).2, 0.0);
    }

    #[test]
    fn scaled_size_caps_and_never_upscales() {
        assert_eq!(scaled_size(800, 600, (0, 0)), (800, 600));
        assert_eq!(scaled_size(3840, 2160, (0, 0)), (1920, 1080));
        assert_eq!(scaled_size(1600, 900, (400, 400)), (400, 225));
        assert_eq!(scaled_size(100, 50, (400, 400)), (100, 50));
    }

    #[test]
    fn convert_bgrx_to_rgba_with_stride_and_scale() {
        // 2x1 BGRX, stride padded to 12 bytes.
        let src = [0, 0, 255, 0, 255, 0, 0, 0, 9, 9, 9, 9];
        let out = convert_scale_bgrx(&src, 2, 1, 12, 24, 2, 1);
        assert_eq!(out, vec![255, 0, 0, 255, 0, 0, 255, 255]);
        // Downscale to 1x1 picks the first pixel.
        let out = convert_scale_bgrx(&src, 2, 1, 12, 32, 1, 1);
        assert_eq!(out, vec![255, 0, 0, 0]);
    }

    #[test]
    fn confirm_and_cancel_without_pending_are_silent_noops() {
        // No ack exists to send: start success/failure is silent,
        // the query ack in rio-vt is the protocol's only reply.
        let mut state = XWindowState::default();
        assert!(!state.confirm_pending());
        assert!(!state.cancel_pending());
        assert!(!state.is_confirm_active());
    }

    /// Real X grab against a dummy window. Skips without DISPLAY;
    /// run under Xvfb for evidence:
    /// `Xvfb :99 & DISPLAY=:99 cargo test -p rioterm xwindow`
    #[cfg(all(feature = "x11", target_os = "linux"))]
    #[test]
    fn x11_grab_dummy_window() {
        if std::env::var_os("DISPLAY").is_none() {
            eprintln!("skipping: no DISPLAY");
            return;
        }
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::{ConnectionExt as _, CreateWindowAux, WindowClass};
        let (conn, screen_num) =
            x11rb::rust_connection::RustConnection::connect(None).unwrap();
        let screen = &conn.setup().roots[screen_num];
        let wid = conn.generate_id().unwrap();
        // Solid red background (0xRRGGBB in the usual visual).
        let aux = CreateWindowAux::new().background_pixel(0x00ff0000);
        conn.create_window(
            screen.root_depth,
            wid,
            screen.root,
            0,
            0,
            64,
            48,
            0,
            WindowClass::INPUT_OUTPUT,
            screen.root_visual,
            &aux,
        )
        .unwrap()
        .check()
        .unwrap();
        conn.map_window(wid).unwrap().check().unwrap();
        conn.flush().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(100));

        let info = super::x11::fetch_window_info(wid).unwrap();
        assert_eq!((info.width, info.height), (64, 48));

        let mut session = super::x11::CaptureSession::open(wid).unwrap();
        let (w, h, pixels) = session.grab((0, 0)).unwrap();
        assert_eq!((w, h), (64, 48));
        assert_eq!(pixels.len(), 64 * 48 * 4);
        // Center pixel is red-dominant and opaque.
        let center = ((24 * 64 + 32) * 4) as usize;
        assert!(pixels[center] > 200, "r={}", pixels[center]);
        assert!(pixels[center + 1] < 60, "g={}", pixels[center + 1]);
        assert_eq!(pixels[center + 3], 255);
        session.close();
        conn.destroy_window(wid).unwrap();
        conn.flush().unwrap();
    }
}
