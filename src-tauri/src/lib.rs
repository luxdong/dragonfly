mod commands;
pub mod db;
pub mod mqtt_manager;
mod schedule;
mod settings;
pub mod updater;

use db::Db;
use mqtt_manager::MqttManager;
use tauri::Manager;

/// 旧版（identifier=com.mqttxx.desktop）数据目录迁移：整库拷到新目录，只拷不删。
/// 新库已存在说明迁移过或全新安装，直接跳过；缺 WAL/SHM 时只拷主库也可安全打开。
fn migrate_legacy_data_dir(new_dir: &std::path::Path) {
    let Some(parent) = new_dir.parent() else { return };
    let legacy_db = parent.join("com.mqttxx.desktop").join("mqttxx.db");
    let new_db = new_dir.join("dragonfly.db");
    if new_db.exists() || !legacy_db.exists() {
        return;
    }
    let copy = |from: &std::path::Path, to: &std::path::Path| {
        if let Err(e) = std::fs::copy(from, to) {
            eprintln!("[data:migrate] copy {} failed: {e}", from.display());
        }
    };
    copy(&legacy_db, &new_db);
    copy(
        &legacy_db.with_extension("db-wal"),
        &new_db.with_extension("db-wal"),
    );
    copy(
        &legacy_db.with_extension("db-shm"),
        &new_db.with_extension("db-shm"),
    );
    eprintln!("[data:migrate] legacy db moved to {}", new_db.display());
}

pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            migrate_legacy_data_dir(&dir);
            let conn = db::open(&dir.join("dragonfly.db"))?;
            app.manage(Db(std::sync::Mutex::new(conn)));
            app.manage(MqttManager::new(app.handle().clone()));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::connection_list,
            commands::connection_save,
            commands::connection_delete,
            commands::subscription_list,
            commands::subscription_add,
            commands::subscription_set_active,
            commands::subscription_rename,
            commands::subscription_delete,
            commands::connect,
            commands::disconnect,
            commands::subscribe_live,
            commands::unsubscribe_live,
            commands::publish,
            commands::publish_history_list,
            commands::publish_history_set_pinned,
            commands::publish_history_rename,
            commands::publish_history_edit,
            commands::publish_history_clear,
            commands::publish_group_list,
            commands::publish_group_create,
            commands::publish_group_rename,
            commands::publish_group_delete,
            commands::publish_group_copy,
            commands::publish_history_move_to_group,
            updater::current_version,
            updater::check_update,
            updater::download_update,
            updater::install_update,
            commands::message_list,
            commands::message_clear,
            commands::message_search,
            commands::export_messages,
            commands::pick_cert_file,
            commands::settings_get,
            commands::settings_set,
            commands::env_var_list,
            commands::env_var_add,
            commands::env_var_update,
            commands::env_var_delete,
            commands::rule_list,
            commands::rule_save,
            commands::rule_delete,
            commands::rule_set_enabled,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
