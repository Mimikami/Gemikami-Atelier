use okm_core::storage::default_data_dir;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{PhysicalPosition, PhysicalSize, WebviewWindow, WindowEvent};

const MIN_LOGICAL_WIDTH: f64 = 960.0;
const MIN_LOGICAL_HEIGHT: f64 = 640.0;
const MIN_VALID_WIDTH: u32 = 320;
const MIN_VALID_HEIGHT: u32 = 240;
const MIN_VISIBLE_OVERLAP_X: i32 = 160;
const MIN_TITLEBAR_MARGIN_BOTTOM: i32 = 60;
const SAVE_DEBOUNCE_MS: u64 = 400;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowState {
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub x: Option<i32>,
    #[serde(default)]
    pub y: Option<i32>,
    #[serde(default)]
    pub maximized: bool,
}

impl WindowState {
    pub fn load(path: &Path) -> Option<Self> {
        if !path.is_file() {
            return None;
        }
        let raw = match fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                okm_core::logging::append_default_log(
                    "warn",
                    "window-state",
                    &format!("Failed to read {}: {e}", path.display()),
                );
                return None;
            }
        };
        let trimmed = raw.trim_start_matches('\u{feff}').trim();
        if trimmed.is_empty() {
            return None;
        }
        match serde_json::from_str::<Self>(trimmed) {
            Ok(state) if state.width >= MIN_VALID_WIDTH && state.height >= MIN_VALID_HEIGHT => {
                Some(state)
            }
            Ok(state) => {
                okm_core::logging::append_default_log(
                    "warn",
                    "window-state",
                    &format!(
                        "Ignoring invalid saved window dimensions {}x{}",
                        state.width, state.height
                    ),
                );
                None
            }
            Err(e) => {
                okm_core::logging::append_default_log(
                    "warn",
                    "window-state",
                    &format!("Failed to parse {}: {e}", path.display()),
                );
                None
            }
        }
    }

    pub fn save_atomic(&self, path: &Path) -> Result<(), String> {
        if self.width < MIN_VALID_WIDTH || self.height < MIN_VALID_HEIGHT {
            return Err(format!(
                "refusing to save invalid window dimensions {}x{}",
                self.width, self.height
            ));
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let tmp = path.with_extension("json.tmp");
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(&tmp, text).map_err(|e| e.to_string())?;
        if path.exists() {
            let _ = fs::remove_file(path);
        }
        fs::rename(&tmp, path).map_err(|e| e.to_string())?;
        Ok(())
    }
}

pub fn default_window_state_path() -> PathBuf {
    default_data_dir().join("window_state.json")
}

#[derive(Debug, Clone, PartialEq)]
pub struct MonitorRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedWindowPlacement {
    pub width: u32,
    pub height: u32,
    pub position: Option<(i32, i32)>,
    pub maximized: bool,
}

fn clamp_size_for_monitor(saved_w: u32, saved_h: u32, monitor: &MonitorRect) -> (u32, u32) {
    let scale = if monitor.scale_factor.is_finite() && monitor.scale_factor > 0.0 {
        monitor.scale_factor
    } else {
        1.0
    };
    let min_w = (MIN_LOGICAL_WIDTH * scale).round() as u32;
    let min_h = (MIN_LOGICAL_HEIGHT * scale).round() as u32;
    let max_w = monitor.width.max(min_w);
    let max_h = monitor.height.max(min_h);
    (saved_w.clamp(min_w, max_w), saved_h.clamp(min_h, max_h))
}

