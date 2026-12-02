//! Fit the launcher to the monitor's work area and keep WebView2 aligned to its DPI.

use tauri::WebviewWindow;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2Controller, ICoreWebView2Controller3,
};
use windows::core::Interface;

// Preserve the normal viewport on large screens. The UI scrolls vertically.
// Only reduce text size if the work area cannot fit the controls at native DPI.
fn fit(scale: f64, width: u32, height: u32) -> (tauri::PhysicalSize<u32>, f64) {
    let w = width.min((1320.0 * scale).round() as u32).max(1);
    let h = height.min((820.0 * scale).round() as u32).max(1);
    let zoom = (f64::from(w) / (1000.0 * scale))
        .min(f64::from(h) / (640.0 * scale))
        .clamp(0.25, 1.0);
    (tauri::PhysicalSize::new(w, h), zoom)
}

fn fit_window(window: &WebviewWindow, scale: f64) -> tauri::Result<f64> {
    let Some(monitor) = window.current_monitor()? else { return Ok(1.0) };
    let area = monitor.work_area();
    let inner = window.inner_size()?;
    let outer = window.outer_size()?;
    let width = area.size.width.saturating_sub(outer.width.saturating_sub(inner.width));
    let height = area.size.height.saturating_sub(outer.height.saturating_sub(inner.height));
    if width == 0 || height == 0 || window.is_minimized()? {
        return Ok(1.0);
    }
    let (size, zoom) = fit(scale, width, height);
    if inner != size {
        window.set_size(size)?;
    }
    // Window-state restoration and DPI changes can put controls beyond a screen edge.
    // Clamp to this monitor (its origin can be negative on a second display).
    let pos = window.outer_position()?;
    let origin = area.position;
    let x = pos.x.clamp(origin.x, origin.x + (width - size.width) as i32);
    let y = pos.y.clamp(origin.y, origin.y + (height - size.height) as i32);
    if (pos.x, pos.y) != (x, y) {
        window.set_position(tauri::PhysicalPosition::new(x, y))?;
    }
    Ok(zoom)
}

pub(crate) fn sync(window: &WebviewWindow, window_scale: f64) {
    let zoom = fit_window(window, window_scale).unwrap_or_else(|error| {
        log::warn!("could not fit the launcher to the monitor: {error}");
        1.0
    });
    if let Err(error) = window.with_webview(move |webview| {
        if let Err(error) = apply(&webview.controller(), window_scale, zoom) {
            log::warn!("could not align the launcher webview scale: {error}");
        }
    }) {
        log::warn!("could not reach the launcher webview: {error}");
    }
}

fn apply(controller: &ICoreWebView2Controller, window_scale: f64, zoom: f64) -> windows::core::Result<()> {
    // SAFETY: this runs on the webview's owning thread inside with_webview.
    unsafe {
        controller.SetZoomFactor(zoom)?;
        if let Ok(raster) = controller.cast::<ICoreWebView2Controller3>() {
            let mut previous = window_scale;
            raster.RasterizationScale(&mut previous)?;
            // The launcher window follows monitor DPI. WebView2 may also include
            // the system text scale, so use the same factor as its parent window.
            raster.SetShouldDetectMonitorScaleChanges(false)?;
            if let Err(error) = raster.SetRasterizationScale(window_scale) {
                let _ = raster.SetShouldDetectMonitorScaleChanges(true);
                return Err(error);
            }
            if (previous - window_scale).abs() > 0.01 {
                log::info!("launcher webview scale {previous:.2} adjusted to window scale {window_scale:.2}");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    #[test]
    fn fitting_preserves_full_size_or_keeps_controls_inside_the_work_area() {
        for (width, height, scale) in [(2560, 1380, 1.5), (1366, 728, 1.25),
                                      (1280, 680, 1.0), (1024, 540, 2.0), (800, 560, 1.0)] {
            let (size, zoom) = fit(scale, width, height);
            assert!(size.width <= width && size.height <= height);
            assert!(f64::from(size.width) / (scale * zoom) >= 999.0);
            assert!(f64::from(size.height) / (scale * zoom) >= 639.0);
        }
        assert_eq!(fit(1.5, 2560, 1380), (tauri::PhysicalSize::new(1980, 1230), 1.0));
        assert_eq!(fit(1.0, 1280, 680), (tauri::PhysicalSize::new(1280, 680), 1.0));
    }

    #[test]
    #[ignore = "uses a real Windows WebView2 with an isolated profile"]
    fn restores_the_fixed_viewport_from_an_enlarged_webview() {
        let profile = tempfile::tempdir().unwrap();
        let (send, receive) = mpsc::channel();
        let mut context = tauri::generate_context!();
        context.config_mut().app.windows.clear();
        let app = tauri::Builder::default()
            .any_thread()
            .setup(move |app| {
                let window = tauri::WebviewWindowBuilder::new(
                    app,
                    "scale-test",
                    tauri::WebviewUrl::External("about:blank".parse().unwrap()),
                )
                .data_directory(profile.path().to_path_buf())
                .decorations(false)
                .inner_size(1320.0, 820.0)
                .visible(false)
                .build()?;
                let handle = app.handle().clone();
                let send = send.clone();
                std::thread::spawn(move || {
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        assert_eq!(window.scale_factor().unwrap(), 1.0);
                        let (ready, done) = mpsc::channel();
                        window.with_webview(move |webview| {
                            let controller = webview.controller();
                            let raster = controller.cast::<ICoreWebView2Controller3>().unwrap();
                            // These are the two independent inputs that can enlarge the page.
                            unsafe {
                                raster.SetShouldDetectMonitorScaleChanges(false).unwrap();
                                raster.SetRasterizationScale(1.45).unwrap();
                                controller.SetZoomFactor(1.10).unwrap();
                            }
                            ready.send(()).unwrap();
                        }).unwrap();
                        done.recv_timeout(Duration::from_secs(5)).unwrap();
                        let enlarged = viewport(&window, |(width, _, _)| *width < 1000);
                        println!("Enlarged: {enlarged:?}");

                        sync(&window, 1.0);
                        let fixed = viewport(&window, |size| *size == (1320, 820, 1.0));
                        println!("Restored: {fixed:?}");
                    }));
                    let _ = send.send(outcome);
                    handle.exit(0);
                });
                Ok(())
            })
            .build(context)
            .unwrap();
        app.run_return(|_, _| {});
        receive.recv_timeout(Duration::from_secs(2)).unwrap().unwrap();
    }

    fn viewport(
        window: &WebviewWindow,
        expected: impl Fn(&(u32, u32, f64)) -> bool,
    ) -> (u32, u32, f64) {
        let deadline = Instant::now() + Duration::from_secs(6);
        loop {
            let (send, receive) = mpsc::channel();
            window
                .eval_with_callback("[innerWidth, innerHeight, devicePixelRatio]", move |raw| {
                    let _ = send.send(raw);
                })
                .unwrap();
            let raw = receive.recv_timeout(Duration::from_secs(2)).unwrap();
            if let Ok(size) = serde_json::from_str(&raw)
                && expected(&size)
            {
                return size;
            }
            assert!(Instant::now() < deadline, "unexpected viewport: {raw}");
            std::thread::sleep(Duration::from_millis(40));
        }
    }
}
