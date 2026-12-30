use crate::config::{config_differs_for_engine, new_subscription_id, now_unix, random_hex};
use crate::engine;
use crate::helper;
use crate::model::{
    normalize_custom_rules, AppSettings, AppStore, BackupFile, Bootstrap, Subscription,
    SubscriptionPreview, STORE_VERSION,
};
use crate::state::AppState;
use crate::storage;
use crate::sysproxy;
use reqwest::Method;
use std::fs;
use std::path::Path;
use std::process::Command;
use tauri::{AppHandle, Emitter, Manager};

async fn with_proc<T, F>(app: AppHandle, f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&AppHandle, &AppState) -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let _guard = state
            .proc_lock
            .lock()
            .map_err(|_| "内部操作锁异常".to_string())?;
        f(&app, &state)
    })
    .await
    .map_err(|e| format!("后台任务异常: {e}"))?
}

async fn with_blocking<T, F>(app: AppHandle, f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&AppHandle, &AppState) -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        f(&app, &state)
    })
    .await
    .map_err(|e| format!("后台任务异常: {e}"))?
}

fn validate_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    let count = name.chars().count();
    if count == 0 {
        return Err("订阅名称不能为空".into());
    }
    if count > 40 {
        return Err("订阅名称不能超过 40 个字符".into());
    }
    if name.chars().any(|c| c.is_control()) {
        return Err("订阅名称不能包含控制字符".into());
    }
    Ok(name.to_string())
}

fn save_new_store(
    app: &AppHandle,
    state: &AppState,
    new_store: &AppStore,
) -> Result<(), String> {
    new_store.settings.validate()?;
    storage::save_store(&state.data_dir, new_store)?;
    *state.store.lock().unwrap() = new_store.clone();
    engine::emit_state(app);
    Ok(())
}

fn commit_restart(
    app: &AppHandle,
    state: &AppState,
    old_store: &AppStore,
    new_store: &AppStore,
) -> Result<Bootstrap, String> {
    save_new_store(app, state, new_store)?;
    match engine::start_core_locked(app, state) {
        Ok(_) => engine::bootstrap_now(app),
        Err(error) => {
            let _ = storage::save_store(&state.data_dir, old_store);
            *state.store.lock().unwrap() = old_store.clone();
            engine::emit_state(app);
            match engine::start_core_locked(app, state) {
                Ok(_) => Err(error),
                Err(recovery) => Err(format!("{error}\n恢复原配置也失败：{recovery}")),
            }
        }
    }
}

fn normalize_settings_lists(settings: &mut AppSettings) {
    settings.custom_rules = match normalize_custom_rules(&settings.custom_rules) {
        Ok(rules) => rules,
        Err(_) => settings.custom_rules.clone(),
    };
    settings.nameservers = settings
        .nameservers
        .iter()
        .map(|item| item.trim().to_string())
        .filter(|item| !item.is_empty())
        .collect();
    settings.default_nameservers = settings
        .default_nameservers
        .iter()
        .map(|item| item.trim().to_string())
        .filter(|item| !item.is_empty())
        .collect();
    settings.fake_ip_range = settings.fake_ip_range.trim().to_string();
    settings.test_url = settings.test_url.trim().to_string();
    settings.system_proxy_bypass = settings
        .system_proxy_bypass
        .iter()
        .map(|item| item.trim().to_string())
        .filter(|item| !item.is_empty())
        .collect();
    if settings.system_proxy_bypass.is_empty() {
        settings.system_proxy_bypass = AppSettings::default().system_proxy_bypass;
    }
}

fn add_subscription_blocking(
    app: &AppHandle,
    state: &AppState,
    name: String,
    url: String,
    update_interval_min: Option<u32>,
) -> Result<Bootstrap, String> {
    let name = validate_name(&name)?;
    engine::sanitized_url(&url)?;
    let old_store = state.store.lock().unwrap().clone();
    if old_store.subscriptions.len() >= 100 {
        return Err("最多支持 100 条订阅".into());
    }
    let mut id = new_subscription_id();
    for _ in 0..16 {
        if !old_store.subscriptions.iter().any(|sub| sub.id == id) {
            break;
        }
        id = new_subscription_id();
    }
    let mut new_store = old_store.clone();
    let subscription = Subscription {
        id,
        name,
        url: url.trim().to_string(),
        enabled: true,
        auto_update: true,
        update_interval_min,
        created_at: now_unix(),
        ..Default::default()
    };
    subscription.validate()?;
    new_store.subscriptions.push(subscription);
    commit_restart(app, state, &old_store, &new_store)
}

