//! Align the WebView2 layout with the fixed-size launcher window.

use tauri::WebviewWindow;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2Controller, ICoreWebView2Controller3,
};
use windows::core::Interface;

pub(crate) fn sync(window: &WebviewWindow, window_scale: f64) {
    if let Err(error) = window.with_webview(move |webview| {
        if let Err(error) = apply(&webview.controller(), window_scale) {
            log::warn!("could not align the launcher webview scale: {error}");
        }
    }) {
        log::warn!("could not reach the launcher webview: {error}");
    }
}

fn apply(controller: &ICoreWebView2Controller, window_scale: f64) -> windows::core::Result<()> {
    // SAFETY: this runs on the webview's owning thread inside with_webview.
    unsafe {
        controller.SetZoomFactor(1.0)?;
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
