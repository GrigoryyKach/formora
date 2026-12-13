//! "Start with the system": HKCU Run on Windows, a `.desktop` file in `~/.config/autostart` on Linux.
//! A sandboxed run (`FORMORA_DATA_DIR`) never touches either.

use crate::config::sandboxed;

#[cfg(windows)]
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

pub fn set(enabled: bool) {
    if sandboxed() {
        return;
    }
    #[cfg(windows)]
    {
        use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};
        use winreg::RegKey;
        let Ok(key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE) else { return };
        if enabled {
            if let Ok(exe) = std::env::current_exe() {
                let _ = key.set_value("Formora", &format!("\"{}\"", exe.display()));
            }
        } else {
            let _ = key.delete_value("Formora");
        }
    }
    #[cfg(not(windows))]
    {
        let Some(dir) = dirs::config_dir().map(|d| d.join("autostart")) else { return };
        let file = dir.join("formora.desktop");
        if enabled {
            if let Ok(exe) = std::env::current_exe() {
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::fs::write(&file, format!("[Desktop Entry]\nType=Application\nName=Formora\nExec=\"{}\"\nX-GNOME-Autostart-enabled=true\n", exe.display()));
            }
        } else {
            let _ = std::fs::remove_file(&file);
        }
    }
}

/// Whether the autostart entry exists right now.
pub fn is_set() -> bool {
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        RegKey::predef(HKEY_CURRENT_USER).open_subkey(RUN_KEY).and_then(|k| k.get_value::<String, _>("Formora")).is_ok()
    }
    #[cfg(not(windows))]
    {
        dirs::config_dir().is_some_and(|d| d.join("autostart").join("formora.desktop").exists())
    }
}