fn update_subscription_blocking(
    app: &AppHandle,
    state: &AppState,
    id: String,
    name: String,
    url: String,
    auto_update: bool,
    update_interval_min: Option<u32>,
) -> Result<Bootstrap, String> {
    let name = validate_name(&name)?;
    engine::sanitized_url(&url)?;
    let old_store = state.store.lock().unwrap().clone();
    let index = old_store
        .subscriptions
        .iter()
        .position(|sub| sub.id == id)
        .ok_or_else(|| "订阅不存在".to_string())?;
    let url_changed = old_store.subscriptions[index].url != url.trim();
    let mut new_store = old_store.clone();
    {
        let sub = &mut new_store.subscriptions[index];
        sub.name = name;
        sub.url = url.trim().to_string();
        sub.auto_update = auto_update;
        sub.update_interval_min = update_interval_min;
        sub.validate()?;
        if url_changed {
            sub.updated_at = None;
            sub.node_count = None;
            sub.upload = None;
            sub.download = None;
            sub.total = None;
            sub.expires_at = None;
        }
    }
    if url_changed {
        let _ = fs::remove_file(engine::core_dir(state).join("proxies").join(format!("{id}.yaml")));
    }
    commit_restart(app, state, &old_store, &new_store)
}

fn set_subscription_enabled_blocking(
    app: &AppHandle,
    state: &AppState,
    id: String,
    enabled: bool,
) -> Result<Bootstrap, String> {
    let old_store = state.store.lock().unwrap().clone();
    let mut new_store = old_store.clone();
    let sub = new_store
        .subscriptions
        .iter_mut()
        .find(|sub| sub.id == id)
        .ok_or_else(|| "订阅不存在".to_string())?;
    if sub.enabled == enabled {
        return engine::bootstrap_now(app);
    }
    sub.enabled = enabled;
    commit_restart(app, state, &old_store, &new_store)
}

fn set_subscription_auto_update_blocking(
    app: &AppHandle,
    state: &AppState,
    id: String,
    auto_update: bool,
) -> Result<Bootstrap, String> {
    let old_store = state.store.lock().unwrap().clone();
    let mut new_store = old_store.clone();
    let sub = new_store
        .subscriptions
        .iter_mut()
        .find(|sub| sub.id == id)
        .ok_or_else(|| "订阅不存在".to_string())?;
    if sub.auto_update == auto_update {
        return engine::bootstrap_now(app);
    }
    sub.auto_update = auto_update;
    commit_restart(app, state, &old_store, &new_store)
}

fn delete_subscription_blocking(
    app: &AppHandle,
    state: &AppState,
    id: String,
) -> Result<Bootstrap, String> {
    let old_store = state.store.lock().unwrap().clone();
    if !old_store.subscriptions.iter().any(|sub| sub.id == id) {
        return Err("订阅不存在".into());
    }
    let mut new_store = old_store.clone();
    new_store.subscriptions.retain(|sub| sub.id != id);
    let result = commit_restart(app, state, &old_store, &new_store)?;
    let _ = fs::remove_file(engine::core_dir(state).join("proxies").join(format!("{id}.yaml")));
    Ok(result)
}

fn refresh_subscription_blocking(
    app: &AppHandle,
    state: &AppState,
    id: String,
) -> Result<Bootstrap, String> {
    let store = state.store.lock().unwrap().clone();
    if !store.subscriptions.iter().any(|sub| sub.id == id) {
        return Err("订阅不存在".into());
    }
    let running = state.core.lock().unwrap().snapshot.status == "running";
    if !running {
        return Err("代理内核尚未就绪，请稍后再试".into());
    }
    let path = format!("/providers/proxies/{id}");
    engine::clash_request(&store.settings, Method::PUT, &path, None, 60)
        .map_err(|error| format!("更新订阅失败：{error}"))?;
    engine::sync_subscription_metadata(app, state)
}

