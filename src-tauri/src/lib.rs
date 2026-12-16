pub mod adapters;
pub mod commands;
pub mod engine;
pub mod export;
pub mod models;
pub mod probes;
pub mod scoring;
pub mod storage;
pub mod baseline;
pub mod tasks;
mod updates;
#[cfg(test)]
mod update_tests;
pub mod execution;
pub mod diagnostics;
pub mod reporting;
pub mod evidence;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod regression_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod lifecycle_tests;
#[cfg(test)]
mod adapter_tests;
#[cfg(test)]
mod domain_tests;
#[cfg(test)]
mod budget_tests;
#[cfg(test)]
mod evidence_tests;
#[cfg(test)]
mod scoring_tests;

use std::sync::Arc;

use tauri::Manager;

use crate::commands::AppState;
use crate::storage::AppStorage;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(commands::UpdateCache::default())
        .setup(|app| {
            let app_data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::env::temp_dir().join("realmodel_data"));
            let storage = AppStorage::new(&app_data_dir)
                .expect("Failed to initialize RealModel local SQLite database");

            app.manage(AppState {
                storage: Arc::new(storage),
                tasks: tasks::TaskManager::default(),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::prepare_app_update,
            commands::restart_for_update,
            commands::test_connection,
            commands::start_audit,
            commands::record_official_baseline,
            commands::cancel_running_task,
            commands::list_official_baselines,
            commands::rename_official_baseline,
            commands::delete_official_baseline,
            commands::export_official_baseline_dialog,
            commands::import_official_baseline_dialog,
            commands::list_audit_reports,
            commands::get_audit_report,
            commands::delete_audit_report,
            commands::export_report_dialog,
            commands::save_png_card_dialog,
            commands::save_pdf_report_dialog,
        ])
        .run(tauri::generate_context!())
        .expect("error while running RealModel desktop application");
}
