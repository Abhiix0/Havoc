#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;

mod isolation;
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
        .manage(isolation::agent::Broker::default())
        .manage(project::ProjectState::default())
        .manage(lab::LabState::default())
        .manage(isolation::IsolationState::default())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            isolation::reconcile_on_startup(app);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_app_info,
            project::read_source,
            isolation::agent::mcp_connection_status,
            isolation::agent::mcp_set_enabled,
            isolation::agent::mcp_pair,
            isolation::agent::mcp_reject,
            isolation::agent::mcp_revoke,
            project::open_project,
            project::refresh_project,
            project::close_project,
            lab::list_lab_fixtures,
            lab::start_lab_fixture,
            lab::get_lab_run,
            lab::cancel_lab_run,
            isolation::check_environment,
            isolation::isolation_status,
            isolation::recover_isolation,
            isolation::experiment_recovery,
            isolation::experiment_history,
            isolation::experiment_detail,
            isolation::investigation_report,
            isolation::investigation_finding,
            isolation::investigation_evidence,
            isolation::dependencies::dependency_status,
            isolation::dependencies::prepare_dependencies,
            isolation::dependencies::authorize_dependencies,
            isolation::dependencies::start_dependencies,
            isolation::dependencies::discard_dependencies,
            isolation::dependencies::remove_dependency_payload,
            isolation::dependencies::cancel_dependencies,
            isolation::prepare_isolation,
            isolation::authorize_isolation,
            isolation::start_isolation,
            isolation::cancel_isolation,
            project::discover_project_mutations,
            isolation::mutations::list_mutation_fixtures,
            isolation::mutations::mutation_status,
            isolation::mutations::prepare_mutation,
            isolation::mutations::discard_mutation,
            isolation::mutations::authorize_mutation,
            isolation::mutations::start_mutation,
            isolation::mutations::cancel_mutation,
            isolation::runtime_lab::runtime_compatibility,
            isolation::runtime_lab::list_runtime_fixtures,
            isolation::runtime_lab::runtime_status,
            isolation::runtime_lab::prepare_runtime,
            isolation::runtime_lab::discard_runtime,
            isolation::runtime_lab::authorize_runtime,
            isolation::runtime_lab::start_runtime,
            isolation::runtime_lab::cancel_runtime,
        ])
        .build(tauri::generate_context!());

    match desktop {
        Ok(app) => {
            app.run(|app, event| {
                if matches!(event, tauri::RunEvent::ExitRequested { .. }) {
                    isolation::agent::shutdown(app);
                }
                if !isolation::intercept_exit(app, &event) {
                    lab::on_event(app, event);
                }
            });
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("HAVOC could not start: {error}");
            ExitCode::FAILURE
        }
    }
}