fn update_settings_blocking(
    app: &AppHandle,
    state: &AppState,
    mut settings: AppSettings,
) -> Result<Bootstrap, String> {
    let old_store = state.store.lock().unwrap().clone();
    settings.system_proxy_enabled = old_store.settings.system_proxy_enabled;
    settings.tun_enabled = old_store.settings.tun_enabled;
    settings.controller_secret = old_store.settings.controller_secret.clone();
    settings.custom_rules = normalize_custom_rules(&settings.custom_rules)?;
    normalize_settings_lists(&mut settings);
    if old_store.settings.system_proxy_enabled
        && settings.mixed_port != old_store.settings.mixed_port
    {
        return Err("系统代理正在接管流量，请先关闭系统代理，再修改混合端口。".into());
    }
    settings.validate()?;

    let mut new_store = old_store.clone();
    new_store.settings = settings;
    save_new_store(app, state, &new_store)?;
    if !config_differs_for_engine(&old_store.settings, &new_store.settings) {
        return engine::bootstrap_now(app);
    }
    match engine::start_core_locked(app, state) {
        Ok(_) => engine::bootstrap_now(app),
        Err(error) => {
            let _ = storage::save_store(&state.data_dir, &old_store);
            *state.store.lock().unwrap() = old_store.clone();
            engine::emit_state(app);
            match engine::start_core_locked(app, state) {
                Ok(_) => Err(error),
                Err(recovery) => Err(format!("{error}\n恢复原配置也失败：{recovery}")),
            }
        }
    }
}

fn set_mode_blocking(
    app: &AppHandle,
    state: &AppState,
    mode: String,
) -> Result<Bootstrap, String> {
    if !["rule", "global", "direct"].contains(&mode.as_str()) {
        return Err("未知的代理模式".into());
    }
    let old_store = state.store.lock().unwrap().clone();
    let running = state.core.lock().unwrap().snapshot.status == "running";
    if running {
        engine::apply_mode(&old_store.settings, &mode)?;
    }
    let mut new_store = old_store;
    new_store.settings.mode = mode;
    storage::save_store(&state.data_dir, &new_store)?;
    *state.store.lock().unwrap() = new_store;
    engine::emit_state(app);
    engine::bootstrap_now(app)
}

fn save_rules_blocking(
    app: &AppHandle,
    state: &AppState,
    rules: Vec<String>,
) -> Result<Bootstrap, String> {
    let normalized = normalize_custom_rules(&rules)?;
    let old_store = state.store.lock().unwrap().clone();
    let mut new_store = old_store.clone();
    new_store.settings.custom_rules = normalized;
    commit_restart(app, state, &old_store, &new_store)
}

