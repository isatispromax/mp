use crate::bridge;
use crate::config::{build_config, now_unix};
use crate::helper;
use crate::model::{
    AppSettings, Bootstrap, CoreSnapshot, SubscriptionPreview,
};
use crate::state::AppState;
use crate::storage;
use reqwest::blocking::Client;
use reqwest::Method;
use serde_json::{json, Value};
use std::fs;
use std::io::Read;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
#[cfg(unix)]
use std::os::unix::process::CommandExt;
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

const SUBSCRIPTION_UA: &str = "clash.meta mihomo/1.19.36";
#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn core_file_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "mihomo.exe"
    } else {
        "mihomo"
    }
}

pub fn bin_path(state: &AppState) -> PathBuf {
    state.data_dir.join("bin").join(core_file_name())
}

pub fn core_dir(state: &AppState) -> PathBuf {
    state.data_dir.join("core")
}

pub fn config_path(state: &AppState) -> PathBuf {
    state.data_dir.join("config.yaml")
}

pub fn core_log_path(state: &AppState) -> PathBuf {
    state.data_dir.join("core.log")
}

pub fn pid_path(state: &AppState) -> PathBuf {
    state.data_dir.join("core.pid")
}

pub fn proxy_snapshot_path(state: &AppState) -> PathBuf {
    state.data_dir.join("system_proxy_snapshot.json")
}

#[cfg(unix)]
pub fn user_wrapper_path(state: &AppState) -> PathBuf {
    state.data_dir.join("bin").join("run-core-user.sh")
}

#[cfg(unix)]
fn sh_quote(input: &str) -> String {
    format!("'{}'", input.replace('\'', "'\\''"))
}

pub fn ensure_runtime_assets(state: &AppState) -> Result<(), String> {
    let bin_dir = state.data_dir.join("bin");
    let core = core_dir(state);
    storage::ensure_private_dir(&bin_dir)?;
    storage::ensure_private_dir(&core)?;
    storage::ensure_private_dir(&core.join("proxies"))?;

    let src_bin = state.resources_dir.join("bin").join(core_file_name());
    if !src_bin.exists() {
        return Err(format!("找不到内置内核文件：{}", src_bin.display()));
    }
    let dst_bin = bin_path(state);
    let needs_copy = match (fs::metadata(&src_bin), fs::metadata(&dst_bin)) {
        (Ok(src), Ok(dst)) => src.len() != dst.len(),
        (Ok(_), Err(_)) => true,
        (Err(e), _) => return Err(format!("无法读取内置内核: {e}")),
    };
    if needs_copy {
        fs::copy(&src_bin, &dst_bin).map_err(|e| format!("复制内核失败: {e}"))?;
    }
    storage::set_mode(&dst_bin, 0o755)?;

    // Windows 的 mihomo 从可执行文件所在目录加载 wintun.dll；普通内核虽然
    // 不启用 TUN，也把驱动放在旁边，便于手动排查与内核自检。
    #[cfg(target_os = "windows")]
    {
        let src_wintun = state.resources_dir.join("bin").join("wintun.dll");
        let dst_wintun = bin_dir.join("wintun.dll");
        if src_wintun.exists() {
            let needs_copy = match (fs::metadata(&src_wintun), fs::metadata(&dst_wintun)) {
                (Ok(src), Ok(dst)) => src.len() != dst.len(),
                _ => true,
            };
            if needs_copy {
                fs::copy(&src_wintun, &dst_wintun)
                    .map_err(|e| format!("复制 Wintun 驱动失败: {e}"))?;
            }
        }
    }

    let src_geo = state.resources_dir.join("geo");
    for name in ["country.mmdb", "geoip.metadb", "geosite.dat"] {
        let src = src_geo.join(name);
        let dst = core.join(name);
        if !src.exists() {
            return Err(format!("缺少内置地理数据库：{name}"));
        }
        if !dst.exists() {
            fs::copy(&src, &dst).map_err(|e| format!("复制地理数据库 {name} 失败: {e}"))?;
        }
    }
    let geosite = core.join("GeoSite.dat");
    if !geosite.exists() {
        fs::copy(core.join("geosite.dat"), &geosite)
            .map_err(|e| format!("准备 GeoSite.dat 失败: {e}"))?;
    }
    Ok(())
}

