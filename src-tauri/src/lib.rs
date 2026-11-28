//! Desktop shell. All core logic lives in the `dh-core` crate; these
//! re-exports keep `crate::api` / `crate::db` / `crate::activity` paths in
//! `commands.rs` valid.

// Needed on every platform: `toggle_devtools` calls `Manager` methods and is
// compiled everywhere, and the macOS native-menu setup uses `app.manage(...)`.
pub use dh_core::{activity, api, db};
use tauri::Manager;
pub mod activity_store;
pub mod ai;
pub mod app_menu;
pub mod commands;
pub mod file_open;
mod legacy_servers;
pub mod library_store;
pub mod local_connections;
pub mod secret_store;
pub mod updater;
pub mod workspace_state;

/// Opens or closes the inspector on the focused window (falling back to
/// "main"). Lives here rather than in the frontend so it still works when the
/// webview rendered nothing.
fn toggle_devtools(app: &tauri::AppHandle) {
    let window = app
        .webview_windows()
        .into_values()
        .find(|w| w.is_focused().unwrap_or(false))
        .or_else(|| app.get_webview_window("main"));
    if let Some(window) = window {
        if window.is_devtools_open() {
            window.close_devtools();
        } else {
            window.open_devtools();
        }
    }
}

/// View → Toggle Developer Tools from the custom Windows/Linux title bar (the
/// macOS native menu handles the same item in `on_menu_event` below).
#[tauri::command]
fn toggle_devtools_window(app: tauri::AppHandle) {
    toggle_devtools(&app);
}

