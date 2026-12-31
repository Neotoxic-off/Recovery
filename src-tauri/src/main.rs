#![windows_subsystem = "windows"]

mod case;
mod commands;
mod disk_map;
mod drives;
mod error;
mod evidence;
mod location;
mod preview;
mod scanning;
mod session;
mod stats;
mod system;
mod views;

use session::Workspace;

fn main() -> tauri::Result<()> {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Workspace::default())
        .register_asynchronous_uri_scheme_protocol("preview", |context, request, responder| {
            preview::serve(context.app_handle().clone(), request, responder);
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_drives,
            commands::list_snapshots,
            commands::start_scan,
            commands::resume_scan,
            commands::scan_result,
            commands::diagnose,
            commands::create_image,
            commands::verify_files,
            commands::save_case,
            commands::open_case,
            commands::last_case,
            commands::forget_last_case,
            commands::check_evidence,
            commands::cancel,
            commands::recover_files,
            commands::rebuild_video,
            commands::save_report,
            commands::reveal,
        ])
        .run(tauri::generate_context!())
}
