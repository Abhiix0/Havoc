#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;

mod lab;
mod project;

#[tauri::command]
fn get_app_info() -> havoc_core::AppInfo<'static> {
    havoc_core::app_info(env!("CARGO_PKG_VERSION"))
}

fn main() -> ExitCode {
    if let Some(exit) = havoc_core::baseline::dispatch_fixture() {
        return exit;
    }

    let desktop = tauri::Builder::default()
        .manage(project::ProjectState::default())
        .manage(lab::LabState::default())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            get_app_info,
            project::open_project,
            project::refresh_project,
            project::close_project,
            lab::list_lab_fixtures,
            lab::start_lab_fixture,
            lab::get_lab_run,
            lab::cancel_lab_run,
        ])
        .build(tauri::generate_context!());

    match desktop {
        Ok(app) => {
            app.run(lab::on_event);
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("HAVOC could not start: {error}");
            ExitCode::FAILURE
        }
    }
}
