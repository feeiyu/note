//! Window gestures. Native backends use GPUI's compositor operation. On X11,
//! GPUI 0.2.2's moveresize requests fail on some XWayland compositors, so follow
//! the held pointer and submit window geometry requests instead.
use gpui::{ResizeEdge, Window};

/// Correct an auxiliary X11 window's initial placement after the WM maps it.
/// Native Wayland does not permit clients to position top-level windows.
/// Other backends use the bounds supplied through WindowOptions.
pub fn center_new_window(title: &str, center: gpui::Point<gpui::Pixels>, scale_factor: f32) {
    #[cfg(target_os = "linux")]
    if gpui::guess_compositor() == "X11"
        && let Err(error) = x11::center_new_window(title, center, scale_factor)
    {
        eprintln!("Cannot center auxiliary window: {error}");
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (title, center, scale_factor);
}

pub fn start_move(window: &mut Window) {
    #[cfg(target_os = "linux")]
    if gpui::guess_compositor() == "X11" && !window.is_maximized() {
        x11::start(None);
        return;
    }
    window.start_window_move();
}

pub fn start_resize(window: &mut Window, edge: ResizeEdge) {
    #[cfg(target_os = "linux")]
    if gpui::guess_compositor() == "X11" {
        x11::start(Some(edge));
        return;
    }
    window.start_window_resize(edge);
}

#[cfg(target_os = "linux")]
mod x11 {
    use super::ResizeEdge;
    use std::{
        sync::atomic::{AtomicBool, Ordering},
        time::Duration,
    };
    use x11rb::{connection::Connection, protocol::xproto::*, rust_connection::RustConnection};

    static DRAGGING: AtomicBool = AtomicBool::new(false);
    type Error = Box<dyn std::error::Error + Send + Sync>;

    pub(super) fn center_new_window(
        title: &str,
        center: gpui::Point<gpui::Pixels>,
        scale_factor: f32,
    ) -> Result<(), Error> {
        let (connection, screen) = x11rb::connect(None)?;
        let root = connection.setup().roots[screen].root;
        let atom = |name: &[u8]| -> Result<u32, Error> {
            Ok(connection.intern_atom(false, name)?.reply()?.atom)
        };
        let clients = atom(b"_NET_CLIENT_LIST")?;
        let pid = atom(b"_NET_WM_PID")?;
        let name = atom(b"_NET_WM_NAME")?;
        let list = connection
            .get_property(false, root, clients, AtomEnum::WINDOW, 0, u32::MAX)?
            .reply()?;
        let mut matches = Vec::new();
        for window in list.value32().into_iter().flatten() {
            let Ok(property) = connection
                .get_property(false, window, pid, AtomEnum::CARDINAL, 0, 1)?
                .reply()
            else {
                continue; // A window may have closed since the client list was read.
            };
            if property.value32().and_then(|mut values| values.next()) != Some(std::process::id()) {
                continue;
            }
            let property = connection
                .get_property(false, window, name, AtomEnum::ANY, 0, 1024)?
                .reply()?;
            if property.value == title.as_bytes() {
                matches.push(window);
            }
        }
        // Never move a different process's window or guess among duplicates.
        let [window] = matches.as_slice() else {
            return Ok(());
        };
        let geometry = connection.get_geometry(*window)?.reply()?;
        let x =
            (f32::from(center.x) * scale_factor - f32::from(geometry.width) / 2.).round() as i32;
        let y =
            (f32::from(center.y) * scale_factor - f32::from(geometry.height) / 2.).round() as i32;
        let event = ClientMessageEvent::new(
            32,
            *window,
            atom(b"_NET_MOVERESIZE_WINDOW")?,
            // Static gravity, x/y only, source=application. Preserve actual size.
            [10 | (3 << 8) | (1 << 12), x as u32, y as u32, 0, 0],
        );
        connection
            .send_event(
                false,
                root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                event,
            )?
            .check()?;
        connection.flush()?;
        Ok(())
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Geometry {
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    }

    impl Geometry {
        fn dragged(self, edge: Option<ResizeEdge>, dx: i32, dy: i32) -> Self {
            let Some(edge) = edge else {
                return Self {
                    x: self.x + dx,
                    y: self.y + dy,
                    ..self
                };
            };
            let mut result = self;
            let left = matches!(
                edge,
                ResizeEdge::Left | ResizeEdge::TopLeft | ResizeEdge::BottomLeft
            );
            let right = matches!(
                edge,
                ResizeEdge::Right | ResizeEdge::TopRight | ResizeEdge::BottomRight
            );
            let top = matches!(
                edge,
                ResizeEdge::Top | ResizeEdge::TopLeft | ResizeEdge::TopRight
            );
            let bottom = matches!(
                edge,
                ResizeEdge::Bottom | ResizeEdge::BottomLeft | ResizeEdge::BottomRight
            );
            if left || right {
                result.width = (self.width + if left { -dx } else { dx }).clamp(480, 32767);
                if left {
                    result.x += self.width - result.width;
                }
            }
            if top || bottom {
                result.height = (self.height + if top { -dy } else { dy }).clamp(320, 32767);
                if top {
                    result.y += self.height - result.height;
                }
            }
            result
        }
    }

    struct Gesture {
        connection: RustConnection,
        root: u32,
        window: u32,
        atom: u32,
        origin: (i32, i32),
        geometry: Geometry,
    }

    impl Gesture {
        fn capture() -> Result<Self, Error> {
            // GPUI's X11 HasWindowHandle is unimplemented. Resolve only the
            // pointer's client, and refuse windows owned by another process.
            let (connection, screen) = x11rb::connect(None)?;
            let root = connection.setup().roots[screen].root;
            let pid_atom = connection.intern_atom(false, b"_NET_WM_PID")?.reply()?.atom;
            let mut window = root;
            let mut owned = false;
            for _ in 0..16 {
                let child = connection.query_pointer(window)?.reply()?.child;
                if child == 0 {
                    break;
                }
                window = child;
                let pid = connection
                    .get_property(false, window, pid_atom, AtomEnum::CARDINAL, 0, 1)?
                    .reply()?;
                if pid.value32().and_then(|mut values| values.next()) == Some(std::process::id()) {
                    owned = true;
                    break;
                }
            }
            if !owned {
                return Err("pointer is not over this application's window".into());
            }
            let geometry = connection.get_geometry(window)?.reply()?;
            let origin = connection
                .translate_coordinates(window, root, 0, 0)?
                .reply()?;
            let pointer = connection.query_pointer(root)?.reply()?;
            let atom = connection
                .intern_atom(false, b"_NET_MOVERESIZE_WINDOW")?
                .reply()?
                .atom;
            Ok(Self {
                connection,
                root,
                window,
                atom,
                origin: (pointer.root_x.into(), pointer.root_y.into()),
                geometry: Geometry {
                    x: origin.dst_x.into(),
                    y: origin.dst_y.into(),
                    width: geometry.width.into(),
                    height: geometry.height.into(),
                },
            })
        }

        fn run(self, edge: Option<ResizeEdge>) -> Result<(), Error> {
            let mut previous = self.geometry;
            loop {
                let pointer = self.connection.query_pointer(self.root)?.reply()?;
                if !pointer.mask.contains(KeyButMask::BUTTON1) {
                    break;
                }
                let next = self.geometry.dragged(
                    edge,
                    i32::from(pointer.root_x) - self.origin.0,
                    i32::from(pointer.root_y) - self.origin.1,
                );
                if next != previous {
                    // Static gravity, all geometry fields, source=application.
                    // The WM retains policy/constraints; no fake input is sent.
                    let event = ClientMessageEvent::new(
                        32,
                        self.window,
                        self.atom,
                        [
                            10 | (0xf << 8) | (1 << 12),
                            next.x as u32,
                            next.y as u32,
                            next.width as u32,
                            next.height as u32,
                        ],
                    );
                    self.connection
                        .send_event(
                            false,
                            self.root,
                            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                            event,
                        )?
                        .check()?;
                    self.connection.flush()?;
                    previous = next;
                }
                self.connection.get_geometry(self.window)?.reply()?;
                // Only one worker while held; none during idle rendering.
                std::thread::sleep(Duration::from_millis(8));
            }
            Ok(())
        }
    }

    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            DRAGGING.store(false, Ordering::Release);
        }
    }

    pub(super) fn start(edge: Option<ResizeEdge>) {
        if DRAGGING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let guard = Guard;
        match Gesture::capture() {
            Ok(gesture) => {
                let result = std::thread::Builder::new()
                    .name("window-gesture".into())
                    .spawn(move || {
                        let _guard = guard;
                        if let Err(error) = gesture.run(edge) {
                            eprintln!("X11 window gesture ended: {error}");
                        }
                    });
                if let Err(error) = result {
                    eprintln!("Cannot start X11 window gesture: {error}");
                }
            }
            Err(error) => {
                drop(guard);
                eprintln!("Cannot capture X11 window gesture: {error}");
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::{Geometry, ResizeEdge};

        #[test]
        fn moving_and_resizing_preserve_opposite_edges_and_minimum_size() {
            let g = Geometry {
                x: 100,
                y: 200,
                width: 800,
                height: 600,
            };
            assert_eq!(g.dragged(None, -20, 30), Geometry { x: 80, y: 230, ..g });
            let small = g.dragged(Some(ResizeEdge::TopLeft), 700, 700);
            assert_eq!(
                small,
                Geometry {
                    x: 420,
                    y: 480,
                    width: 480,
                    height: 320
                }
            );
            let large = g.dragged(Some(ResizeEdge::BottomRight), 40, 60);
            assert_eq!(
                large,
                Geometry {
                    width: 840,
                    height: 660,
                    ..g
                }
            );
        }
    }
}
