//! Tray icon and its menu: Open panel, Settings, Support the author, (Update), Exit. A double click opens the panel.

use crate::state::{self, shared, SUPPORT_URL};
use crate::strings::tr;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, TrayIconBuilder, TrayIconEvent};
use tauri::AppHandle;

const ID: &str = "main";

fn build_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let lang = state::lang(app);
    let menu = Menu::new(app)?;
    menu.append(&MenuItem::with_id(app, "panel", tr(&lang, "tray.panel"), true, None::<&str>)?)?;
    menu.append(&MenuItem::with_id(app, "settings", tr(&lang, "tray.settings"), true, None::<&str>)?)?;
    if let Some(tag) = shared(app).update_tag.lock().ok().and_then(|g| g.clone()) {
        menu.append(&MenuItem::with_id(app, "update", format!("{} ({tag})", tr(&lang, "tray.update")), true, None::<&str>)?)?;
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&MenuItem::with_id(app, "support", tr(&lang, "tray.support"), true, None::<&str>)?)?;
    menu.append(&MenuItem::with_id(app, "exit", tr(&lang, "tray.exit"), true, None::<&str>)?)?;
    Ok(menu)
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/32x32.png"))?;
    TrayIconBuilder::with_id(ID)
        .icon(icon)
        .tooltip(tr(&state::lang(app), "tray.tip"))
        .menu(&build_menu(app)?)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "panel" => crate::windows::open_panel(app),
            "settings" => crate::windows::open_settings(app),
            "update" => crate::windows::open_settings(app),
            "support" => crate::commands::open_url(SUPPORT_URL.to_string()),
            "exit" => {
                shared(app).queue.cancel_all();
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } = event {
                crate::windows::open_panel(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

/// Rebuilds the menu after the language changed or an update was found.
pub fn refresh(app: &AppHandle) {
    if let (Some(tray), Ok(menu)) = (app.tray_by_id(ID), build_menu(app)) {
        let _ = tray.set_menu(Some(menu));
        let _ = tray.set_tooltip(Some(tr(&state::lang(app), "tray.tip")));
    }
}
