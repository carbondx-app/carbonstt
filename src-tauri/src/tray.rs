//! State of the dictation on the tray icon, visible even when the overlay is hidden.

use crate::{AppState, TRAY_ID};
use tauri::image::Image;
use tauri::{AppHandle, Manager};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum TrayStatus {
    #[default]
    Idle,
    Recording,
    /// Connecting or finishing.
    Busy,
    /// No connection, an error, or text that was not inserted.
    Problem,
}

impl TrayStatus {
    pub fn from_state(state: &str) -> Self {
        match state {
            "recording" => Self::Recording,
            "connecting" | "finishing" => Self::Busy,
            "error" | "held" => Self::Problem,
            _ => Self::Idle,
        }
    }

    fn color(self) -> Option<[u8; 3]> {
        match self {
            Self::Idle => None,
            Self::Recording => Some([0xEF, 0x44, 0x44]),
            Self::Busy => Some([0x9C, 0xA3, 0xAF]),
            Self::Problem => Some([0xFB, 0xBF, 0x24]),
        }
    }

    fn tooltip(self) -> &'static str {
        match self {
            Self::Idle => "carbonstt",
            Self::Recording => "carbonstt - recording",
            Self::Busy => "carbonstt - please wait",
            Self::Problem => "carbonstt - needs attention",
        }
    }
}

/// Draw a dot with a dark outline in the lower right corner of an RGBA image.
fn with_dot(rgba: &[u8], width: u32, height: u32, color: [u8; 3]) -> Vec<u8> {
    let mut out = rgba.to_vec();
    let size = width.min(height) as f32;
    let radius = size * 0.29;
    let outline = size * 0.06;
    let (cx, cy) = (width as f32 - radius - outline, height as f32 - radius - outline);
    for (i, pixel) in out.chunks_exact_mut(4).enumerate() {
        let (x, y) = ((i as u32 % width) as f32 + 0.5, (i as u32 / width) as f32 + 0.5);
        let distance = (x - cx).hypot(y - cy);
        if distance <= radius {
            pixel.copy_from_slice(&[color[0], color[1], color[2], 255]);
        } else if distance <= radius + outline {
            pixel.copy_from_slice(&[0x0E, 0x10, 0x13, 255]);
        }
    }
    out
}

/// Show `status`, or the plain icon if the user turned this off.
pub fn show(app: &AppHandle, status: TrayStatus) {
    let state = app.state::<AppState>();
    *state.tray_status.lock().unwrap() = status;
    let shown = if state.config.lock().unwrap().tray_status {
        status
    } else {
        TrayStatus::Idle
    };
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let (Some(tray), Some(icon)) = (handle.tray_by_id(TRAY_ID), handle.default_window_icon())
        else {
            return;
        };
        let image = match shown.color() {
            Some(color) => {
                let (width, height) = (icon.width(), icon.height());
                Image::new_owned(with_dot(icon.rgba(), width, height, color), width, height)
            }
            None => icon.clone().to_owned(),
        };
        let updated = tray
            .set_icon(Some(image))
            .and_then(|()| tray.set_tooltip(Some(shown.tooltip())));
        if let Err(err) = updated {
            tracing::warn!("Could not update the tray icon: {err}");
        }
    });
}

/// Apply a changed setting.
pub fn refresh(app: &AppHandle) {
    let status = *app.state::<AppState>().tray_status.lock().unwrap();
    show(app, status);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dot_covers_only_the_lower_right_corner() {
        let icon = vec![7u8; 32 * 32 * 4];
        let drawn = with_dot(&icon, 32, 32, [255, 0, 0]);
        let pixel = |x: usize, y: usize| &drawn[(y * 32 + x) * 4..(y * 32 + x) * 4 + 4];
        assert_eq!(pixel(21, 21), [255, 0, 0, 255]);
        assert_eq!(pixel(3, 3), [7; 4]);
        assert_eq!(pixel(31, 3), [7; 4]);
        assert_eq!(drawn.len(), icon.len());
    }
}
