// Release builds are a windowed app (no console window behind it).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod theme;
mod views;
mod widgets;

fn main() -> eframe::Result {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/logo.png")).ok();

    let placement = startup_placement();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("DN Invoicing")
        .with_inner_size(placement.size)
        .with_min_inner_size(placement.min_size);
    if let Some(pos) = placement.position {
        viewport = viewport.with_position(pos);
    }
    if let Some(icon) = icon {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        // Fallback only: eframe centres on the whole monitor (taskbar included).
        centered: placement.position.is_none(),
        ..Default::default()
    };
    eframe::run_native(
        "DN Invoicing",
        options,
        Box::new(|cc| {
            egui_extras::install_image_loaders(&cc.egui_ctx);
            theme::apply(&cc.egui_ctx);
            Ok(Box::new(app::InvoicingApp::new()))
        }),
    )
}

/// Preferred window size, in points (DPI-independent).
const PREFERRED: egui::Vec2 = egui::vec2(1480.0, 920.0);
const MINIMUM: egui::Vec2 = egui::vec2(1100.0, 700.0);
/// Height of the Windows title bar + frame, in points, added on top of the inner size.
const FRAME_CHROME_H: f32 = 32.0;
/// Windows 10/11 give sizable windows an invisible resize border left/right/bottom; the outer
/// position includes it, so the visible frame starts this far to the right.
const INVISIBLE_BORDER: f32 = 7.0;

struct Placement {
    size: egui::Vec2,
    min_size: egui::Vec2,
    position: Option<egui::Pos2>,
}

/// Fits the window inside the primary monitor's work area (the screen minus the taskbar) and
/// centres it there. At 150% scaling on a 1600 px tall laptop screen the preferred 920 pt height
/// alone would run under the taskbar, so the size is capped at 94% of the work area.
fn startup_placement() -> Placement {
    let fallback = Placement { size: PREFERRED, min_size: MINIMUM, position: None };
    let Some((work, scale)) = primary_work_area() else { return fallback };

    // Physical pixels -> points.
    let (wx, wy) = (work.0 as f32 / scale, work.1 as f32 / scale);
    let (ww, wh) = (work.2 as f32 / scale, work.3 as f32 / scale);

    let w = PREFERRED.x.min(ww * 0.94);
    let h = PREFERRED.y.min(wh * 0.94 - FRAME_CHROME_H);
    let size = egui::vec2(w, h);
    let min_size = egui::vec2(MINIMUM.x.min(w), MINIMUM.y.min(h));
    let x = wx + (ww - w) / 2.0 - INVISIBLE_BORDER;
    let y = wy + (wh - (h + FRAME_CHROME_H)) / 2.0;
    Placement { size, min_size, position: Some(egui::pos2(x.max(wx - INVISIBLE_BORDER), y.max(wy))) }
}

/// (left, top, width, height) of the primary work area in physical pixels, and the DPI scale.
fn primary_work_area() -> Option<((i32, i32, i32, i32), f32)> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem, SetThreadDpiAwarenessContext,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETWORKAREA, SystemParametersInfoW};

    unsafe {
        // Ask in real pixels; restore the thread's previous awareness afterwards so winit
        // configures DPI exactly as it would have.
        let previous = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mut r: RECT = std::mem::zeroed();
        let ok = SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut r as *mut RECT as *mut _, 0) != 0;
        let dpi = GetDpiForSystem();
        if !previous.is_null() {
            SetThreadDpiAwarenessContext(previous);
        }
        (ok && dpi > 0 && r.right > r.left && r.bottom > r.top)
            .then(|| ((r.left, r.top, r.right - r.left, r.bottom - r.top), dpi as f32 / 96.0))
    }
}
