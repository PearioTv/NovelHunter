//! Hidden WebView2 host for the command-line build.
//!
//! The desktop app already has a window loop, so it hosts the renderer inside
//! its own app.  The command-line binary starts a minimal Tauri app on the main
//! thread whose only window is the same off-screen WebView2 renderer, while the
//! download itself runs on a worker thread.  No Edge, Chrome or any other
//! browser is launched -- the engine stays inside this process, exactly like
//! the desktop app.
//!
//! Windows' event loop has to be created on the main thread (tao panics
//! otherwise), which is why the roles are arranged this way: the invisible
//! window owns the main thread and the download owns the worker.

use std::sync::mpsc;

/// Run the renderer host.  Never returns while the window is open; the download
/// worker ends the process when it is finished.
pub fn serve(ready: mpsc::Sender<Result<(), String>>) {
    let mut context = tauri::generate_context!();
    // Only the renderer window may exist: the app's real UI must not open.
    context.config_mut().app.windows.clear();
    let setup_ready = ready.clone();
    let result = tauri::Builder::default()
        .setup(move |app| {
            let created = crate::browser::free_port()
                .map_err(|err| format!("{err:#}"))
                .and_then(|port| {
                    crate::embedded::start_renderer_on(app.handle(), port, "embedded-cli")
                });
            let _ = setup_ready.send(created);
            Ok(())
        })
        .build(context);
    match result {
        Ok(app) => app.run(|_, _| {}),
        Err(err) => {
            // `setup` may not have run; tell the download thread why the
            // renderer never appeared instead of letting it wait.
            let _ = ready.send(Err(err.to_string()));
        }
    }
}