fn validate_config_file(state: &AppState) -> Result<(), String> {
    let mut command = Command::new(bin_path(state));
    command
        .arg("-d")
        .arg(core_dir(state))
        .arg("-f")
        .arg(config_path(state))
        .arg("-t");
    #[cfg(target_os = "windows")]
    command.creation_flags(CREATE_NO_WINDOW);
    let output = command
        .output()
        .map_err(|e| format!("无法执行内部配置校验: {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Err(format!(
        "内核配置校验失败：{}",
        summarize_validation_failure(&text)
    ))
}

fn concise_log_line(line: &str) -> String {
    if let Some(start) = line.find("level=error") {
        let after_level = &line[start..];
        if let Some(msg_start) = after_level.find("msg=\"") {
            let rest = &after_level[msg_start + 5..];
            if let Some(end) = rest.rfind('"') {
                return rest[..end].trim().to_string();
            }
        }
    }
    line.trim().to_string()
}

fn summarize_validation_failure(text: &str) -> String {
    let normalized = text.replace('\r', "\n");
    let lines: Vec<&str> = normalized
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let mut useful: Vec<String> = lines
        .iter()
        .filter(|line| {
            line.contains("level=error")
                || line.contains("level=fatal")
                || line.contains("test failed")
                || line.to_ascii_lowercase().contains("error:")
        })
        .map(|line| concise_log_line(line))
        .collect();
    if useful.is_empty() {
        useful = lines.iter().rev().take(3).rev().map(|line| concise_log_line(line)).collect();
    }
    useful.dedup();
    let summary = useful.join("\n");
    summary.chars().take(900).collect()
}

fn api_client(timeout: Duration, no_proxy: bool) -> Result<Client, String> {
    let mut builder = Client::builder().timeout(timeout);
    if no_proxy {
        builder = builder.no_proxy();
    }
    builder
        .build()
        .map_err(|e| format!("无法初始化网络客户端: {e}"))
}