fn set_system_proxy_blocking(
    app: &AppHandle,
    state: &AppState,
    enabled: bool,
) -> Result<Bootstrap, String> {
    let old_store = state.store.lock().unwrap().clone();
    if enabled == old_store.settings.system_proxy_enabled {
        return engine::bootstrap_now(app);
    }
    let snapshot_path = engine::proxy_snapshot_path(state);
    if enabled {
        if old_store.settings.tun_enabled {
            return Err("TUN 模式已接管流量，请先关闭 TUN 模式".into());
        }
        if !old_store.subscriptions.iter().any(|sub| sub.enabled) {
            return Err("请先添加并启用至少一条订阅".into());
        }
        if state.core.lock().unwrap().snapshot.status != "running" {
            return Err("代理内核尚未就绪，请稍后重试".into());
        }
        let original = sysproxy::snapshot()?;
        let services: Vec<String> = original
            .services
            .iter()
            .map(|service| service.service.clone())
            .collect();
        let bytes = serde_json::to_vec_pretty(&original)
            .map_err(|e| format!("保存系统代理快照失败: {e}"))?;
        storage::write_private_file(&snapshot_path, &bytes)?;
        if let Err(error) = helper::apply_system_proxy(
            &state.resources_dir,
            &state.data_dir,
            &services,
            old_store.settings.mixed_port,
            &old_store.settings.system_proxy_bypass,
        ) {
            if error.contains("已取消管理员授权") || error.contains("安装特权助手失败") {
                let _ = fs::remove_file(&snapshot_path);
                return Err(error);
            }
            return match helper::restore_system_proxy(
                &state.resources_dir,
                &state.data_dir,
                &original,
            ) {
                Ok(()) => {
                    let _ = fs::remove_file(&snapshot_path);
                    Err(format!("{error}\n系统代理修改未完成，已恢复原设置。"))
                }
                Err(rollback_error) => {
                    let mut pending = old_store.clone();
                    pending.settings.system_proxy_enabled = true;
                    let _ = save_new_store(app, state, &pending);
                    Err(format!(
                        "{error}\n自动恢复原设置失败：{rollback_error}。系统代理可能仍处于修改中，请再次关闭系统代理以恢复。"
                    ))
                }
            };
        }
        let mut new_store = old_store.clone();
        new_store.settings.system_proxy_enabled = true;
        if let Err(error) = save_new_store(app, state, &new_store) {
            return match helper::restore_system_proxy(
                &state.resources_dir,
                &state.data_dir,
                &original,
            ) {
                Ok(()) => {
                    let _ = fs::remove_file(&snapshot_path);
                    Err(format!("{error}\n系统代理设置已恢复。"))
                }
                Err(rollback_error) => {
                    let mut pending = old_store.clone();
                    pending.settings.system_proxy_enabled = true;
                    let _ = save_new_store(app, state, &pending);
                    Err(format!(
                        "{error}\n系统代理已改写但自动恢复失败：{rollback_error}。请再次关闭系统代理以恢复。"
                    ))
                }
            };
        }
        engine::bootstrap_now(app)
    } else {
        if snapshot_path.exists() {
            let bytes = fs::read(&snapshot_path)
                .map_err(|e| format!("读取系统代理快照失败: {e}"))?;
            let snapshot: sysproxy::ProxySnapshot = serde_json::from_slice(&bytes)
                .map_err(|e| format!("系统代理快照损坏: {e}"))?;
            helper::restore_system_proxy(&state.resources_dir, &state.data_dir, &snapshot)?;
            let _ = fs::remove_file(&snapshot_path);
        } else {
            disable_system_proxies_fallback(&state.resources_dir, &state.data_dir)?;
        }
        let mut new_store = old_store;
        new_store.settings.system_proxy_enabled = false;
        save_new_store(app, state, &new_store)?;
        engine::bootstrap_now(app)
    }
}

pub(crate) fn disable_system_proxies_fallback(
    resources_dir: &Path,
    data_dir: &Path,
) -> Result<(), String> {
    let services = sysproxy::list_physical_services()?;
    helper::disable_system_proxy(resources_dir, data_dir, &services)
}

fn recover_after_failed_switch(
    app: &AppHandle,
    state: &AppState,
    old_store: &AppStore,
    old_snapshot: &crate::model::CoreSnapshot,
) -> Result<(), String> {
    storage::save_store(&state.data_dir, old_store)?;
    *state.store.lock().unwrap() = old_store.clone();
    let api_alive = engine::api_healthy(&old_store.settings).is_some();
    if old_snapshot.status == "running" && api_alive {
        {
            let mut core = state.core.lock().unwrap();
            core.snapshot = old_snapshot.clone();
        }
        engine::emit_state(app);
        return Ok(());
    }
    engine::start_core_locked(app, state).map(|_| ())
}

fn set_tun_enabled_blocking(
    app: &AppHandle,
    state: &AppState,
    enabled: bool,
) -> Result<Bootstrap, String> {
    let old_store = state.store.lock().unwrap().clone();
    let old_snapshot = state.core.lock().unwrap().snapshot.clone();
    if old_store.settings.tun_enabled == enabled {
        return engine::bootstrap_now(app);
    }
    if enabled {
        if old_store.settings.system_proxy_enabled {
            return Err("系统代理已开启，请先关闭系统代理，再开启 TUN 模式".into());
        }
        if !old_store.subscriptions.iter().any(|sub| sub.enabled) {
            return Err("请先添加并启用至少一条订阅".into());
        }
    }
    let mut new_store = old_store.clone();
    new_store.settings.tun_enabled = enabled;
    new_store.settings.validate()?;
    save_new_store(app, state, &new_store)?;
    match engine::start_core_locked(app, state) {
        Ok(_) => engine::bootstrap_now(app),
        Err(error) => match recover_after_failed_switch(app, state, &old_store, &old_snapshot) {
            Ok(()) => Err(error),
            Err(recovery) => Err(format!("{error}\n恢复原状态也失败：{recovery}")),
        },
    }
}

