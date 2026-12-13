//! System notifications: "Done: name.webp" with "Show in folder", and failures with "Details".
//!
//! Windows: a toast through WinRT. The toast needs an application id; outside a test run the id `NIMVORO.Formora`
//! is registered under HKCU (name and icon), in a test run the PowerShell id is borrowed so nothing is written.
//! Linux: `notify-send` where it exists.

use crate::queue::JobView;
use crate::state;
use crate::strings::tr;
use std::path::{Path, PathBuf};
use tauri::AppHandle;

/// Selects the file in the file manager (Explorer on Windows, the folder on Linux).
pub fn reveal(path: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // `explorer /select,"path"` needs the argument as one raw string.
        let arg = format!("/select,\"{}\"", path.display());
        let _ = std::process::Command::new("explorer.exe").raw_arg(arg).spawn();
    }
    #[cfg(not(windows))]
    {
        let dir = path.parent().unwrap_or(path);
        let _ = std::process::Command::new("xdg-open").arg(dir).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
    }
}

/// One notification per batch of jobs: the file name for one file, a count for several.
pub fn batch_result(app: &AppHandle, ok: &[PathBuf], failed: &[JobView]) {
    let lang = state::lang(app);
    if !failed.is_empty() {
        let first = &failed[0];
        let title = format!("{}: {}", tr(&lang, "toast.failed"), first.name);
        let body = first.error.clone().unwrap_or_default();
        toast(app, &title, &body, None, true);
        return;
    }
    match ok {
        [] => {}
        [one] => {
            let name = one.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            toast(app, &format!("{}: {}", tr(&lang, "toast.done"), name), "", Some(one.clone()), false);
        }
        many => toast(app, &format!("{} ({})", tr(&lang, "toast.done.many"), many.len()), "", Some(many[0].clone()), false),
    }
}

#[cfg(windows)]
fn app_id() -> String {
    use tauri_winrt_notification::Toast;
    if crate::config::sandboxed() {
        return Toast::POWERSHELL_APP_ID.to_string();
    }
    const ID: &str = "NIMVORO.Formora";
    // Register the name and icon shown on the toast (once per start; cheap).
    if let Ok((key, _)) = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).create_subkey(format!("Software\\Classes\\AppUserModelId\\{ID}")) {
        let _ = key.set_value("DisplayName", &"Formora");
        if let Some(icon) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("icon.png"))).filter(|p| p.exists()) {
            let _ = key.set_value("IconUri", &icon.to_string_lossy().to_string());
        }
    }
    ID.to_string()
}

#[cfg(windows)]
fn toast(app: &AppHandle, title: &str, body: &str, reveal_path: Option<PathBuf>, details: bool) {
    use tauri_winrt_notification::Toast;
    let lang = state::lang(app);
    let mut t = Toast::new(&app_id()).title(title);
    if !body.is_empty() {
        t = t.text1(body);
    }
    if reveal_path.is_some() {
        t = t.add_button(tr(&lang, "toast.show"), "show");
    }
    if details {
        t = t.add_button(tr(&lang, "toast.details"), "details");
    }
    let app2 = app.clone();
    t = t.on_activated(move |action| {
        match action.as_deref() {
            Some("show") => {
                if let Some(p) = &reveal_path {
                    reveal(p);
                }
            }
            Some("details") => crate::windows::open_progress(&app2),
            _ => {
                if let Some(p) = &reveal_path {
                    reveal(p);
                } else {
                    crate::windows::open_progress(&app2);
                }
            }
        }
        Ok(())
    });
    let _ = t.show();
}

#[cfg(not(windows))]
fn toast(_app: &AppHandle, title: &str, body: &str, _reveal_path: Option<PathBuf>, _details: bool) {
    let _ = std::process::Command::new("notify-send").args(["-a", "Formora", title, body]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
}

/// A plain notification (used for "update available").
pub fn simple(app: &AppHandle, title: &str) {
    toast(app, title, "", None, false);
}
