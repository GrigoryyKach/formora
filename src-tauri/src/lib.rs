//! Formora: Ctrl-drag file converter and quick photo and video editor.
//!
//! The Rust side owns everything that must work in the background (hooks, tray, queue, ffmpeg) and creates
//! WebView windows only on demand; the pages in `src/` only draw.

pub mod autostart;
pub mod commands;
pub mod config;
pub mod editor;
pub mod ffmpeg;
pub mod ffmpeg_dl;
pub mod formats;
#[cfg(windows)]
pub mod hook_win;
pub mod imaging;
pub mod menu;
pub mod notify;
pub mod queue;
pub mod selfupdate;
pub mod state;
pub mod strings;
pub mod trigger;
pub mod tray;
pub mod windows;

use state::{Shared, TOOL_ID};
use tauri::{DragDropEvent, Emitter, Manager, RunEvent, WindowEvent};

pub fn run() {
    // After a self-update: wait for the old process, then remove its leftovers.
    selfupdate::startup(TOOL_ID);
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `formora --convert ...` and `formora --edit ...` do their job and leave; they do not become the background app.
    let oneshot = args.first().is_some_and(|a| a == "--convert" || a == "--edit");

    let mut cfg = config::load();
    if cfg.language.is_none() {
        let marker = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())).and_then(|d| config::marker_language(&d));
        cfg.language = Some(marker.unwrap_or_else(|| "en".into()));
        let _ = config::save(&cfg);
    }
    // The static FFmpeg of version 1.0.0 is replaced by the lighter shared build: drop our own old copy (only ours),
    // the download is offered again when it is needed.
    ffmpeg::drop_outdated_own_copy(&config::data_dir());
    let startup_cfg = cfg.clone();

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            commands::handle_args(app, &args[1..], Some(&cwd));
        }))
        .plugin(tauri_plugin_dialog::init())
        .manage(commands::Upd::default())
        .manage(Shared::new(cfg, oneshot))
        .setup(move |app| {
            let h = app.handle().clone();
            if !oneshot {
                let _ = tray::create(&h);
                menu::set_trigger(&startup_cfg.trigger);
                menu::start_hooks(&h);
                menu::prewarm(&h);
                windows::trim_memory_later(&h);
                // Keep the autostart entry pointing at the exe that is running (it moves with updates and reinstalls).
                autostart::set(startup_cfg.autostart);
                if startup_cfg.check_updates && !config::sandboxed() {
                    let h2 = h.clone();
                    std::thread::spawn(move || {
                        if commands::do_check(&h2).is_some() {
                            if let Some(tag) = state::shared(&h2).update_tag.lock().ok().and_then(|g| g.clone()) {
                                tray::refresh(&h2);
                                notify::simple(&h2, &format!("Formora {tag}: {}", strings::tr(&state::lang(&h2), "toast.update")));
                            }
                        }
                    });
                }
            }
            commands::handle_args(&h, &args, None);
            Ok(())
        })
        .on_window_event(|window, event| {
            let app = window.app_handle();
            match event {
                WindowEvent::DragDrop(d) => match (window.label(), d) {
                    ("menu", DragDropEvent::Enter { paths, position }) => menu::drag_enter(app, paths, (position.x, position.y)),
                    ("menu", DragDropEvent::Over { position }) => menu::drag_over(app, (position.x, position.y)),
                    ("menu", DragDropEvent::Drop { paths, position }) => {
                        if let Ok(mut m) = state::shared(app).menu.lock() {
                            m.files = menu::only_files(paths);
                        }
                        menu::drag_drop(app, (position.x, position.y));
                    }
                    ("menu", DragDropEvent::Leave) => menu::drag_leave(app),
                    ("panel", DragDropEvent::Enter { .. }) => {
                        let _ = app.emit_to("panel", "panel:hover", true);
                    }
                    ("panel", DragDropEvent::Drop { paths, .. }) => {
                        let _ = app.emit_to("panel", "panel:hover", false);
                        let files = menu::only_files(paths);
                        if !files.is_empty() {
                            let _ = app.emit_to("panel", "panel:files", menu::lists_for(&files));
                        }
                    }
                    ("panel", DragDropEvent::Leave) => {
                        let _ = app.emit_to("panel", "panel:hover", false);
                    }
                    _ => {}
                },
                WindowEvent::Destroyed => windows::window_destroyed(app, window.label()),
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::init_state,
            commands::save_config,
            commands::menu_ready,
            commands::menu_close,
            commands::menu_painted,
            commands::lists,
            commands::run_action,
            commands::pick_files,
            commands::pick_save,
            commands::pick_ffmpeg,
            commands::queue_snapshot,
            commands::cancel_job,
            commands::reveal,
            commands::ffmpeg_info,
            commands::ffmpeg_check,
            commands::ffmpeg_download,
            commands::ffmpeg_download_state,
            commands::close_window,
            commands::open_settings,
            commands::exit_app,
            commands::editor_init,
            commands::photo_open,
            commands::photo_preview,
            commands::photo_estimate,
            commands::media_open,
            commands::media_proxy,
            commands::media_thumbs,
            commands::media_wave,
            commands::photo_save,
            commands::media_save,
            commands::batch_run,
            commands::check_update,
            commands::apply_update,
            commands::update_phase,
            commands::open_url,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Formora");

    app.run(move |app, event| {
        if let RunEvent::ExitRequested { code, api, .. } = event {
            // Closing the last window must not end the background app; `exit` (the tray item) carries a code.
            if code.is_none() && (!oneshot || state::shared(app).queue.busy()) {
                api.prevent_exit();
            }
        }
    });
}