fn restart_core_blocking(app: &AppHandle, state: &AppState) -> Result<Bootstrap, String> {
    engine::start_core_locked(app, state)?;
    engine::bootstrap_now(app)
}

fn update_geo_blocking(_app: &AppHandle, state: &AppState) -> Result<(), String> {
    let settings = state.store.lock().unwrap().settings.clone();
    if state.core.lock().unwrap().snapshot.status != "running" {
        return Err("代理内核尚未就绪".into());
    }
    engine::clash_request(&settings, Method::POST, "/configs/geo", None, 120)?;
    Ok(())
}

fn export_backup_blocking(state: &AppState, path: String) -> Result<(), String> {
    let store = state.store.lock().unwrap().clone();
    let backup = BackupFile {
        app: "MP".into(),
        version: 1,
        store,
    };
    let bytes = serde_json::to_vec_pretty(&backup)
        .map_err(|e| format!("序列化备份失败: {e}"))?;
    storage::write_secure_export(Path::new(&path), &bytes)
}

fn read_backup(path: &str) -> Result<AppStore, String> {
    let path_ref = Path::new(path);
    let metadata = fs::metadata(path_ref).map_err(|e| format!("无法读取备份文件: {e}"))?;
    if !metadata.is_file() {
        return Err("备份路径不是文件".into());
    }
    if metadata.len() > 5 * 1024 * 1024 {
        return Err("备份文件过大，已拒绝导入".into());
    }
    let bytes = fs::read(path_ref).map_err(|e| format!("无法读取备份文件: {e}"))?;
    let backup: BackupFile =
        serde_json::from_slice(&bytes).map_err(|_| "备份文件格式无效".to_string())?;
    if !matches!(backup.app.as_str(), "MP" | "MyProxy") || backup.version != 1 {
        return Err("这不是可识别的 MP 备份文件".into());
    }
    let mut store = backup.store;
    if store.subscriptions.len() > 100 {
        return Err("备份包含超过 100 条订阅".into());
    }
    store.version = STORE_VERSION;
    store.settings.system_proxy_enabled = false;
    store.settings.tun_enabled = false;
    if store.settings.controller_secret.trim().is_empty() {
        store.settings.controller_secret = random_hex(24);
    }
    normalize_settings_lists(&mut store.settings);
    store.settings.custom_rules = normalize_custom_rules(&store.settings.custom_rules)?;
    store.settings.validate()?;
    let mut seen_ids = std::collections::HashSet::new();
    for sub in store.subscriptions.iter_mut() {
        sub.name = validate_name(&sub.name)?;
        engine::sanitized_url(&sub.url)?;
        sub.url = sub.url.trim().to_string();
        let valid_id = sub.id.starts_with("sub_")
            && sub.id.len() <= 48
            && sub.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !valid_id || !seen_ids.insert(sub.id.clone()) {
            let mut fresh = new_subscription_id();
            for _ in 0..16 {
                if !seen_ids.contains(&fresh) {
                    break;
                }
                fresh = new_subscription_id();
            }
            sub.id = fresh.clone();
            seen_ids.insert(fresh);
        }
        if sub.created_at == 0 {
            sub.created_at = now_unix();
        }
        sub.validate()?;
    }
    Ok(store)
}

fn import_backup_blocking(
    app: &AppHandle,
    state: &AppState,
    path: String,
) -> Result<Bootstrap, String> {
    let old_store = state.store.lock().unwrap().clone();
    if old_store.settings.system_proxy_enabled || old_store.settings.tun_enabled {
        return Err("导入配置前请先断开连接".into());
    }
    let new_store = read_backup(&path)?;
    commit_restart(app, state, &old_store, &new_store)
}

