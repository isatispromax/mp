mod bridge;
mod commands;
mod config;
mod engine;
pub mod helper;
mod model;
mod platform;
mod state;
mod storage;
mod sysproxy;
mod winproxy;
#[cfg(target_os = "windows")]
mod winhelper;

use crate::state::AppState;
use std::sync::atomic::Ordering;
use std::sync::TryLockError;
use std::time::{Duration, Instant};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent, Wry};

const TRAY_ID: &str = "main-tray";

fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn tray_menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let state = app.state::<AppState>();
    let (sys, tun) = {
        let store = state.store.lock().unwrap();
        (
            store.settings.system_proxy_enabled,
            store.settings.tun_enabled,
        )
    };
    let show = MenuItem::with_id(app, "tray-show", "显示主窗口", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let sys_item =
        tauri::menu::CheckMenuItem::with_id(app, "tray-sys", "系统代理", true, sys, None::<&str>)?;
    let tun_item =
        tauri::menu::CheckMenuItem::with_id(app, "tray-tun", "TUN 模式", true, tun, None::<&str>)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let rule = MenuItem::with_id(app, "tray-rule", "规则模式", true, None::<&str>)?;
    let global = MenuItem::with_id(app, "tray-global", "全局模式", true, None::<&str>)?;
    let direct = MenuItem::with_id(app, "tray-direct", "直连模式", true, None::<&str>)?;
    let mode = Submenu::with_items(app, "代理模式", true, &[&rule, &global, &direct])?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "tray-quit", "退出 MP", true, None::<&str>)?;
    Menu::with_items(
        app,
        &[
            &show,
            &sep1,
            &sys_item,
            &tun_item,
            &sep2,
            &mode,
            &sep3,
            &quit,
        ],
    )
}

pub(crate) fn sync_tray_menu(app: &AppHandle) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };
    if let Ok(menu) = tray_menu(app) {
        let _ = tray.set_menu(Some(menu));
    }
    let state = app.state::<AppState>();
    let (sys, tun, mode, status) = {
        let store = state.store.lock().unwrap();
        let status = state.core.lock().unwrap().snapshot.status.clone();
        (
            store.settings.system_proxy_enabled,
            store.settings.tun_enabled,
            store.settings.mode.clone(),
            status,
        )
    };
    let mode_label = match mode.as_str() {
        "global" => "全局",
        "direct" => "直连",
        _ => "规则",
    };
    let state_label = if tun {
        "TUN"
    } else if sys {
        "系统代理"
    } else if status == "running" {
        "待命"
    } else {
        "引擎未就绪"
    };
    let _ = tray.set_tooltip(Some(format!("MP · {mode_label} · {state_label}")));
}

fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let menu = tray_menu(app)?;
    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))?;
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("MP")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "tray-show" => show_main(app),
            "tray-sys" => commands::tray_toggle_system_proxy(app),
            "tray-tun" => commands::tray_toggle_tun(app),
            "tray-rule" => commands::tray_set_mode(app, "rule"),
            "tray-global" => commands::tray_set_mode(app, "global"),
            "tray-direct" => commands::tray_set_mode(app, "direct"),
            "tray-quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main(tray.app_handle());
            }
        });
    #[cfg(target_os = "macos")]
    {
        builder = builder.icon_templated(icon);
    }
    #[cfg(not(target_os = "macos"))]
    {
        builder = builder.icon(icon);
    }
    builder.build(app)?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn setup_app_menu(app: &mut tauri::App) -> tauri::Result<()> {
    let about = PredefinedMenuItem::about(app, Some("关于 MP"), None)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let preferences = MenuItem::with_id(
        app,
        "app-preferences",
        "设置…",
        true,
        Some("CmdOrCtrl+,"),
    )?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let hide = PredefinedMenuItem::hide(app, Some("隐藏 MP"))?;
    let hide_others = PredefinedMenuItem::hide_others(app, Some("隐藏其他"))?;
    let show_all = PredefinedMenuItem::show_all(app, Some("全部显示"))?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(
        app,
        "app-quit",
        "退出 MP",
        true,
        Some("CmdOrCtrl+Q"),
    )?;
    let app_menu = Submenu::with_items(
        app,
        "MP",
        true,
        &[
            &about,
            &sep1,
            &preferences,
            &sep2,
            &hide,
            &hide_others,
            &show_all,
            &sep3,
            &quit,
        ],
    )?;

    let undo = PredefinedMenuItem::undo(app, None)?;
    let redo = PredefinedMenuItem::redo(app, None)?;
    let edit_sep1 = PredefinedMenuItem::separator(app)?;
    let cut = PredefinedMenuItem::cut(app, None)?;
    let copy = PredefinedMenuItem::copy(app, None)?;
    let paste = PredefinedMenuItem::paste(app, None)?;
    let select_all = PredefinedMenuItem::select_all(app, None)?;
    let edit_menu = Submenu::with_items(
        app,
        "编辑",
        true,
        &[&undo, &redo, &edit_sep1, &cut, &copy, &paste, &select_all],
    )?;

    let minimize = PredefinedMenuItem::minimize(app, None)?;
    let maximize = PredefinedMenuItem::maximize(app, None)?;
    let window_sep = PredefinedMenuItem::separator(app)?;
    let close = PredefinedMenuItem::close_window(app, None)?;
    let window_menu = Submenu::with_items(
        app,
        "窗口",
        true,
        &[&minimize, &maximize, &window_sep, &close],
    )?;

    let menu = Menu::with_items(app, &[&app_menu, &edit_menu, &window_menu])?;
    app.set_menu(menu)?;
    app.on_menu_event(|app, event| match event.id().as_ref() {
        "app-preferences" => {
            show_main(app);
            let _ = app.emit("navigate", "settings");
        }
        "app-quit" => app.exit(0),
        _ => {}
    });
    Ok(())
}

fn startup_engine(app: AppHandle) {
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        let Ok(_guard) = state.proc_lock.lock() else {
            return;
        };
        let tun_enabled = state.store.lock().unwrap().settings.tun_enabled;
        if tun_enabled {
            if let Err(error) = engine::start_core_locked(&app, &state) {
                {
                    let mut store = state.store.lock().unwrap();
                    store.settings.tun_enabled = false;
                    let _ = storage::save_store(&state.data_dir, &store);
                }
                engine::emit_state(&app);
                let _ = app.emit("action-error", format!("TUN 模式未能恢复：{error}"));
                let _ = engine::start_core_locked(&app, &state);
            }
        } else if let Err(error) = engine::start_core_locked(&app, &state) {
            eprintln!("MP: core start failed: {error}");
        }
    });
}