pub fn clash_request(
    settings: &AppSettings,
    method: Method,
    path: &str,
    body: Option<Value>,
    timeout_secs: u64,
) -> Result<Option<Value>, String> {
    let client = api_client(Duration::from_secs(timeout_secs), true)?;
    let url = format!(
        "http://127.0.0.1:{}{}",
        bridge::api_port(settings.controller_port),
        path
    );
    let mut request = client
        .request(method, &url)
        .bearer_auth(&settings.controller_secret);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().map_err(|e| {
        if e.is_timeout() {
            "内核控制接口请求超时".to_string()
        } else {
            "无法连接内核控制接口".to_string()
        }
    })?;
    let status = response.status();
    let bytes = response
        .bytes()
        .map_err(|_| "读取内核响应失败".to_string())?;
    if !status.is_success() {
        let detail = serde_json::from_slice::<Value>(&bytes)
            .ok()
            .and_then(|v| {
                v.get("message")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_else(|| {
                String::from_utf8_lossy(&bytes)
                    .chars()
                    .take(200)
                    .collect::<String>()
            });
        let suffix = if detail.trim().is_empty() {
            String::new()
        } else {
            format!("：{}", detail.trim())
        };
        return Err(format!("内核接口返回 {}{}", status.as_u16(), suffix));
    }
    if bytes.is_empty() {
        return Ok(None);
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|e| format!("解析内核响应失败: {e}"))
}

pub fn api_healthy(settings: &AppSettings) -> Option<String> {
    let client = api_client(Duration::from_millis(700), true).ok()?;
    let url = format!(
        "http://127.0.0.1:{}/version",
        bridge::api_port(settings.controller_port)
    );
    let response = client
        .get(url)
        .bearer_auth(&settings.controller_secret)
        .send()
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let value: Value = response.json().ok()?;
    Some(
        value
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string(),
    )
}

fn wait_for_api(
    app: &AppHandle,
    generation: u64,
    settings: &AppSettings,
    timeout: Duration,
) -> Result<String, String> {
    let client = api_client(Duration::from_millis(800), true)?;
    let url = format!(
        "http://127.0.0.1:{}/version",
        bridge::api_port(settings.controller_port)
    );
    let deadline = Instant::now() + timeout;
    loop {
        {
            let state = app.state::<AppState>();
            let core = state.core.lock().unwrap();
            if core.generation == generation && core.snapshot.status == "error" {
                return Err("内核进程提前退出".into());
            }
        }
        if let Ok(response) = client
            .get(&url)
            .bearer_auth(&settings.controller_secret)
            .send()
        {
            if response.status().is_success() {
                if let Ok(value) = response.json::<Value>() {
                    return Ok(value
                        .get("version")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown")
                        .to_string());
                }
            }
        }
        if Instant::now() >= deadline {
            return Err("等待内核控制接口超时".into());
        }
        thread::sleep(Duration::from_millis(150));
    }
}

fn read_log_tail(path: &Path, max_lines: usize) -> String {
    let Ok(content) = fs::read_to_string(path) else {
        return String::new();
    };
    let mut lines: Vec<&str> = content.lines().rev().take(max_lines).collect();
    lines.reverse();
    let joined = lines.join("\n");
    joined.chars().take(1800).collect()
}

fn read_pid_file(state: &AppState) -> Option<u32> {
    fs::read_to_string(pid_path(state))
        .ok()
        .and_then(|text| text.trim().parse::<u32>().ok())
}

fn process_alive(pid: u32) -> bool {
    crate::platform::process_alive(pid)
}

#[cfg(unix)]
fn write_user_wrapper(state: &AppState) -> Result<(), String> {
    let path = user_wrapper_path(state);
    let script = format!(
        "#!/bin/sh\n\
APP_PID={app_pid}\n\
CORE={core}\n\
DATA={data}\n\
CONF={conf}\n\
LOG={log}\n\
PIDFILE={pidfile}\n\
\"$CORE\" -d \"$DATA\" -f \"$CONF\" >>\"$LOG\" 2>&1 &\n\
CPID=$!\n\
printf '%s\\n' \"$CPID\" > \"$PIDFILE\"\n\
cleanup() {{\n\
  kill \"$CPID\" 2>/dev/null || true\n\
  wait \"$CPID\" 2>/dev/null || true\n\
  rm -f \"$PIDFILE\"\n\
  exit 0\n\
}}\n\
trap cleanup TERM INT HUP\n\
while kill -0 \"$APP_PID\" 2>/dev/null; do\n\
  if ! kill -0 \"$CPID\" 2>/dev/null; then\n\
    wait \"$CPID\" 2>/dev/null || true\n\
    rm -f \"$PIDFILE\"\n\
    exit 0\n\
  fi\n\
  sleep 1\n\
done\n\
cleanup\n",
        app_pid = std::process::id(),
        core = sh_quote(&bin_path(state).to_string_lossy()),
        data = sh_quote(&core_dir(state).to_string_lossy()),
        conf = sh_quote(&config_path(state).to_string_lossy()),
        log = sh_quote(&core_log_path(state).to_string_lossy()),
        pidfile = sh_quote(&pid_path(state).to_string_lossy()),
    );
    storage::write_private_file(&path, script.as_bytes())?;
    storage::set_mode(&path, 0o755)
}

#[cfg(unix)]
fn stop_child_group(child: &mut Child) {
    let pid = child.id() as i32;
    unsafe {
        libc::kill(-pid, libc::SIGTERM);
    }
    let mut exited = false;
    for _ in 0..40 {
        match child.try_wait() {
            Ok(Some(_)) => {
                exited = true;
                break;
            }
            Ok(None) => thread::sleep(Duration::from_millis(50)),
            Err(_) => break,
        }
    }
    if !exited {
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

#[cfg(target_os = "windows")]
fn stop_child_group(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn spawn_user_watchdog(app: AppHandle, generation: u64) {
    thread::spawn(move || loop {
        thread::sleep(Duration::from_millis(900));
        let state = app.state::<AppState>();
        let mut core = state.core.lock().unwrap();
        if core.generation != generation {
            return;
        }
        let Some(child) = core.child.as_mut() else {
            return;
        };
        match child.try_wait() {
            Ok(Some(status)) => {
                let suffix = status
                    .code()
                    .map(|code| format!("（退出码 {code}）"))
                    .unwrap_or_default();
                core.child = None;
                core.guard = None;
                core.snapshot = CoreSnapshot {
                    status: "error".into(),
                    version: None,
                    pid: None,
                    message: Some(format!("内核进程意外退出{suffix}")),
                    privileged: false,
                };
                drop(core);
                state.bridge.clear_upstream();
                emit_state(&app);
                return;
            }
            Ok(None) => {}
            Err(_) => return,
        }
    });
}

#[cfg(unix)]
fn spawn_user_core(
    app: &AppHandle,
    state: &AppState,
    generation: u64,
) -> Result<(), String> {
    write_user_wrapper(state)?;
    let mut command = Command::new("/bin/sh");
    command
        .arg(user_wrapper_path(state))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command.process_group(0);
    let child = command
        .spawn()
        .map_err(|e| format!("启动内核守护进程失败: {e}"))?;
    let wrapper_pid = child.id();
    {
        let mut core = state.core.lock().unwrap();
        core.child = Some(child);
        core.snapshot.pid = Some(wrapper_pid);
    }
    spawn_user_watchdog(app.clone(), generation);
    Ok(())
}

#[cfg(target_os = "windows")]
fn spawn_user_core(
    app: &AppHandle,
    state: &AppState,
    generation: u64,
) -> Result<(), String> {
    let log = fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(core_log_path(state))
        .map_err(|e| format!("无法写入内核日志: {e}"))?;
    let stderr_log = log
        .try_clone()
        .map_err(|e| format!("无法准备内核日志: {e}"))?;
    let mut command = Command::new(bin_path(state));
    command
        .arg("-d")
        .arg(core_dir(state))
        .arg("-f")
        .arg(config_path(state))
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(stderr_log))
        .creation_flags(CREATE_NO_WINDOW);
    let mut child = command
        .spawn()
        .map_err(|e| format!("启动内核失败: {e}"))?;
    let guard = match crate::platform::ProcessGuard::assign(&child) {
        Ok(guard) => guard,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
    };
    {
        let mut core = state.core.lock().unwrap();
        core.snapshot.pid = Some(child.id());
        core.child = Some(child);
        core.guard = Some(guard);
    }
    spawn_user_watchdog(app.clone(), generation);
    Ok(())
}

fn start_root_core(state: &AppState) -> Result<u32, String> {
    let store = state.store.lock().unwrap().clone();
    helper::start_tun(
        &state.resources_dir,
        &state.data_dir,
        std::process::id(),
        &store,
    )
    .map_err(|e| format!("以管理员权限启动 TUN 内核失败：{e}"))
}

fn stop_root_core(state: &AppState) -> Result<(), String> {
    helper::stop_tun(&state.resources_dir, &state.data_dir)
        .map_err(|e| format!("停止 TUN 内核失败：{e}"))
}

fn privileged_log_tail(state: &AppState, max_lines: usize) -> String {
    helper::tun_logs(&state.resources_dir, &state.data_dir, max_lines)
        .unwrap_or_default()
        .join("\n")
}

fn spawn_root_watchdog(app: AppHandle, generation: u64, settings: AppSettings) {
    thread::spawn(move || loop {
        thread::sleep(Duration::from_secs(4));
        let state = app.state::<AppState>();
        let (same_generation, status, pid) = {
            let core = state.core.lock().unwrap();
            (
                core.generation == generation,
                core.snapshot.status.clone(),
                core.snapshot.pid,
            )
        };
        if !same_generation || status != "running" {
            break;
        }
        let alive = match pid {
            Some(pid) => process_alive(pid) || api_healthy(&settings).is_some(),
            None => api_healthy(&settings).is_some(),
        };
        if alive {
            continue;
        }
        let changed = {
            let mut core = state.core.lock().unwrap();
            if core.generation == generation && core.snapshot.status == "running" {
                core.snapshot = CoreSnapshot {
                    status: "error".into(),
                    version: None,
                    pid: None,
                    message: Some("TUN 内核进程已退出".into()),
                    privileged: false,
                };
                true
            } else {
                false
            }
        };
        if changed {
            state.bridge.clear_upstream();
            emit_state(&app);
        }
        break;
    });
}

pub fn emit_state(app: &AppHandle) {
    if let Ok(bootstrap) = bootstrap_now(app) {
        let _ = app.emit("state-changed", bootstrap);
    }
    crate::sync_tray_menu(app);
}

pub fn bootstrap_now(app: &AppHandle) -> Result<Bootstrap, String> {
    let state = app.state::<AppState>();
    let store = state.store.lock().unwrap().clone();
    let core = state.core.lock().unwrap().snapshot.clone();
    Ok(Bootstrap {
        store,
        core,
        app_version: env!("CARGO_PKG_VERSION").into(),
        data_dir: state.data_dir.to_string_lossy().to_string(),
        platform: std::env::consts::OS.into(),
    })
}

fn port_available(port: u16, allow_lan: bool) -> bool {
    let address = if allow_lan {
        format!("0.0.0.0:{port}")
    } else {
        format!("127.0.0.1:{port}")
    };
    TcpListener::bind(address).is_ok()
}

fn wait_ports_free(settings: &AppSettings, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if port_available(settings.mixed_port, settings.allow_lan)
            && port_available(settings.controller_port, false)
        {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn record_start_error(app: &AppHandle, state: &AppState, message: &str) -> String {
    {
        let mut core = state.core.lock().unwrap();
        core.snapshot = CoreSnapshot {
            status: "error".into(),
            version: None,
            pid: None,
            message: Some(message.to_string()),
            privileged: false,
        };
    }
    emit_state(app);
    message.to_string()
}

fn cleanup_failed_start(state: &AppState, privileged: bool) {
    state.bridge.clear_upstream();
    thread::sleep(Duration::from_millis(30));
    let (child, guard) = {
        let mut core = state.core.lock().unwrap();
        (core.child.take(), core.guard.take())
    };
    if let Some(guard) = guard {
        guard.terminate();
    }
    if let Some(mut child) = child {
        stop_child_group(&mut child);
    }
    if privileged {
        let _ = stop_root_core(state);
    }
    let _ = fs::remove_file(pid_path(state));
}

pub fn stop_core_locked(app: &AppHandle, state: &AppState) -> Result<(), String> {
    let (has_child, privileged, status) = {
        let core = state.core.lock().unwrap();
        (
            core.child.is_some(),
            core.snapshot.privileged,
            core.snapshot.status.clone(),
        )
    };
    let active = has_child || privileged || matches!(status.as_str(), "running" | "starting");
    if !active {
        state.bridge.clear_upstream();
        thread::sleep(Duration::from_millis(30));
        // The in-memory snapshot can be reset while a privileged core is
        // still alive (for example after a failed start). Make sure no
        // orphaned TUN core keeps holding the controller port.
        let _ = helper::stop_tun(&state.resources_dir, &state.data_dir);
        if status != "stopped" {
            {
                let mut core = state.core.lock().unwrap();
                core.snapshot = CoreSnapshot::default();
            }
            emit_state(app);
        }
        return Ok(());
    }

    {
        let mut core = state.core.lock().unwrap();
        core.generation = core.generation.wrapping_add(1);
        core.snapshot.status = "stopping".into();
        core.snapshot.pid = None;
        core.snapshot.message = None;
    }
    emit_state(app);

    state.bridge.clear_upstream();
    thread::sleep(Duration::from_millis(30));

    let (child, guard) = {
        let mut core = state.core.lock().unwrap();
        (core.child.take(), core.guard.take())
    };
    if let Some(guard) = guard {
        guard.terminate();
    }
    if let Some(mut child) = child {
        stop_child_group(&mut child);
    }

    if privileged {
        if let Err(error) = stop_root_core(state) {
            {
                let mut core = state.core.lock().unwrap();
                core.snapshot.status = "error".into();
                core.snapshot.privileged = true;
                core.snapshot.message = Some(error.clone());
            }
            emit_state(app);
            return Err(error);
        }
    }

    let _ = fs::remove_file(pid_path(state));
    {
        let mut core = state.core.lock().unwrap();
        core.child = None;
        core.snapshot = CoreSnapshot::default();
    }
    emit_state(app);
    Ok(())
}

pub fn start_core_locked(app: &AppHandle, state: &AppState) -> Result<CoreSnapshot, String> {
    stop_core_locked(app, state)?;
    ensure_runtime_assets(state)?;
    let store = state.store.lock().unwrap().clone();
    let yaml = build_config(&store)?;
    storage::write_private_file(&config_path(state), yaml.as_bytes())?;
    if let Err(error) = validate_config_file(state) {
        return Err(record_start_error(app, state, &error));
    }
    if !wait_ports_free(&store.settings, Duration::from_secs(3)) {
        {
            let mut core = state.core.lock().unwrap();
            core.snapshot = CoreSnapshot {
                status: "starting".into(),
                version: None,
                pid: None,
                message: Some("正在等待旧内核释放端口，随后会自动继续启动".into()),
                privileged: store.settings.tun_enabled,
            };
        }
        emit_state(app);
    }
    if !wait_ports_free(&store.settings, Duration::from_secs(32)) {
        let message = if !port_available(store.settings.mixed_port, store.settings.allow_lan) {
            format!(
                "混合端口 {} 已被占用，请关闭占用程序或在设置中更换端口",
                store.settings.mixed_port
            )
        } else {
            format!(
                "控制端口 {} 已被占用，请关闭占用程序或在设置中更换端口",
                store.settings.controller_port
            )
        };
        return Err(record_start_error(app, state, &message));
    }

    storage::write_private_file(&core_log_path(state), b"")?;
    let _ = fs::remove_file(pid_path(state));
    let generation = {
        let mut core = state.core.lock().unwrap();
        core.generation = core.generation.wrapping_add(1);
        core.generation
    };
    let privileged = store.settings.tun_enabled;
    {
        let mut core = state.core.lock().unwrap();
        core.snapshot = CoreSnapshot {
            status: "starting".into(),
            version: None,
            pid: None,
            message: None,
            privileged,
        };
    }
    emit_state(app);

    state.bridge.set_upstream(store.settings.controller_port);
    let privileged_pid = if privileged {
        match start_root_core(state) {
            Ok(pid) => Some(pid),
            Err(error) => {
                state.bridge.clear_upstream();
                let message = format!("无法启动代理内核：{error}");
                return Err(record_start_error(app, state, &message));
            }
        }
    } else {
        if let Err(error) = spawn_user_core(app, state, generation) {
            state.bridge.clear_upstream();
            let message = format!("无法启动代理内核：{error}");
            return Err(record_start_error(app, state, &message));
        }
        None
    };

    let version = match wait_for_api(
        app,
        generation,
        &store.settings,
        if privileged {
            Duration::from_secs(20)
        } else {
            Duration::from_secs(12)
        },
    ) {
        Ok(version) => version,
        Err(error) => {
            let tail = if privileged {
                privileged_log_tail(state, 12)
            } else {
                read_log_tail(&core_log_path(state), 12)
            };
            cleanup_failed_start(state, privileged);
            let mut message = format!("内核启动失败：{error}");
            if !tail.is_empty() {
                message.push('\n');
                message.push_str(&tail);
            }
            return Err(record_start_error(app, state, &message));
        }
    };

    let pid = privileged_pid
        .or_else(|| read_pid_file(state))
        .or_else(|| state.core.lock().unwrap().snapshot.pid);
    let snapshot = CoreSnapshot {
        status: "running".into(),
        version: Some(version),
        pid,
        message: None,
        privileged,
    };
    {
        let mut core = state.core.lock().unwrap();
        if core.generation != generation {
            return Err("启动过程被新的操作取代".into());
        }
        core.snapshot = snapshot.clone();
    }
    emit_state(app);

    if store.settings.mode == "global" {
        let _ = clash_request(
            &store.settings,
            Method::PUT,
            "/proxies/GLOBAL",
            Some(json!({"name": "Proxy"})),
            5,
        );
    }
    if privileged {
        spawn_root_watchdog(app.clone(), generation, store.settings.clone());
    }
    Ok(snapshot)
}

pub fn apply_mode(settings: &AppSettings, mode: &str) -> Result<(), String> {
    clash_request(
        settings,
        Method::PATCH,
        "/configs",
        Some(json!({"mode": mode})),
        8,
    )?;
    if mode == "global" {
        clash_request(
            settings,
            Method::PUT,
            "/proxies/GLOBAL",
            Some(json!({"name": "Proxy"})),
            5,
        )?;
    }
    Ok(())
}

pub fn sync_subscription_metadata(
    app: &AppHandle,
    state: &AppState,
) -> Result<Bootstrap, String> {
    let (snapshot, settings) = {
        let core = state.core.lock().unwrap();
        (core.snapshot.clone(), state.store.lock().unwrap().settings.clone())
    };
    if snapshot.status != "running" {
        return bootstrap_now(app);
    }
    let providers = match clash_request(&settings, Method::GET, "/providers/proxies", None, 20) {
        Ok(Some(value)) => value,
        Ok(None) => return bootstrap_now(app),
        Err(error) => return Err(error),
    };
    let Some(provider_map) = providers.get("providers").and_then(Value::as_object) else {
        return bootstrap_now(app);
    };
    let mut changed = false;
    {
        let mut store = state.store.lock().unwrap();
        for sub in store.subscriptions.iter_mut() {
            let Some(provider) = provider_map.get(&sub.id) else {
                continue;
            };
            if let Some(count) = provider.get("proxies").and_then(Value::as_array) {
                if sub.node_count != Some(count.len()) {
                    sub.node_count = Some(count.len());
                    changed = true;
                }
            }
            if let Some(updated) = provider
                .get("updatedAt")
                .and_then(Value::as_str)
                .and_then(parse_provider_timestamp)
            {
                if sub.updated_at != Some(updated) {
                    sub.updated_at = Some(updated);
                    changed = true;
                }
            }
            if let Some(info) = provider.get("subscriptionInfo").and_then(Value::as_object) {
                let upload = info_value(info, "Upload");
                let download = info_value(info, "Download");
                let total = info_value(info, "Total");
                let expire = info_value(info, "Expire").filter(|value| *value > 0);
                if sub.upload != upload || sub.download != download || sub.total != total {
                    sub.upload = upload;
                    sub.download = download;
                    sub.total = total;
                    changed = true;
                }
                if let Some(expire) = expire {
                    if sub.expires_at != Some(expire) {
                        sub.expires_at = Some(expire);
                        changed = true;
                    }
                }
            }
        }
        if changed {
            storage::save_store(&state.data_dir, &store)?;
        }
    }
    if changed {
        emit_state(app);
    }
    bootstrap_now(app)
}

fn parse_provider_timestamp(raw: &str) -> Option<u64> {
    chrono::DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|time| time.timestamp())
        .filter(|timestamp| *timestamp > 0)
        .map(|timestamp| timestamp as u64)
}

fn info_value(map: &serde_json::Map<String, Value>, key: &str) -> Option<u64> {
    let value = map.get(key).or_else(|| {
        let lower = key.to_ascii_lowercase();
        map.get(&lower)
    })?;
    value
        .as_u64()
        .or_else(|| value.as_i64().filter(|n| *n >= 0).map(|n| n as u64))
        .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
}

pub fn sanitized_url(url: &str) -> Result<url::Url, String> {
    let parsed = url::Url::parse(url.trim()).map_err(|_| "订阅链接格式无效".to_string())?;
    if parsed.scheme() != "https" && parsed.scheme() != "http" {
        return Err("订阅链接必须以 https:// 或 http:// 开头".into());
    }
    if parsed.host_str().is_none() {
        return Err("订阅链接缺少主机名".into());
    }
    if parsed.username() != "" || parsed.password().is_some() {
        return Err("订阅链接不能内嵌用户名或密码".into());
    }
    if url.len() > 8192 {
        return Err("订阅链接过长".into());
    }
    Ok(parsed)
}

fn fetch_error_message(error: reqwest::Error) -> String {
    if error.is_timeout() {
        "下载订阅超时，请检查网络或订阅地址".into()
    } else if error.is_connect() {
        "无法连接订阅服务器，请检查网络或订阅地址".into()
    } else {
        "下载订阅失败，请检查订阅地址".into()
    }
}

fn parse_subscription_userinfo(header: &str) -> SubscriptionPreview {
    let mut preview = SubscriptionPreview {
        updated_at: now_unix(),
        ..Default::default()
    };
    for field in header.replace(' ', "").split(';') {
        let Some((key, value)) = field.split_once('=') else {
            continue;
        };
        let value = value
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(|v| v as u64);
        match key.to_ascii_lowercase().as_str() {
            "upload" => preview.upload = value,
            "download" => preview.download = value,
            "total" => preview.total = value,
            "expire" => preview.expires_at = value.filter(|v| *v > 0),
            _ => {}
        }
    }
    preview
}

pub fn preview_subscription(url: &str) -> Result<SubscriptionPreview, String> {
    sanitized_url(url)?;
    let client = api_client(Duration::from_secs(15), true)?;
    let mut response = client
        .get(url.trim())
        .header(reqwest::header::USER_AGENT, SUBSCRIPTION_UA)
        .send()
        .map_err(fetch_error_message)?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("订阅地址返回 HTTP {}", status.as_u16()));
    }
    let header = response
        .headers()
        .get("subscription-userinfo")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();
    let mut sample = [0u8; 256];
    let count = response
        .read(&mut sample)
        .map_err(|_| "读取订阅内容失败".to_string())?;
    if count == 0 {
        return Err("订阅内容为空".into());
    }
    let prefix = String::from_utf8_lossy(&sample[..count]).to_ascii_lowercase();
    if prefix.trim_start().starts_with("<!doctype html") || prefix.trim_start().starts_with("<html") {
        return Err("订阅地址返回了网页，而不是订阅内容".into());
    }
    Ok(parse_subscription_userinfo(&header))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_subscription_userinfo() {
        let preview = parse_subscription_userinfo(
            "upload=1024; download=2048; total=10737418240; expire=1924992000",
        );
        assert_eq!(preview.upload, Some(1024));
        assert_eq!(preview.download, Some(2048));
        assert_eq!(preview.total, Some(10 * 1024 * 1024 * 1024));
        assert_eq!(preview.expires_at, Some(1924992000));
        assert!(preview.updated_at > 0);
    }

    #[test]
    fn validates_subscription_urls() {
        assert!(sanitized_url("https://example.com/sub?token=abc").is_ok());
        assert!(sanitized_url("file:///etc/passwd").is_err());
        assert!(sanitized_url("https://user:pass@example.com/sub").is_err());
        assert!(sanitized_url("not a url").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn shell_quoting_is_safe() {
        assert_eq!(sh_quote("plain"), "'plain'");
        assert_eq!(sh_quote("it's ok"), "'it'\\''s ok'");
        assert_eq!(sh_quote("a b"), "'a b'");
    }

    #[test]
    fn missing_userinfo_is_empty() {
        let preview = parse_subscription_userinfo("");
        assert_eq!(preview.upload, None);
        assert_eq!(preview.total, None);
        assert_eq!(preview.expires_at, None);
    }

    #[test]
    fn validation_summary_extracts_the_actionable_error() {
        let raw = "time=\"t\" level=info msg=\"Loading\" time=\"t\" level=error msg=\"rules[10] error: proxy [NoSuchGroup] not found\" configuration file test failed";
        let summary = summarize_validation_failure(raw);
        assert!(summary.contains("proxy [NoSuchGroup] not found"));
        assert!(!summary.contains("level=info"));
        assert!(summary.len() < 200);
    }

    #[test]
    fn provider_timestamp_is_parsed_not_replaced_with_now() {
        assert_eq!(
            parse_provider_timestamp("2026-12-27T22:56:40.718305+08:00"),
            Some(1_798_383_400)
        );
        assert_eq!(parse_provider_timestamp("0001-01-01T00:00:00Z"), None);
        assert_eq!(parse_provider_timestamp("not-a-date"), None);
    }
}