fn reset_app_blocking(app: &AppHandle, state: &AppState) -> Result<Bootstrap, String> {
    let old_store = state.store.lock().unwrap().clone();
    if old_store.settings.system_proxy_enabled || old_store.settings.tun_enabled {
        return Err("请先断开连接，再重置应用".into());
    }
    engine::stop_core_locked(app, state)?;
    let _ = helper::clear_runtime(&state.resources_dir, &state.data_dir);
    let data_dir = &state.data_dir;
    for name in [
        "store.json",
        "config.yaml",
        "core.log",
        "root.log",
        "core.pid",
        "system_proxy_snapshot.json",
    ] {
        let _ = fs::remove_file(data_dir.join(name));
    }
    let _ = fs::remove_file(engine::core_dir(state).join("cache.db"));
    if let Ok(entries) = fs::read_dir(engine::core_dir(state).join("proxies")) {
        for entry in entries.flatten() {
            let _ = fs::remove_file(entry.path());
        }
    }
    let mut fresh = AppStore::default();
    fresh.settings.controller_secret = random_hex(24);
    save_new_store(app, state, &fresh)?;
    engine::start_core_locked(app, state)?;
    engine::bootstrap_now(app)
}

#[tauri::command]
pub fn get_bootstrap(app: AppHandle) -> Result<Bootstrap, String> {
    engine::bootstrap_now(&app)
}

#[tauri::command]
pub fn get_clash_bridge_port(app: AppHandle) -> u16 {
    app.state::<AppState>().bridge.port()
}

#[tauri::command]
pub fn get_core_logs(app: AppHandle) -> Result<Vec<String>, String> {
    let state = app.state::<AppState>();
    if state.core.lock().unwrap().snapshot.privileged {
        return helper::tun_logs(&state.resources_dir, &state.data_dir, 400);
    }
    if let Ok(content) = fs::read_to_string(engine::core_log_path(&state)) {
        let lines: Vec<String> = content
            .lines()
            .rev()
            .take(400)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .map(str::to_string)
            .collect();
        if !lines.is_empty() {
            return Ok(lines);
        }
    }
    Ok(Vec::new())
}

#[tauri::command]
pub async fn preview_subscription(
    app: AppHandle,
    url: String,
) -> Result<SubscriptionPreview, String> {
    with_blocking(app, move |_app, _state| {
        engine::preview_subscription(&url)
    })
    .await
}

#[tauri::command]
pub async fn add_subscription(
    app: AppHandle,
    name: String,
    url: String,
    update_interval_min: Option<u32>,
) -> Result<Bootstrap, String> {
    with_proc(app, move |app, state| {
        add_subscription_blocking(app, state, name, url, update_interval_min)
    })
    .await
}

#[tauri::command]
pub async fn update_subscription(
    app: AppHandle,
    id: String,
    name: String,
    url: String,
    auto_update: bool,
    update_interval_min: Option<u32>,
) -> Result<Bootstrap, String> {
    with_proc(app, move |app, state| {
        update_subscription_blocking(
            app,
            state,
            id,
            name,
            url,
            auto_update,
            update_interval_min,
        )
    })
    .await
}

#[tauri::command]
pub async fn set_subscription_enabled(
    app: AppHandle,
    id: String,
    enabled: bool,
) -> Result<Bootstrap, String> {
    with_proc(app, move |app, state| {
        set_subscription_enabled_blocking(app, state, id, enabled)
    })
    .await
}

#[tauri::command]
pub async fn set_subscription_auto_update(
    app: AppHandle,
    id: String,
    auto_update: bool,
) -> Result<Bootstrap, String> {
    with_proc(app, move |app, state| {
        set_subscription_auto_update_blocking(app, state, id, auto_update)
    })
    .await
}

#[tauri::command]
pub async fn delete_subscription(app: AppHandle, id: String) -> Result<Bootstrap, String> {
    with_proc(app, move |app, state| {
        delete_subscription_blocking(app, state, id)
    })
    .await
}

#[tauri::command]
pub async fn refresh_subscription(app: AppHandle, id: String) -> Result<Bootstrap, String> {
    with_proc(app, move |app, state| {
        refresh_subscription_blocking(app, state, id)
    })
    .await
}

