#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod project;

#[tauri::command]
fn get_app_info() -> havoc_core::AppInfo<'static> {
    havoc_core::app_info(env!("CARGO_PKG_VERSION"))
}

fn main() {
    if let Err(error) = tauri::Builder::default()
        .manage(project::ProjectState::default())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            get_app_info,
            project::open_project,
            project::refresh_project,
            project::close_project
        ])
        .run(tauri::generate_context!())
    {
        eprintln!("HAVOC could not start: {error}");
        std::process::exit(1);
    }
}
