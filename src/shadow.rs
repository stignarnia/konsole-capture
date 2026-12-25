//! The window's shadow. The title bar is our own, so no decoration supplies one. Drawing it inside
//! the window would need a transparent margin, which puts KWin's blur in the wrong place. Instead
//! KWin gets the shadow as nine tiles and draws it outside the window, as it does for decorations.

use crate::konsole::runtime_dir;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use std::{fs, io::Write, os::fd::AsFd};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    backend::{Backend, ObjectId},
    delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer,
        wl_registry::{self, WlRegistry},
        wl_shm::{Format, WlShm},
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface,
    },
};
use wayland_protocols_plasma::shadow::client::{
    org_kde_kwin_shadow::OrgKdeKwinShadow, org_kde_kwin_shadow_manager::OrgKdeKwinShadowManager,
};

/// How far inside a corner the shadow still changes along the edge.
const INNER: i32 = 64;

/// Fitted to screenshots of the shadow Klassy gives a normal window.
const SPREAD: f32 = 0.47;
const STRENGTH: f32 = 0.93;

/// The shadow sizes Breeze and Klassy offer: drop, blur radius and strength.
#[derive(Clone, Copy)]
pub struct Shape {
    drop: f32,
    radius: f32,
    strength: f32,
    /// A second, tighter shadow of half the radius and drop.
    contact: f32,
}

impl Shape {
    pub fn named(name: Option<&str>) -> Option<Self> {
        let (drop, radius, strength, contact) = match name {
            Some("ShadowNone") => return None,
            Some("ShadowSmall") => (4., 16., 1.0, 0.4),
            Some("ShadowMedium") => (8., 32., 0.9, 0.3),
            Some("ShadowVeryLarge") => (16., 64., 0.7, 0.1),
            _ => (12., 48., 0.8, 0.2),
        };
        Some(Self { drop, radius, strength, contact })
    }

    /// Darkness at a point, for a window from (0, 0) to (w, h) with rounded corners.
    fn at(&self, x: f32, y: f32, w: f32, h: f32, corner: f32) -> f32 {
        let blurred = |drop: f32, radius: f32| {
            let s = radius * SPREAD;
            let side = |v: f32, len: f32| gauss(v / s) - gauss((v - len) / s);
            // The rounding takes a sliver off each corner: its area, spread from its middle.
            let sliver = 0.2146 * corner * corner / (std::f32::consts::TAU * s * s);
            let mid = 0.2234 * corner;
            let near = |v: f32, len: f32| {
                let bell = |d: f32| (-d * d / (2. * s * s)).exp();
                bell(v - mid) + bell(v - len + mid)
            };
            let cut = sliver * near(x, w) * near(y - drop, h);
            (side(x, w) * side(y - drop, h) - cut).max(0.)
        };
        let far = self.strength * blurred(self.drop, self.radius);
        let near = self.contact * blurred(self.drop / 2., self.radius / 2.);
        // Nothing under the window itself, or it would show through the glass.
        let dx = (corner - x).max(x - (w - corner)).max(0.);
        let dy = (corner - y).max(y - (h - corner)).max(0.);
        let outside = if dx > 0. && dy > 0. {
            dx.hypot(dy) - corner
        } else {
            (-x).max(x - w).max(-y).max(y - h)
        };
        STRENGTH * (1. - (1. - far) * (1. - near)) * (outside + 0.5).clamp(0., 1.)
    }
}

/// Share of a normal distribution below `v` (Abramowitz & Stegun 26.2.17).
fn gauss(v: f32) -> f32 {
    let t = 1. / (1. + 0.2316419 * v.abs());
    let tail = 0.3989423
        * (-v * v / 2.).exp()
        * t
        * (0.3193815 + t * (-0.3565638 + t * (1.7814779 + t * (-1.821256 + t * 1.3302744))));
    if v > 0. { 1. - tail } else { tail }
}

struct State;
impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlBuffer);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: OrgKdeKwinShadowManager);
delegate_noop!(State: OrgKdeKwinShadow);

pub struct Shadow {
    connection: Connection,
    queue: EventQueue<State>,
    manager: OrgKdeKwinShadowManager,
    surface: WlSurface,
    /// Left, top, right, bottom.
    reach: [i32; 4],
    /// Clockwise from the top left corner.
    tiles: Vec<WlBuffer>,
    current: Option<OrgKdeKwinShadow>,
}