#[tauri::command]
pub async fn sync_subscriptions(app: AppHandle) -> Result<Bootstrap, String> {
    with_proc(app, move |app, state| {
        engine::sync_subscription_metadata(app, state)
    })
    .await
}

#[tauri::command]
pub async fn update_settings(
    app: AppHandle,
    settings: AppSettings,
) -> Result<Bootstrap, String> {
    with_proc(app, move |app, state| {
        update_settings_blocking(app, state, settings)
    })
    .await
}

#[tauri::command]
pub async fn set_mode(app: AppHandle, mode: String) -> Result<Bootstrap, String> {
    with_proc(app, move |app, state| set_mode_blocking(app, state, mode)).await
}

#[tauri::command]
pub async fn save_rules(app: AppHandle, rules: Vec<String>) -> Result<Bootstrap, String> {
    with_proc(app, move |app, state| {
        save_rules_blocking(app, state, rules)
    })
    .await
}

#[tauri::command]
pub async fn set_system_proxy(app: AppHandle, enabled: bool) -> Result<Bootstrap, String> {
    with_proc(app, move |app, state| {
        set_system_proxy_blocking(app, state, enabled)
    })
    .await
}

#[tauri::command]
pub async fn set_tun_enabled(app: AppHandle, enabled: bool) -> Result<Bootstrap, String> {
    with_proc(app, move |app, state| {
        set_tun_enabled_blocking(app, state, enabled)
    })
    .await
}

#[tauri::command]
pub async fn restart_core(app: AppHandle) -> Result<Bootstrap, String> {
    with_proc(app, move |app, state| restart_core_blocking(app, state)).await
}

#[tauri::command]
pub async fn update_geo(app: AppHandle) -> Result<(), String> {
    with_blocking(app, move |app, state| update_geo_blocking(app, state)).await
}

#[tauri::command]
pub async fn export_backup(app: AppHandle, path: String) -> Result<(), String> {
    with_blocking(app, move |_app, state| export_backup_blocking(state, path)).await
}

#[tauri::command]
pub async fn import_backup(app: AppHandle, path: String) -> Result<Bootstrap, String> {
    with_proc(app, move |app, state| {
        import_backup_blocking(app, state, path)
    })
    .await
}

#[tauri::command]
pub async fn reset_app(app: AppHandle) -> Result<Bootstrap, String> {
    with_proc(app, move |app, state| reset_app_blocking(app, state)).await
}

#[tauri::command]
pub async fn open_data_dir(app: AppHandle) -> Result<(), String> {
    with_blocking(app, move |_app, state| {
        #[cfg(target_os = "windows")]
        let mut command = {
            let mut command = Command::new("explorer.exe");
            command.arg(&state.data_dir);
            command
        };
        #[cfg(target_os = "macos")]
        let mut command = {
            let mut command = Command::new("open");
            command.arg(&state.data_dir);
            command
        };
        #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
        let mut command = {
            let mut command = Command::new("xdg-open");
            command.arg(&state.data_dir);
            command
        };
        command
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("无法打开数据目录: {e}"))
    })
    .await
}

pub fn tray_toggle_system_proxy(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        let Ok(_guard) = state.proc_lock.lock() else { return };
        let enabled = !state.store.lock().unwrap().settings.system_proxy_enabled;
        if let Err(error) = set_system_proxy_blocking(&app, &state, enabled) {
            let _ = app.emit("action-error", error);
        }
    });
}

pub fn tray_toggle_tun(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        let Ok(_guard) = state.proc_lock.lock() else { return };
        let enabled = !state.store.lock().unwrap().settings.tun_enabled;
        if let Err(error) = set_tun_enabled_blocking(&app, &state, enabled) {
            let _ = app.emit("action-error", error);
        }
    });
}

pub fn tray_set_mode(app: &AppHandle, mode: &str) {
    let app = app.clone();
    let mode = mode.to_string();
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        let Ok(_guard) = state.proc_lock.lock() else { return };
        if let Err(error) = set_mode_blocking(&app, &state, mode) {
            let _ = app.emit("action-error", error);
        }
    });
}