pub fn resolve_window_placement(
    saved: &WindowState,
    monitors: &[MonitorRect],
    primary_idx: Option<usize>,
) -> ResolvedWindowPlacement {
    if monitors.is_empty() {
        return ResolvedWindowPlacement {
            width: saved.width.max(MIN_LOGICAL_WIDTH as u32),
            height: saved.height.max(MIN_LOGICAL_HEIGHT as u32),
            position: None,
            maximized: saved.maximized,
        };
    }

    if let (Some(sx), Some(sy)) = (saved.x, saved.y) {
        let win_right = sx.saturating_add(saved.width as i32);
        let mut best_match: Option<(usize, i32)> = None;
        for (idx, m) in monitors.iter().enumerate() {
            let m_right = m.x.saturating_add(m.width as i32);
            let overlap_x = win_right.min(m_right) - sx.max(m.x);
            let title_visible_y =
                sy >= m.y.saturating_sub(16) && sy <= m.y.saturating_add(m.height as i32) - MIN_TITLEBAR_MARGIN_BOTTOM;
            if overlap_x >= MIN_VISIBLE_OVERLAP_X && title_visible_y {
                if best_match.map(|(_, best)| overlap_x > best).unwrap_or(true) {
                    best_match = Some((idx, overlap_x));
                }
            }
        }

        if let Some((idx, _)) = best_match {
            let m = &monitors[idx];
            let (width, height) = clamp_size_for_monitor(saved.width, saved.height, m);
            let min_x = m.x.saturating_sub((width as i32 - MIN_VISIBLE_OVERLAP_X).max(0));
            let max_x = m.x.saturating_add(m.width as i32).saturating_sub(MIN_VISIBLE_OVERLAP_X);
            let cx = sx.clamp(min_x, max_x.max(min_x));
            let min_y = m.y.saturating_sub(12);
            let max_y = m.y.saturating_add(m.height as i32).saturating_sub(MIN_TITLEBAR_MARGIN_BOTTOM);
            let cy = sy.clamp(min_y, max_y.max(min_y));
            return ResolvedWindowPlacement {
                width,
                height,
                position: Some((cx, cy)),
                maximized: saved.maximized,
            };
        }
    }

    let fallback_idx = primary_idx.filter(|&i| i < monitors.len()).unwrap_or(0);
    let primary = &monitors[fallback_idx];
    let (width, height) = clamp_size_for_monitor(saved.width, saved.height, primary);
    ResolvedWindowPlacement {
        width,
        height,
        position: None,
        maximized: saved.maximized,
    }
}

#[derive(Debug, Clone)]
pub struct WindowStateTracker {
    state: WindowState,
    dirty: bool,
}

impl WindowStateTracker {
    pub fn new(initial: WindowState) -> Self {
        Self {
            state: initial,
            dirty: false,
        }
    }

    pub fn record_snapshot(
        &mut self,
        minimized: bool,
        maximized: bool,
        inner_size: Option<(u32, u32)>,
        outer_pos: Option<(i32, i32)>,
    ) -> bool {
        if minimized {
            return false;
        }
        let mut next = self.state.clone();
        if maximized {
            next.maximized = true;
        } else {
            next.maximized = false;
            if let Some((w, h)) = inner_size {
                if w >= MIN_VALID_WIDTH && h >= MIN_VALID_HEIGHT {
                    next.width = w;
                    next.height = h;
                }
            }
            if let Some((x, y)) = outer_pos {
                if x > -16_000 && y > -16_000 {
                    next.x = Some(x);
                    next.y = Some(y);
                }
            }
        }
        if next != self.state {
            self.state = next;
            self.dirty = true;
            true
        } else {
            false
        }
    }

    pub fn snapshot(&self) -> WindowState {
        self.state.clone()
    }

    pub fn take_dirty_snapshot(&mut self) -> Option<WindowState> {
        if self.dirty {
            self.dirty = false;
            Some(self.state.clone())
        } else {
            None
        }
    }
}

#[cfg(windows)]
fn query_win32_min_max(window: &WebviewWindow) -> Option<(bool, bool)> {
    #[link(name = "user32")]
    extern "system" {
        fn IsIconic(hwnd: *mut std::ffi::c_void) -> i32;
        fn IsZoomed(hwnd: *mut std::ffi::c_void) -> i32;
    }
    let hwnd = window.hwnd().ok()?;
    let raw = hwnd.0 as *mut std::ffi::c_void;
    if raw.is_null() {
        return None;
    }
    unsafe { Some((IsIconic(raw) != 0, IsZoomed(raw) != 0)) }
}

