mod adb;
mod commands;
mod config;
mod domain;
mod error;
mod services;
mod state;
mod storage;
mod toolchain;

use tauri::Manager;
use tracing_subscriber::EnvFilter;

use crate::state::AppState;

pub fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,mdroids_lib=debug")))
        .init();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .register_uri_scheme_protocol("thumb", |ctx, request| {
            services::screenshot::serve_thumb(ctx.app_handle(), &request)
        })
        .setup(|app| {
            let state = AppState::build(app.handle().clone())?;
            state.start_background();
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::system::get_dashboard,
            commands::system::check_platform_tools_latest,
            commands::system::download_platform_tools,
            commands::system::use_platform_tools,
            commands::system::get_adb_status,
            commands::system::check_scrcpy_latest,
            commands::system::use_scrcpy_version,
            commands::system::delete_platform_tools,
            commands::system::restart_adb_server,
            commands::system::download_scrcpy_server,
            commands::system::get_settings,
            commands::system::save_settings,
            commands::devices::list_devices,
            commands::devices::set_device_note,
            commands::devices::remove_device,
            commands::devices::refresh_screenshot,
            commands::devices::save_screenshot,
            commands::devices::open_screenshot,
            commands::devices::reveal_screenshot,
            commands::devices::shutdown_device,
            commands::devices::reboot_device,
            commands::devices::connect_device,
            commands::devices::disconnect_device,
            commands::devices::pair_device,
            commands::devices::enable_wireless,
            commands::apps::list_apps,
            commands::apps::uninstall_app,
            commands::apps::install_apk,
            commands::apps::export_app,
            commands::apps::launch_app,
            commands::apps::list_activities,
            commands::apps::stop_app,
            commands::apps::freeze_app,
            commands::apps::unfreeze_app,
            commands::files::list_dir,
            commands::files::pull_path,
            commands::files::start_file_drag,
            commands::files::cancel_download,
            commands::files::reveal_download,
            commands::files::push_file,
            commands::files::delete_path,
            commands::files::make_dir,
            commands::files::rename_path,
            commands::files::start_backup,
            commands::files::cancel_backup,
            commands::files::agent_available,
            commands::groups::list_groups,
            commands::groups::save_group,
            commands::groups::delete_group,
            commands::groups::add_group_members,
            commands::groups::remove_group_members,
            commands::tasks::list_tasks,
            commands::tasks::save_task,
            commands::tasks::delete_task,
            commands::tasks::set_task_enabled,
            commands::tasks::run_task_now,
            commands::tasks::list_task_runs,
            commands::tasks::batch_run,
            commands::tasks::preview_cron,
            commands::tasks::test_task_steps,
            commands::tasks::capture_screen,
            commands::tasks::list_running_tasks,
            commands::discovery::list_discovered,
            commands::scrcpy::scrcpy_start,
            commands::scrcpy::scrcpy_control,
            commands::scrcpy::scrcpy_stop,
        ])
        .run(tauri::generate_context!())
        .expect("MDroids 启动失败");
}