impl Shadow {
    /// None where there is no such thing: X11, or a compositor other than KWin.
    pub fn new(window: &gpui::Window, shape: Shape, corner: f32) -> Option<Self> {
        let RawDisplayHandle::Wayland(display) = window.display_handle().ok()?.as_raw() else {
            return None;
        };
        let RawWindowHandle::Wayland(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
        else {
            return None;
        };
        // SAFETY: both pointers come from GPUI's live connection and window. The connection is
        // borrowed, not owned, and this value is dropped with the view, before the window.
        let connection = Connection::from_backend(unsafe {
            Backend::from_foreign_display(display.display.as_ptr().cast())
        });
        let id = unsafe {
            ObjectId::from_ptr(WlSurface::interface(), handle.surface.as_ptr().cast()).ok()?
        };
        let surface = WlSurface::from_id(&connection, id).ok()?;
        let (globals, queue) = registry_queue_init::<State>(&connection).ok()?;
        let qh = queue.handle();
        let manager: OrgKdeKwinShadowManager = globals.bind(&qh, 1..=2, ()).ok()?;
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).ok()?;

        let r = shape.radius as i32;
        let d = shape.drop as i32;
        let reach @ [left, top, right, bottom] = [r, r - d, r, r + d];
        // Drawn for a window with room for both corners and one plain pixel between them.
        let (w, h) = (2 * INNER + 1, 2 * INNER + 1);
        // Where each tile starts and its size, in that window's coordinates.
        let columns = [(-left, left + INNER), (INNER, 1), (w - INNER, right + INNER)];
        let rows = [(-top, top + INNER), (INNER, 1), (h - INNER, bottom + INNER)];
        let (side_l, side_r) = ((-left, left), (w, right));
        let (side_t, side_b) = ((-top, top), (h, bottom));
        let places = [
            (columns[0], rows[0]),
            (columns[1], side_t),
            (columns[2], rows[0]),
            (side_r, rows[1]),
            (columns[2], rows[2]),
            (columns[1], side_b),
            (columns[0], rows[2]),
            (side_l, rows[1]),
        ];
        let tiles = places
            .into_iter()
            .map(|((x0, tw), (y0, th))| {
                let mut pixels = Vec::with_capacity((tw * th * 4) as usize);
                for y in y0..y0 + th {
                    for x in x0..x0 + tw {
                        let a = shape.at(x as f32 + 0.5, y as f32 + 0.5, w as f32, h as f32, corner);
                        pixels.extend([0, 0, 0, (a * 255.).round() as u8]);
                    }
                }
                buffer(&shm, &qh, tw, th, &pixels)
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self { connection, queue, manager, surface, reach, tiles, current: None })
    }

    /// Takes effect with the window's next frame.
    pub fn show(&mut self, on: bool) {
        if on == self.current.is_some() {
            return;
        }
        if on {
            let s = self.manager.create(&self.surface, &self.queue.handle(), ());
            let t = &self.tiles;
            s.attach_top_left(&t[0]);
            s.attach_top(&t[1]);
            s.attach_top_right(&t[2]);
            s.attach_right(&t[3]);
            s.attach_bottom_right(&t[4]);
            s.attach_bottom(&t[5]);
            s.attach_bottom_left(&t[6]);
            s.attach_left(&t[7]);
            let [left, top, right, bottom] = self.reach.map(f64::from);
            s.set_left_offset(left);
            s.set_top_offset(top);
            s.set_right_offset(right);
            s.set_bottom_offset(bottom);
            s.commit();
            self.current = Some(s);
        } else if let Some(s) = self.current.take() {
            self.manager.unset(&self.surface);
            if s.version() >= 2 {
                s.destroy();
            }
        }
        let _ = self.queue.dispatch_pending(&mut State);
        let _ = self.connection.flush();
    }
}

fn buffer(shm: &WlShm, qh: &QueueHandle<State>, w: i32, h: i32, pixels: &[u8]) -> Option<WlBuffer> {
    let path = runtime_dir().join(format!("konsole-capture-shadow-{}", std::process::id()));
    let mut file =
        fs::OpenOptions::new().read(true).write(true).create_new(true).open(&path).ok()?;
    let _ = fs::remove_file(&path);
    file.write_all(pixels).ok()?;
    let pool = shm.create_pool(file.as_fd(), pixels.len() as i32, qh, ());
    let b = pool.create_buffer(0, w, h, w * 4, Format::Argb8888, qh, ());
    pool.destroy();
    Some(b)
}