fn capture_window_snapshot(window: &WebviewWindow) -> (bool, bool, Option<(u32, u32)>, Option<(i32, i32)>) {
    #[cfg(windows)]
    let (minimized, maximized) = query_win32_min_max(window).unwrap_or_else(|| {
        (
            window.is_minimized().unwrap_or(false),
            window.is_maximized().unwrap_or(false),
        )
    });
    #[cfg(not(windows))]
    let (minimized, maximized) = (
        window.is_minimized().unwrap_or(false),
        window.is_maximized().unwrap_or(false),
    );
    if minimized || maximized {
        return (minimized, maximized, None, None);
    }
    let inner_size = window.inner_size().ok().map(|s| (s.width, s.height));
    let outer_pos = window.outer_position().ok().map(|p| (p.x, p.y));
    (minimized, maximized, inner_size, outer_pos)
}

pub fn restore_and_track_main_window(window: &WebviewWindow) {
    let path = default_window_state_path();

    let raw_monitors = window.available_monitors().unwrap_or_default();
    let primary_monitor = window.primary_monitor().ok().flatten();
    let mut primary_idx = None;
    let monitors: Vec<MonitorRect> = raw_monitors
        .iter()
        .enumerate()
        .map(|(idx, m)| {
            if let Some(ref pm) = primary_monitor {
                if m.position() == pm.position() && m.size() == pm.size() {
                    primary_idx = Some(idx);
                }
            }
            MonitorRect {
                x: m.position().x,
                y: m.position().y,
                width: m.size().width,
                height: m.size().height,
                scale_factor: m.scale_factor(),
            }
        })
        .collect();

    let saved = WindowState::load(&path);
    let mut should_maximize = false;
    let initial_state = if let Some(saved_state) = saved {
        let placement = resolve_window_placement(&saved_state, &monitors, primary_idx);
        let _ = window.set_size(PhysicalSize::new(placement.width, placement.height));
        if let Some((x, y)) = placement.position {
            let _ = window.set_position(PhysicalPosition::new(x, y));
            // Re-apply size after moving across monitors with potentially different DPI scaling.
            let _ = window.set_size(PhysicalSize::new(placement.width, placement.height));
        } else {
            let _ = window.center();
        }
        should_maximize = placement.maximized;
        WindowState {
            width: placement.width,
            height: placement.height,
            x: placement.position.map(|(x, _)| x).or(saved_state.x),
            y: placement.position.map(|(_, y)| y).or(saved_state.y),
            maximized: placement.maximized,
        }
    } else {
        let (_, maximized, inner_size, outer_pos) = capture_window_snapshot(window);
        let (width, height) = inner_size
            .filter(|&(w, h)| w >= MIN_VALID_WIDTH && h >= MIN_VALID_HEIGHT)
            .unwrap_or((1160, 760));
        let (x, y) = outer_pos
            .filter(|&(px, py)| px > -16_000 && py > -16_000)
            .map(|(px, py)| (Some(px), Some(py)))
            .unwrap_or((None, None));
        WindowState {
            width,
            height,
            x,
            y,
            maximized,
        }
    };

    // Always show the window before maximizing so tao invokes ShowWindow(SW_MAXIMIZE)
    // instead of injecting WS_MAXIMIZE while hidden (which breaks Restore on Windows).
    let _ = window.show();
    if should_maximize {
        let _ = window.maximize();
    }
    let _ = window.set_focus();

    let tracker = Arc::new(Mutex::new(WindowStateTracker::new(initial_state)));
    let save_gen = Arc::new(AtomicU64::new(0));
    let win_for_events = window.clone();

    window.on_window_event(move |event| match event {
        WindowEvent::Resized(_) | WindowEvent::Moved(_) => {
            let (minimized, maximized, inner_size, outer_pos) = capture_window_snapshot(&win_for_events);
            let changed = tracker
                .lock()
                .map(|mut t| t.record_snapshot(minimized, maximized, inner_size, outer_pos))
                .unwrap_or(false);
            if changed {
                let gen = save_gen.fetch_add(1, Ordering::SeqCst) + 1;
                let save_gen_c = Arc::clone(&save_gen);
                let tracker_c = Arc::clone(&tracker);
                let path_c = path.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(SAVE_DEBOUNCE_MS));
                    if save_gen_c.load(Ordering::SeqCst) != gen {
                        return;
                    }
                    let snapshot = tracker_c
                        .lock()
                        .ok()
                        .and_then(|mut t| t.take_dirty_snapshot());
                    if let Some(st) = snapshot {
                        if let Err(e) = st.save_atomic(&path_c) {
                            okm_core::logging::append_default_log(
                                "warn",
                                "window-state",
                                &format!("Failed to save window state: {e}"),
                            );
                        }
                    }
                });
            }
        }
        WindowEvent::CloseRequested { .. } => {
            let (minimized, maximized, inner_size, outer_pos) = capture_window_snapshot(&win_for_events);
            let snapshot = tracker.lock().ok().and_then(|mut t| {
                let _ = t.record_snapshot(minimized, maximized, inner_size, outer_pos);
                t.take_dirty_snapshot().or_else(|| {
                    if !path.is_file() {
                        Some(t.snapshot())
                    } else {
                        None
                    }
                })
            });
            if let Some(st) = snapshot {
                if let Err(e) = st.save_atomic(&path) {
                    okm_core::logging::append_default_log(
                        "warn",
                        "window-state",
                        &format!("Failed to flush window state on close: {e}"),
                    );
                }
            }
        }
        WindowEvent::Destroyed => {
            // Do not re-query HWND during destruction; only flush any remaining dirty snapshot.
            let snapshot = tracker
                .lock()
                .ok()
                .and_then(|mut t| t.take_dirty_snapshot());
            if let Some(st) = snapshot {
                if let Err(e) = st.save_atomic(&path) {
                    okm_core::logging::append_default_log(
                        "warn",
                        "window-state",
                        &format!("Failed to flush window state on destroy: {e}"),
                    );
                }
            }
        }
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_temp_path(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir()
            .join(format!("okm_win_state_{label}_{nanos}"))
            .join("window_state.json")
    }

    #[test]
    fn window_state_atomic_roundtrip_and_corrupt_fallback() {
        let path = unique_temp_path("roundtrip");
        let st = WindowState {
            width: 1440,
            height: 900,
            x: Some(-1200),
            y: Some(80),
            maximized: true,
        };
        st.save_atomic(&path).unwrap();
        assert_eq!(WindowState::load(&path), Some(st));

        fs::write(&path, "{not valid json").unwrap();
        assert_eq!(WindowState::load(&path), None);

        fs::write(
            &path,
            r#"{"width":100,"height":80,"x":0,"y":0,"maximized":false}"#,
        )
        .unwrap();
        assert_eq!(WindowState::load(&path), None);

        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn resolve_placement_restores_primary_negative_secondary_and_aero_snap() {
        let primary = MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            scale_factor: 1.0,
        };
        let secondary_left = MonitorRect {
            x: -1920,
            y: 0,
            width: 1920,
            height: 1080,
            scale_factor: 1.0,
        };
        let monitors = vec![primary, secondary_left];

        // Primary normal window
        let saved_primary = WindowState {
            width: 1320,
            height: 820,
            x: Some(240),
            y: Some(120),
            maximized: false,
        };
        let p = resolve_window_placement(&saved_primary, &monitors, Some(0));
        assert_eq!(p.width, 1320);
        assert_eq!(p.height, 820);
        assert_eq!(p.position, Some((240, 120)));
        assert!(!p.maximized);

        // Secondary monitor with negative coordinates
        let saved_sec = WindowState {
            width: 1280,
            height: 760,
            x: Some(-1600),
            y: Some(100),
            maximized: true,
        };
        let s = resolve_window_placement(&saved_sec, &monitors, Some(0));
        assert_eq!(s.width, 1280);
        assert_eq!(s.height, 760);
        assert_eq!(s.position, Some((-1600, 100)));
        assert!(s.maximized);

        // Aero Snap window with Windows -7px left shadow border on primary
        let saved_snap = WindowState {
            width: 974,
            height: 1040,
            x: Some(-7),
            y: Some(0),
            maximized: false,
        };
        let snap = resolve_window_placement(&saved_snap, &monitors, Some(0));
        assert_eq!(snap.position, Some((-7, 0)));
    }

    #[test]
    fn resolve_placement_centers_and_clamps_when_secondary_monitor_unplugged() {
        let primary = MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            scale_factor: 1.25,
        };
        // Previously on disconnected right-side 4K monitor with huge size
        let saved = WindowState {
            width: 2800,
            height: 1600,
            x: Some(2100),
            y: Some(100),
            maximized: false,
        };
        let placed = resolve_window_placement(&saved, &[primary], Some(0));
        assert_eq!(placed.position, None);
        assert_eq!(placed.width, 1920);
        assert_eq!(placed.height, 1080);

        // Saved smaller than DPI-scaled minimum (960 * 1.25 = 1200, 640 * 1.25 = 800)
        let saved_small = WindowState {
            width: 800,
            height: 500,
            x: Some(100),
            y: Some(100),
            maximized: false,
        };
        let primary_hidpi = MonitorRect {
            x: 0,
            y: 0,
            width: 2560,
            height: 1440,
            scale_factor: 1.25,
        };
        let clamped_small = resolve_window_placement(&saved_small, &[primary_hidpi], Some(0));
        assert_eq!(clamped_small.width, 1200);
        assert_eq!(clamped_small.height, 800);
        assert_eq!(clamped_small.position, Some((100, 100)));
    }

    #[test]
    fn tracker_preserves_normal_bounds_across_maximize_and_minimize() {
        let initial = WindowState {
            width: 1160,
            height: 760,
            x: Some(100),
            y: Some(80),
            maximized: false,
        };
        let mut tracker = WindowStateTracker::new(initial);

        // User resizes and moves normal window
        assert!(tracker.record_snapshot(false, false, Some((1400, 900)), Some((200, 120))));
        assert_eq!(
            tracker.snapshot(),
            WindowState {
                width: 1400,
                height: 900,
                x: Some(200),
                y: Some(120),
                maximized: false,
            }
        );

        // Maximizing must keep pre-maximize width/height/x/y
        assert!(tracker.record_snapshot(false, true, Some((1920, 1040)), Some((-8, -8))));
        assert_eq!(
            tracker.snapshot(),
            WindowState {
                width: 1400,
                height: 900,
                x: Some(200),
                y: Some(120),
                maximized: true,
            }
        );

        // Minimizing must be ignored completely (Windows reports -32000,-32000 / 0x0)
        assert!(!tracker.record_snapshot(true, false, Some((0, 0)), Some((-32000, -32000))));
        assert_eq!(
            tracker.snapshot(),
            WindowState {
                width: 1400,
                height: 900,
                x: Some(200),
                y: Some(120),
                maximized: true,
            }
        );

        // Restoring from maximize clears flag and updates normal bounds
        assert!(tracker.record_snapshot(false, false, Some((1400, 900)), Some((200, 120))));
        assert!(!tracker.snapshot().maximized);
    }

    #[test]
    fn tracker_ignores_none_bounds_when_maximized_snapshot_captured() {
        let initial = WindowState {
            width: 1280,
            height: 800,
            x: Some(150),
            y: Some(100),
            maximized: false,
        };
        let mut tracker = WindowStateTracker::new(initial);
        assert!(tracker.record_snapshot(false, true, None, None));
        assert_eq!(
            tracker.snapshot(),
            WindowState {
                width: 1280,
                height: 800,
                x: Some(150),
                y: Some(100),
                maximized: true,
            }
        );
    }
}
