//! Floating, editable transcript capture window.
use std::sync::atomic::{AtomicIsize, Ordering};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

/// The outcome of delivering a SmartCapture close payload to its target.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum SmartCaptureDelivery {
    /// The text was typed or pasted into the original target window.
    InsertedIntoTarget,
    /// The original target was not active again, so the text was written to
    /// the clipboard instead. The box keeps its text until the user pastes.
    CopiedToClipboard,
}

/// Whether the paste may go to `target` now. Windows requires a non-zero
/// HWND that is the foreground window again; the other builds have no HWND
/// identity and rely on the established focus helper alone (NEW-03).
fn target_window_ready(target: isize) -> bool {
    #[cfg(target_os = "windows")]
    {
        target != 0 && crate::clipboard::is_target_window_foreground(target)
    }
    #[cfg(not(target_os = "windows"))]
    {
        crate::clipboard::is_target_window_foreground(target)
    }
}

/// The window that was foreground immediately before SmartCapture was shown:
/// the report editor the floating window was opened over. Close-time
/// insertion returns to this window when no recording target exists — never
/// to whatever window happens to be foreground after the close (P1#1).
static SHOWN_OVER_WINDOW: AtomicIsize = AtomicIsize::new(0);

/// The editor window SmartCapture was opened over; 0 when unknown.
pub fn shown_over_window() -> isize {
    SHOWN_OVER_WINDOW.load(Ordering::Acquire)
}

pub fn create_smart_capture_window(app: &AppHandle) {
    if app.get_webview_window("smart_capture").is_some() { return; }
    let mut builder = WebviewWindowBuilder::new(
        app,
        "smart_capture",
        WebviewUrl::App("src/smartcapture/index.html".into()),
    )
    .title("RadDictate SmartCapture")
    .inner_size(480.0, 340.0)
    .min_inner_size(340.0, 220.0)
    .resizable(true)
    .decorations(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .transparent(true)
    .shadow(true)
    .visible(false)
    .focused(false);
    if let Some(data_dir) = crate::portable::data_dir() {
        builder = builder.data_directory(data_dir.join("smart-capture-webview"));
    }
    if let Err(error) = builder.build() {
        log::error!("Could not create SmartCapture window: {error}");
    }
}

pub fn show_smart_capture(app: &AppHandle) -> Result<(), String> {
    let window = app.get_webview_window("smart_capture")
        .ok_or_else(|| "SmartCapture window was not created".to_string())?;
    // Capture the window this floating window is opened over BEFORE it can
    // take focus (P2#3, P1#1). An already-visible window keeps the value its
    // own open captured, so the recording-start re-show never records
    // SmartCapture itself as the underlying editor. The reset-first rule
    // means a capture that cannot obtain a foreground window never leaves
    // the previous session's window in place (NEW-06).
    if !window.is_visible().unwrap_or(false) {
        SHOWN_OVER_WINDOW.store(0, Ordering::Release);
        let underlying = crate::managers::transcription::foreground_window_handle();
        if underlying != 0 {
            SHOWN_OVER_WINDOW.store(underlying, Ordering::Release);
        }
    }
    window.emit("smartcapture-start", ())
        .map_err(|error| format!("Could not initialise SmartCapture: {error}"))?;
    window.show().map_err(|error| error.to_string())?;
    // A failed focus request does not mean the window failed to open. Treating
    // it as failure would let the incremental engine paste into the RIS while
    // the visible SmartCapture window also receives the final transcript.
    if let Err(error) = window.set_focus() {
        log::warn!("SmartCapture is visible but could not take focus: {error}");
    }
    Ok(())
}

/// Deliver final text only if the user has not dismissed SmartCapture. Never
/// show the window here: closing it during a recording is an explicit choice.
pub fn send_final_transcript(app: &AppHandle, text: String) -> Result<bool, String> {
    let window = app.get_webview_window("smart_capture")
        .ok_or_else(|| "SmartCapture window was not created".to_string())?;
    let visible = window.is_visible().map_err(|error| error.to_string())?;
    if !visible { return Ok(false); }
    // Caps Lock carries over into the capture box as well: what the user
    // watched being typed in capitals is shown in capitals here too.
    let text = crate::clipboard::uppercase_if_caps_lock(text);
    window.emit("smartcapture-final", text)
        .map_err(|error| format!("Could not update SmartCapture with the final transcript: {error}"))?;
    Ok(true)
}

/// Insert the (possibly edited) SmartCapture text at the caret of the window it
/// was opened over — the recording's original target when one exists. Never
/// recapture the foreground after the close: if that window did not regain
/// focus, the text goes to the clipboard rather than into an unrelated
/// application, because it may contain clinical content. Awaits the real
/// delivery so the caller can clear the box only after an actual transfer
/// (NEW-02), and briefly keeps waiting for the original target to regain
/// focus before falling back to the clipboard (NEW-07).
pub async fn insert_text_after_close(
    app: &AppHandle,
    text: String,
    target: isize,
) -> Result<SmartCaptureDelivery, String> {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // Give Windows a moment to hand focus back to the target window, then
        // keep polling briefly: focus restoration can lag the hide by a few
        // hundred milliseconds on slower machines and remote sessions. The
        // paste still only ever goes to the original target.
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(550);
        std::thread::sleep(std::time::Duration::from_millis(180));
        while !target_window_ready(target) {
            if std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        if target_window_ready(target) {
            let (tx, rx) = std::sync::mpsc::channel();
            let paste_app = app.clone();
            let text_for_paste = text.clone();
            let scheduled = app.run_on_main_thread(move || {
                let result =
                    crate::clipboard::paste_incremental(text_for_paste, paste_app, target);
                let _ = tx.send(result);
            });
            if scheduled.is_ok() && matches!(rx.recv(), Ok(Ok(true))) {
                return Ok(SmartCaptureDelivery::InsertedIntoTarget);
            }
        }
        let text = crate::clipboard::uppercase_if_caps_lock(text);
        match crate::clipboard::write_text(&app, &text) {
            Ok(()) => {
                let _ = app.emit("transcription-copied-to-clipboard", ());
                Ok(SmartCaptureDelivery::CopiedToClipboard)
            }
            Err(error) => {
                log::error!("SmartCapture text could not be inserted or copied: {error}");
                let _ = app.emit("paste-error", ());
                Err(format!("SmartCapture text could not be inserted or copied: {error}"))
            }
        }
    })
    .await
    .map_err(|error| format!("SmartCapture delivery worker failed: {error}"))?
}