fn cleanup_for_exit(app: &AppHandle, lock_timeout: Duration) -> Result<(), String> {
    let state = app.state::<AppState>();
    let deadline = Instant::now() + lock_timeout;
    let _guard = loop {
        match state.proc_lock.try_lock() {
            Ok(guard) => break guard,
            Err(TryLockError::Poisoned(_)) => return Err("内部操作锁异常".to_string()),
            Err(TryLockError::WouldBlock) => {
                if Instant::now() >= deadline {
                    return Err("有后台操作正在进行，请稍候再退出。".into());
                }
                std::thread::sleep(Duration::from_millis(40));
            }
        }
    };
    let mut errors: Vec<String> = Vec::new();

    let sys_on = state.store.lock().unwrap().settings.system_proxy_enabled;
    if sys_on {
        let path = engine::proxy_snapshot_path(&state);
        let result = if path.exists() {
            std::fs::read(&path)
                .map_err(|e| format!("读取系统代理快照失败: {e}"))
                .and_then(|bytes| {
                    serde_json::from_slice::<sysproxy::ProxySnapshot>(&bytes)
                        .map_err(|e| format!("系统代理快照损坏: {e}"))
                })
                .and_then(|snapshot| {
                    helper::restore_system_proxy(&state.resources_dir, &state.data_dir, &snapshot)
                })
        } else {
            commands::disable_system_proxies_fallback(&state.resources_dir, &state.data_dir)
        };
        match result {
            Ok(()) => {
                let _ = std::fs::remove_file(&path);
                let mut store = state.store.lock().unwrap();
                store.settings.system_proxy_enabled = false;
                let _ = storage::save_store(&state.data_dir, &store);
            }
            Err(error) => errors.push(error),
        }
    }

    let tun_on = state.store.lock().unwrap().settings.tun_enabled;
    let core_active = {
        let core = state.core.lock().unwrap();
        core.child.is_some()
            || core.snapshot.privileged
            || matches!(core.snapshot.status.as_str(), "running" | "starting")
    };
    if core_active {
        match engine::stop_core_locked(app, &state) {
            Ok(()) => {
                if tun_on {
                    let mut store = state.store.lock().unwrap();
                    store.settings.tun_enabled = false;
                    let _ = storage::save_store(&state.data_dir, &store);
                }
            }
            Err(error) => errors.push(error),
        }
    } else if tun_on {
        let mut store = state.store.lock().unwrap();
        store.settings.tun_enabled = false;
        let _ = storage::save_store(&state.data_dir, &store);
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

#[cfg(unix)]
fn install_signal_cleanup(app: AppHandle) {
    use signal_hook::consts::signal::{SIGHUP, SIGINT, SIGTERM};
    use signal_hook::iterator::Signals;

    match Signals::new([SIGHUP, SIGINT, SIGTERM]) {
        Ok(mut signals) => {
            std::thread::spawn(move || {
                if signals.forever().next().is_none() {
                    return;
                }
                let state = app.state::<AppState>();
                if !state.exiting.swap(true, Ordering::SeqCst) {
                    if let Err(error) = cleanup_for_exit(&app, Duration::from_millis(800)) {
                        eprintln!("MP: cleanup on termination signal failed: {error}");
                    }
                }
                std::process::exit(0);
            });
        }
        Err(error) => eprintln!("MP: failed to install signal handlers: {error}"),
    }
}

pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main(app);
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--hidden"]),
        ))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            commands::get_bootstrap,
            commands::get_clash_bridge_port,
            commands::get_core_logs,
            commands::preview_subscription,
            commands::add_subscription,
            commands::update_subscription,
            commands::set_subscription_enabled,
            commands::set_subscription_auto_update,
            commands::delete_subscription,
            commands::refresh_subscription,
            commands::sync_subscriptions,
            commands::update_settings,
            commands::set_mode,
            commands::save_rules,
            commands::set_system_proxy,
            commands::set_tun_enabled,
            commands::restart_core,
            commands::update_geo,
            commands::export_backup,
            commands::import_backup,
            commands::reset_app,
            commands::open_data_dir,
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            let state = AppState::new(&handle).map_err(Box::<dyn std::error::Error>::from)?;
            let launch_minimized = state.store.lock().unwrap().settings.launch_minimized;
            app.manage(state);
            #[cfg(target_os = "macos")]
            setup_app_menu(app)?;
            setup_tray(&handle)?;
            let hidden_arg = std::env::args().any(|arg| arg == "--hidden");
            if !(hidden_arg && launch_minimized) {
                show_main(&handle);
            }
            startup_engine(handle.clone());
            #[cfg(unix)]
            install_signal_cleanup(handle);
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() != "main" {
                    return;
                }
                let app = window.app_handle();
                let state = app.state::<AppState>();
                let close_to_tray = state.store.lock().unwrap().settings.close_to_tray;
                api.prevent_close();
                if close_to_tray {
                    let _ = window.hide();
                } else {
                    let _ = window.app_handle().exit(0);
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building MP");

    app.run(|app_handle, event| match event {
        RunEvent::ExitRequested { api, .. } => {
            let state = app_handle.state::<AppState>();
            if state.exiting.load(Ordering::SeqCst) {
                return;
            }
            state.exiting.store(true, Ordering::SeqCst);
            match cleanup_for_exit(app_handle, Duration::from_millis(1500)) {
                Ok(()) => {}
                Err(error) => {
                    state.exiting.store(false, Ordering::SeqCst);
                    api.prevent_exit();
                    show_main(app_handle);
                    let _ = app_handle.emit("exit-blocked", error);
                }
            }
        }
        RunEvent::Exit => {
            let state = app_handle.state::<AppState>();
            if !state.exiting.load(Ordering::SeqCst) {
                state.exiting.store(true, Ordering::SeqCst);
                let _ = cleanup_for_exit(app_handle, Duration::from_millis(300));
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen {
            has_visible_windows,
            ..
        } => {
            if !has_visible_windows {
                show_main(app_handle);
            }
        }
        _ => {}
    });
}
