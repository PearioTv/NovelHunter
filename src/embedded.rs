//! The invisible WebView2 window that renders pages for the downloader.
//!
//! The app already ships Microsoft's WebView2 runtime (Tauri uses it for the
//! UI), so the fallback no longer starts Edge or Chrome: it opens a second
//! WebView2 inside the same process, places it outside every monitor, and
//! drives it over the DevTools protocol.  Nothing appears on screen, no other
//! browser is touched, and the session (`cf_clearance`, the account cookies)
//! persists between runs.
//!
//! The window is deliberately *visible* to Chromium (off-screen rather than
//! hidden): a page that thinks it is minimised/occluded is exactly the kind of
//! page Cloudflare refuses to verify.  It is kept out of the taskbar and out of
//! Alt-Tab, so the user never notices it.

/// Create the hidden renderer window and make [`crate::browser`] use it.
///
/// `profile` selects the WebView2 profile folder: the desktop app and the
/// command-line build keep separate sessions so two runs can never lock the
/// same profile.
pub fn start_renderer<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    profile: &str,
) -> Result<u16, String> {
    let port = crate::browser::free_port().map_err(|err| format!("{err:#}"))?;
    start_renderer_on(app, port, profile)?;
    Ok(port)
}

/// Like [`start_renderer`], but on a port the caller already reserved (the
/// command-line host picks one before its app thread starts).
pub fn start_renderer_on<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    port: u16,
    profile: &str,
) -> Result<(), String> {
    build_window(app, port, profile)?;
    crate::browser::use_embedded_renderer(port);
    Ok(())
}

fn build_window<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    port: u16,
    profile: &str,
) -> Result<tauri::WebviewWindow<R>, String> {
    let url = tauri::Url::parse("about:blank").map_err(|err| err.to_string())?;
    let data = crate::browser::renderer_data_dir(profile).map_err(|err| format!("{err:#}"))?;
    let window = tauri::WebviewWindowBuilder::new(app, "renderer", tauri::WebviewUrl::External(url))
        .title("Novel Hunter — محرك التنزيل")
        .inner_size(1280.0, 900.0)
        .focused(false)
        .skip_taskbar(true)
        .decorations(false)
        // Created hidden so it never flashes at its default position; it is
        // shown directly outside the desktop below.
        .visible(false)
        // The same User-Agent the HTTP client sends, so the session cookie and
        // the Cloudflare clearance belong to one consistent client.
        .user_agent(crate::http::USER_AGENT)
        .data_directory(data)
        .additional_browser_args(&crate::browser::renderer_browser_args(port))
        .build()
        .map_err(|err| err.to_string())?;
    place_offscreen(&window);
    Ok(window)
}

/// Move the frame outside every monitor and keep it out of the taskbar and
/// Alt-Tab.
///
/// Tauri's builder position was not applied on Windows (the window kept its
/// default cascade position), so the native frame is moved here with the
/// WebView2 window already sized.  `SWP_SHOWWINDOW` reveals it for the first
/// time at its off-screen position, so it never appears on the desktop.
#[cfg(windows)]
fn place_offscreen<R: tauri::Runtime>(window: &tauri::WebviewWindow<R>) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
        SetWindowLongPtrW, SetWindowPos, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };
    let Ok(hwnd) = window.hwnd() else {
        return;
    };
    let hwnd = hwnd.0 as HWND;
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let style = (style | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style as isize);
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            -30_000,
            -30_000,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

#[cfg(not(windows))]
fn place_offscreen<R: tauri::Runtime>(window: &tauri::WebviewWindow<R>) {
    let _ = window.set_position(tauri::PhysicalPosition::new(-30_000, -30_000));
    let _ = window.show();
}
