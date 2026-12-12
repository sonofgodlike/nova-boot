mod convert;
mod files;
mod preview;
mod problems;

use std::sync::Mutex;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            // Working folders of new themes that were never saved, from earlier runs.
            if let Ok(root) = files::working_root(app.handle()) {
                files::clean_old_working(&root, std::time::SystemTime::now(), std::time::Duration::from_secs(7 * 24 * 3600));
            }
            Ok(())
        })
        .manage(Mutex::new(preview::PreviewCache::default()))
        // Folders and files the user picked in the app's dialogs: the only ones the app reads or writes.
        .manage(Mutex::new(files::Picked::default()))
        .invoke_handler(tauri::generate_handler![
            preview::render_preview,
            preview::measure_preview_text,
            preview::preview_problems,
            files::pick,
            files::new_theme,
            files::open_theme,
            files::add_file,
            files::add_video,
            files::read_video,
            files::save_theme,
            files::export_theme,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
