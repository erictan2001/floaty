//! `logging` — moved out of lib.rs verbatim.
//!
//! Visibility is `pub(crate)` because the rest of the crate calls in across the module
//! boundary now; nothing here changed shape on the way out.

use crate::*;
use std::fs;
use tauri::AppHandle;

// ---------- logging ----------

/// `[hh:mm:ss.mmm]`, so a recovery that took ten seconds says so in the log.
pub(crate) fn timestamp() -> String {
    #[cfg(windows)]
    {
        use windows::Win32::System::SystemInformation::GetLocalTime;
        let t = unsafe { GetLocalTime() };
        format!(
            "[{:02}:{:02}:{:02}.{:03}]",
            t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
        )
    }
    #[cfg(not(windows))]
    {
        String::new()
    }
}

/// Log lines now come from several threads (power callbacks, the pump watchdog);
/// without this the appends interleave. Holds an open `BufWriter<File>` for the
/// current log path instead of opening and closing on every log call.
struct LogSink {
    path: std::path::PathBuf,
    writer: std::io::BufWriter<fs::File>,
}

static LOG_SINK: std::sync::Mutex<Option<LogSink>> = std::sync::Mutex::new(None);

pub(crate) fn log_line(app: &AppHandle, msg: &str) {
    use std::fmt::Write as _;
    use std::io::Write as _;

    let mut guard = match LOG_SINK.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    let line_text = format!("{} {msg}", timestamp());
    eprintln!("[floaty] {line_text}");
    let path = store::app_data_dir(app).join("floaty.log");

    let mut rolled_note = String::new();
    let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    if diagnostics::should_roll(size) {
        // Drop the open handle before renaming the active log file on Windows.
        *guard = None;
        if diagnostics::roll(&path) {
            let _ = writeln!(
                rolled_note,
                "{} log was {} — rolled to floaty.log.1",
                timestamp(),
                diagnostics::human_bytes(size)
            );
        }
    }

    let need_open = guard.as_ref().is_none_or(|sink| sink.path != path);
    if need_open {
        *guard = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok()
            .map(|f| LogSink {
                path: path.clone(),
                writer: std::io::BufWriter::new(f),
            });
    }

    if let Some(sink) = guard.as_mut() {
        if !rolled_note.is_empty() {
            let _ = sink.writer.write_all(rolled_note.as_bytes());
        }
        let _ = writeln!(sink.writer, "{line_text}");
        let _ = sink.writer.flush();
    }
}