/// File → Quit from the custom title bar. The window's own close button only
/// closes that one window; this exits the whole app like the native Quit item.
#[tauri::command]
fn quit_app(app: tauri::AppHandle) {
    app.exit(0);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_os::init())
        // `Builder::default()`'s `StateFlags` include DECORATIONS, which
        // restores a saved `decorated` value on top of the window AFTER it's
        // created — silently overriding `decorations: false` from
        // tauri.windows.conf.json / tauri.linux.conf.json with whatever was
        // last saved (e.g. `true`, from before the custom title bar existed).
        // Decorations here are static per platform, never toggled at runtime,
        // so this plugin has no business tracking or restoring that field.
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(
                    tauri_plugin_window_state::StateFlags::all()
                        & !tauri_plugin_window_state::StateFlags::DECORATIONS,
                )
                .build(),
        )
        .on_menu_event(|app_handle, event| {
            if event.id().as_ref() == app_menu::TOGGLE_DEVTOOLS_ID {
                toggle_devtools(app_handle);
                return;
            }
            use tauri::Emitter;
            let _ = app_handle.emit("menu-action", event.id().as_ref());
        })
        .setup(|app| {
            // macOS only: the real system menu bar. Windows/Linux get a custom,
            // VS-Code-style title bar drawn by the frontend instead (see
            // `src/app/studio/title-bar.tsx`) — those platforms run with
            // `decorations: false` (tauri.windows.conf.json / tauri.linux.conf.json)
            // and no native menu at all, since the custom one lives entirely in
            // the webview and dispatches straight into the store without needing
            // this round trip.
            #[cfg(target_os = "macos")]
            {
                let (menu, file_menu_items) = app_menu::build(app.handle())?;
                app.set_menu(menu)?;
                app.manage(file_menu_items);
            }

            // Windows/Linux: "Open with DH Studio" on a .db/.sqlite/.sqlite3 file
            // passes the path as a CLI argument on cold start. (macOS instead
            // delivers it via RunEvent::Opened, handled in run() below.)
            file_open::check_argv();

            // The team server screens are gone (spec 0010): drop the saved server
            // profiles and their sign in tokens once, silently.
            legacy_servers::cleanup(app.handle());

            app.manage(secret_store::SecretStore::new(app.path().app_data_dir()?));

            // The AI assistant's settings and live sessions (spec 0026). Loading
            // the settings file makes no network call.
            app.manage(ai::AiState::new(app.path().app_data_dir()?));

            // The downloaded-but-not-installed update package (see `updater.rs`).
            app.manage(updater::UpdaterState::default());

            // Hydrate the in-memory activity log from the previous run's
            // persisted snapshot before anything can log a fresh entry.
            let handle = app.handle().clone();
            activity::restore(activity_store::load(&handle));

            // Lets every logged entry carry a STABLE connection identity (see
            // `db::connection_stable_key`) instead of just the ephemeral runtime
            // conn_id — a fresh UUID every connect, so it can never match a past
            // session's entries for the same database. `db` owns the connection
            // registry this needs; `activity` stays free of a `db` dependency
            // otherwise (this indirection is the same reasoning as `set_emitter`).
            activity::set_conn_key_resolver(std::sync::Arc::new(db::connection_stable_key));

            // Forward activity entries to the frontend as Tauri events, and
            // persist the updated snapshot to disk so query history survives a
            // restart.
            activity::set_emitter(std::sync::Arc::new(move |entry| {
                {
                    use tauri::Emitter;
                    let _ = handle.emit("activity://entry", entry);
                }
                activity_store::persist(&handle);
            }));

            // Visible proof of which backend build is running — bump Cargo.toml
            // version when touching backend behavior so staleness is detectable.
            println!(
                "dh-studio backend v{} (activity: full-SQL capture ON)",
                env!("CARGO_PKG_VERSION")
            );
            if cfg!(debug_assertions) {
                app.handle().plugin(
                    tauri_plugin_log::Builder::default()
                        .level(log::LevelFilter::Info)
                        // sqlx warns when a pooled acquire waits >2s — expected for
                        // remote databases (Neon TLS handshake per cold connection),
                        // so silence just that target.
                        .filter(|meta| {
                            !(meta.target().starts_with("sqlx::pool::acquire")
                                && meta.level() == log::Level::Warn)
                        })
                        .build(),
                )?;
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_activity,
            commands::clear_activity,
            commands::set_save_app_activity,
            commands::open_database,
            commands::connect_postgres,
            commands::connect_mongodb,
            commands::connect_mysql,
            commands::open_database_path,
            commands::set_database_path,
            commands::create_database,
            commands::close_connection,
            commands::list_tables,
            commands::list_schemas,
            commands::list_databases,
            commands::list_schemas_in,
            commands::list_schema_objects,
            commands::object_definition,
            commands::list_roles,
            commands::list_role_details,
            commands::list_extensions,
            commands::list_documents,
            commands::list_documents_ext,
            commands::save_document,
            commands::insert_document,
            commands::run_mongo,
            commands::catalog_overview,
            commands::create_pg_database,
            commands::drop_pg_database,
            commands::create_pg_schema,
            commands::drop_pg_schema,
            commands::create_mongo_collection,
            commands::refresh_matview,
            commands::set_active_schema,
            commands::disconnect_database,
            commands::active_schema,
            commands::table_schema,
            commands::schema_graph,
            commands::mongo_graph,
            commands::mongo_field_tree,
            commands::run_sql,
            commands::run_sql_params,
            commands::execute_params,
            commands::execute_op,
            commands::execute_op_stream,
            commands::run_sql_stream,
            commands::run_mongo_stream,
            commands::cancel_run,
            commands::compare_data,
            commands::compare_data_to_file,
            commands::mongo_pipeline_compose,
            commands::mongo_pipeline_parse,
            commands::mongo_pipeline_render_stage,
            commands::mongo_filter_to_match,
            commands::mongo_pipeline_preview,
            commands::mongo_pipeline_run_stream,
            commands::sql_builder_preview,
            commands::explain_sql,
            commands::explain_mongo,
            commands::monitor_snapshot,
            commands::monitor_kill,
            commands::save_database,
            commands::duplicate_table,
            commands::import_rows,
            commands::import_capabilities,
            commands::apply_schema_ops,
            commands::plan_schema_ops,
            commands::read_file,
            commands::write_file,
            commands::show_snap_overlay,
            commands::open_new_window,
            local_connections::list_local_connections,
            local_connections::save_local_connection,
            local_connections::update_local_connection,
            local_connections::delete_local_connection,
            local_connections::get_local_connection_secret,
            local_connections::migrate_local_connections,
            secret_store::take_secret_store_notice,
            commands::ai_settings_get,
            commands::ai_settings_save,
            commands::ai_key_set,
            commands::ai_key_delete,
            commands::ai_list_models,
            commands::ai_access_get,
            commands::ai_access_set,
            commands::ai_access_list,
            commands::ai_session_start,
            commands::ai_send,
            commands::ai_write_resolve,
            commands::ai_stop,
            commands::ai_authenticate,
            commands::ai_detect_agents,
            commands::ai_session_end,
            commands::ai_chat_start,
            commands::ai_chat_send,
            commands::ai_retry,
            commands::ai_sessions_list,
            commands::ai_session_delete,
            commands::ai_history_clear,
            commands::ai_queue_update,
            commands::ai_model_set,
            commands::ai_app_action_result,
            commands::ai_card_answer,
            commands::ai_setting_undo,
            commands::ai_tab_run,
            commands::ai_pty_input,
            commands::ai_pty_resize,
            commands::ai_pty_snapshot,
            commands::ai_agent_action,
            commands::ai_agent_commands,
            commands::ai_view_set,
            file_open::take_pending_open_path,
            updater::updater_download,
            updater::updater_install_and_restart,
            #[cfg(target_os = "macos")]
            app_menu::set_menu_context,
            toggle_devtools_window,
            quit_app,
            workspace_state::load_workspace_state,
            workspace_state::save_workspace_state,
            workspace_state::clear_workspace_state,
            library_store::library_load,
            library_store::library_save,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            // macOS (any start) and a warm second-open on any platform: the OS
            // hands us the file via this event instead of argv. Buffer it the
            // same way as the argv case (file_open::check_argv) and also emit a
            // live event for the (already-running) frontend to pick up right
            // away. `RunEvent::Opened` only exists on macOS/iOS/Android —
            // Windows/Linux deliver the file path via argv instead (see
            // `file_open::check_argv` above).
            #[cfg(any(target_os = "macos", target_os = "ios", target_os = "android"))]
            if let tauri::RunEvent::Opened { urls } = &event {
                if let Some(path) = urls.first().and_then(|u| u.to_file_path().ok()) {
                    let path = path.to_string_lossy().to_string();
                    file_open::set_pending(path.clone());
                    use tauri::Emitter;
                    let _ = app_handle.emit("file-associations://open", path);
                }
            }

            // Gracefully close every open database connection (PG pools, SQLite
            // WAL merge…) before the app actually quits, instead of leaving them
            // to a bare process kill. Multi-window aware: `ExitRequested` only
            // fires once, when the app as a whole is really about to exit (e.g.
            // the last window closed, or Cmd+Q) — not per-window, so closing one
            // of several open windows doesn't tear down connections the others
            // still need. `close_all` is async, so the exit is deferred
            // (`prevent_exit`) until it finishes, then `exit(0)` — which itself
            // re-fires `ExitRequested`; `EXITING` stops that second pass from
            // spawning another cleanup and deferring forever.
            //
            // A waiting update installs here too, after the databases are closed,
            // so closing the app applies it (see `updater::install_pending_on_quit`).
            //
            // Restart requests (`app.restart()` from `updater_install_and_restart`)
            // are skipped: `prevent_exit` is ignored for them, so this cleanup task
            // would race the restart with `exit(0)`, and that command has already
            // installed and closed the databases itself.
            if let tauri::RunEvent::ExitRequested { api, code, .. } = &event {
                if *code == Some(tauri::RESTART_EXIT_CODE) {
                    return;
                }
                use std::sync::atomic::{AtomicBool, Ordering};
                static EXITING: AtomicBool = AtomicBool::new(false);
                if !EXITING.swap(true, Ordering::SeqCst) {
                    api.prevent_exit();
                    let handle = app_handle.clone();
                    commands::ai_end_all(&handle);
                    tauri::async_runtime::spawn(async move {
                        db::close_all().await;
                        updater::install_pending_on_quit(&handle).await;
                        handle.exit(0);
                    });
                }
            }
        });
}
