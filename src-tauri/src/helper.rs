//! Privileged helper for macOS system proxy and TUN operations.
//!
//! The helper is installed once with an administrator prompt. It runs as a
//! root LaunchDaemon and serves a narrow JSON protocol over a local Unix
//! socket. Every request is checked against the installing user's UID passed
//! through peer credentials.

#![cfg_attr(not(target_os = "macos"), allow(dead_code, unused_imports))]

use crate::config::build_config;
use crate::model::AppStore;
use crate::sysproxy::{self, ProxySnapshot};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

pub const HELPER_PROTOCOL: u32 = 1;
pub const HELPER_BUILD: &str = env!("MP_HELPER_BUILD");
pub const HELPER_LABEL: &str = "com.myproxy.desktop.helper";
pub const HELPER_DIR: &str = "/Library/PrivilegedHelperTools";
pub const HELPER_BIN: &str = "/Library/PrivilegedHelperTools/com.myproxy.desktop.helper";
pub const HELPER_CORE: &str = "/Library/PrivilegedHelperTools/com.myproxy.desktop.core";
pub const HELPER_PLIST: &str = "/Library/LaunchDaemons/com.myproxy.desktop.helper.plist";
pub const HELPER_SOCKET: &str = "/var/run/com.myproxy.desktop.helper.sock";
pub const HELPER_STATE_DIR: &str = "/Library/Application Support/com.myproxy.desktop/helper";
pub const HELPER_UID_FILE: &str =
    "/Library/Application Support/com.myproxy.desktop/helper/allowed_uid";

const MAX_SERVICES: usize = 64;
const MAX_BYPASS: usize = 512;
const MAX_FIELD_CHARS: usize = 1024;
const MAX_LOG_LINES: usize = 1000;
const LOG_TAIL_BYTES: u64 = 256 * 1024;
const SOCKET_TIMEOUT_SECS: u64 = 40;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Request {
    Ping,
    ApplySystemProxy {
        services: Vec<String>,
        port: u16,
        bypass: Vec<String>,
    },
    RestoreSystemProxy {
        snapshot: ProxySnapshot,
    },
    DisableSystemProxy {
        services: Vec<String>,
    },
    StartTun {
        app_pid: u32,
        store: Box<AppStore>,
    },
    StopTun,
    TunStatus,
    ReadLog {
        max_lines: usize,
    },
    ResetRuntime,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Response {
    ok: bool,
    error: Option<String>,
    data: Option<Value>,
}

impl Response {
    fn ok(data: Value) -> Self {
        Self {
            ok: true,
            error: None,
            data: Some(data),
        }
    }

    fn err(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: Some(message.into()),
            data: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct HelperInfo {
    version: String,
    build: String,
    protocol: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct TunStartData {
    pid: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct TunStatusData {
    running: bool,
    pid: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct LogData {
    lines: Vec<String>,
}

fn sh_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn install_plist() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n\
<dict>\n\
  <key>Label</key>\n\
  <string>{label}</string>\n\
  <key>ProgramArguments</key>\n\
  <array>\n\
    <string>{helper}</string>\n\
    <string>--helper-daemon</string>\n\
  </array>\n\
  <key>RunAtLoad</key>\n\
  <true/>\n\
  <key>KeepAlive</key>\n\
  <true/>\n\
  <key>ProcessType</key>\n\
  <string>Interactive</string>\n\
  <key>StandardOutPath</key>\n\
  <string>/var/log/com.myproxy.desktop.helper.log</string>\n\
  <key>StandardErrorPath</key>\n\
  <string>/var/log/com.myproxy.desktop.helper.log</string>\n\
</dict>\n\
</plist>\n",
        label = HELPER_LABEL,
        helper = HELPER_BIN,
    )
}

fn install_script(
    helper_src: &Path,
    core_src: &Path,
    geo_src: &Path,
    legacy_data_dir: &Path,
    allowed_uid: u32,
) -> String {
    let legacy_pid = legacy_data_dir.join("core.pid");
    let legacy_core = legacy_data_dir.join("bin").join("mihomo");
    let legacy_wrapper = legacy_data_dir.join("bin").join("run-core-root.sh");
    format!(
        "#!/bin/sh\n\
set -eu\n\
HELPER_BIN={helper_bin}\n\
CORE_BIN={core_bin}\n\
STATE_DIR={state_dir}\n\
UID_FILE={uid_file}\n\
PLIST={plist_path}\n\
SOCKET={socket}\n\
LEGACY_PIDFILE={legacy_pid}\n\
LEGACY_CORE={legacy_core}\n\
LEGACY_WRAPPER={legacy_wrapper}\n\
/bin/launchctl bootout system/{label} >/dev/null 2>&1 || true\n\
/bin/launchctl remove {label} >/dev/null 2>&1 || true\n\
i=0\n\
while /usr/bin/pgrep -f \"$HELPER_BIN --helper-daemon\" >/dev/null 2>&1 && [ \"$i\" -lt 50 ]; do /bin/sleep 0.1; i=$((i+1)); done\n\
if /usr/bin/pgrep -f \"$HELPER_BIN --helper-daemon\" >/dev/null 2>&1; then /bin/echo '旧版特权助手未能退出' >&2; exit 1; fi\n\
if [ -f \"$STATE_DIR/tun.pid\" ]; then\n\
  OLD_PID=$(/bin/cat \"$STATE_DIR/tun.pid\" 2>/dev/null || true)\n\
  if [ -n \"$OLD_PID\" ] && /bin/ps -p \"$OLD_PID\" -o command= 2>/dev/null | /usr/bin/grep -F \"$CORE_BIN\" >/dev/null 2>&1; then\n\
    /bin/kill \"$OLD_PID\" 2>/dev/null || true\n\
    i=0\n\
    while /bin/kill -0 \"$OLD_PID\" 2>/dev/null && [ \"$i\" -lt 30 ]; do /bin/sleep 0.1; i=$((i+1)); done\n\
    /bin/kill -9 \"$OLD_PID\" 2>/dev/null || true\n\
  fi\n\
fi\n\
/bin/launchctl remove 'com.myproxy.desktop.core' >/dev/null 2>&1 || true\n\
if [ -f \"$LEGACY_PIDFILE\" ]; then\n\
  LEGACY_PID=$(/bin/cat \"$LEGACY_PIDFILE\" 2>/dev/null || true)\n\
  if [ -n \"$LEGACY_PID\" ] && /bin/ps -p \"$LEGACY_PID\" -o command= 2>/dev/null | /usr/bin/grep -F \"$LEGACY_CORE\" >/dev/null 2>&1; then\n\
    /bin/kill \"$LEGACY_PID\" 2>/dev/null || true\n\
    i=0\n\
    while /bin/kill -0 \"$LEGACY_PID\" 2>/dev/null && [ \"$i\" -lt 30 ]; do /bin/sleep 0.1; i=$((i+1)); done\n\
    /bin/kill -9 \"$LEGACY_PID\" 2>/dev/null || true\n\
  fi\n\
  /bin/rm -f \"$LEGACY_PIDFILE\"\n\
fi\n\
/bin/rm -f \"$LEGACY_WRAPPER\"\n\
/bin/mkdir -p {helper_dir}\n\
/bin/rm -f \"$HELPER_BIN\" \"$CORE_BIN\"\n\
/bin/cp {helper_src} \"$HELPER_BIN\"\n\
/usr/sbin/chown root:wheel \"$HELPER_BIN\"\n\
/bin/chmod 0755 \"$HELPER_BIN\"\n\
/bin/cp {core_src} \"$CORE_BIN\"\n\
/usr/sbin/chown root:wheel \"$CORE_BIN\"\n\
/bin/chmod 0755 \"$CORE_BIN\"\n\
/bin/rm -rf \"$STATE_DIR\"\n\
/bin/mkdir -p \"$STATE_DIR/core\"\n\
/usr/sbin/chown root:wheel \"$STATE_DIR\" \"$STATE_DIR/core\"\n\
/bin/chmod 0700 \"$STATE_DIR\" \"$STATE_DIR/core\"\n\
for name in country.mmdb geoip.metadb geosite.dat; do\n\
  /bin/cp {geo_src}/\"$name\" \"$STATE_DIR/core/$name\"\n\
  /usr/sbin/chown root:wheel \"$STATE_DIR/core/$name\"\n\
  /bin/chmod 0600 \"$STATE_DIR/core/$name\"\n\
done\n\
if [ ! -e \"$STATE_DIR/core/GeoSite.dat\" ]; then\n\
  /bin/cp \"$STATE_DIR/core/geosite.dat\" \"$STATE_DIR/core/GeoSite.dat\"\n\
  /usr/sbin/chown root:wheel \"$STATE_DIR/core/GeoSite.dat\"\n\
  /bin/chmod 0600 \"$STATE_DIR/core/GeoSite.dat\"\n\
fi\n\
/usr/bin/printf '%s\\n' {uid} > \"$UID_FILE\"\n\
/usr/sbin/chown root:wheel \"$UID_FILE\"\n\
/bin/chmod 0600 \"$UID_FILE\"\n\
/bin/cat > \"$PLIST\" <<'MYPROXY_HELPER_PLIST'\n\
{plist_body}MYPROXY_HELPER_PLIST\n\
/usr/sbin/chown root:wheel \"$PLIST\"\n\
/bin/chmod 0644 \"$PLIST\"\n\
/bin/rm -f \"$SOCKET\"\n\
/bin/launchctl enable system/{label} >/dev/null 2>&1 || true\n\
if ! /bin/launchctl bootstrap system \"$PLIST\"; then\n\
  /bin/launchctl bootout system/{label} >/dev/null 2>&1 || true\n\
  /bin/sleep 0.3\n\
  /bin/launchctl bootstrap system \"$PLIST\"\n\
fi\n",
        helper_bin = sh_quote(HELPER_BIN),
        core_bin = sh_quote(HELPER_CORE),
        state_dir = sh_quote(HELPER_STATE_DIR),
        uid_file = sh_quote(HELPER_UID_FILE),
        plist_path = sh_quote(HELPER_PLIST),
        socket = sh_quote(HELPER_SOCKET),
        legacy_pid = sh_quote(&legacy_pid.to_string_lossy()),
        legacy_core = sh_quote(&legacy_core.to_string_lossy()),
        legacy_wrapper = sh_quote(&legacy_wrapper.to_string_lossy()),
        label = HELPER_LABEL,
        helper_dir = sh_quote(HELPER_DIR),
        helper_src = sh_quote(&helper_src.to_string_lossy()),
        core_src = sh_quote(&core_src.to_string_lossy()),
        geo_src = sh_quote(&geo_src.to_string_lossy()),
        uid = allowed_uid,
        plist_body = install_plist(),
    )
}

fn validate_text(field: &str, value: &str, allow_empty: bool) -> Result<(), String> {
    if !allow_empty && value.trim().is_empty() {
        return Err(format!("{field}不能为空"));
    }
    if value.chars().count() > MAX_FIELD_CHARS {
        return Err(format!("{field}过长"));
    }
    if value.chars().any(|c| c.is_control()) {
        return Err(format!("{field}包含控制字符"));
    }
    Ok(())
}

fn validate_services(services: &[String]) -> Result<(), String> {
    if services.len() > MAX_SERVICES {
        return Err("网络服务数量过多".into());
    }
    for service in services {
        validate_text("网络服务名称", service, false)?;
    }
    Ok(())
}

fn validate_bypass(bypass: &[String]) -> Result<(), String> {
    if bypass.len() > MAX_BYPASS {
        return Err("绕过列表条目过多".into());
    }
    for domain in bypass {
        validate_text("绕过域名", domain, false)?;
    }
    Ok(())
}

fn validate_snapshot(snapshot: &ProxySnapshot) -> Result<(), String> {
    if snapshot.services.len() > MAX_SERVICES {
        return Err("系统代理快照条目过多".into());
    }
    for service in &snapshot.services {
        validate_text("网络服务名称", &service.service, false)?;
        validate_bypass(&service.bypass)?;
        for setting in [&service.web, &service.secure_web, &service.socks] {
            validate_text("代理服务器", &setting.server, true)?;
            validate_text("代理用户名", &setting.username, true)?;
        }
    }
    Ok(())
}

fn validate_start_tun(app_pid: u32, store: &AppStore) -> Result<String, String> {
    if app_pid == 0 || !process_alive(app_pid) {
        return Err("应用进程已退出".into());
    }
    if !store.settings.tun_enabled {
        return Err("TUN 模式未启用".into());
    }
    if store.subscriptions.len() > 100 {
        return Err("订阅数量超过上限".into());
    }
    for sub in &store.subscriptions {
        let name = sub.name.trim();
        if name.is_empty() || name.chars().count() > 40 || name.chars().any(|c| c.is_control()) {
            return Err("订阅名称无效".into());
        }
        crate::engine::sanitized_url(&sub.url)?;
        sub.validate()?;
    }
    let yaml = build_config(store)?;
    Ok(yaml)
}

fn process_alive(pid: u32) -> bool {
    crate::platform::process_alive(pid)
}

#[cfg(all(unix, target_os = "macos"))]
mod platform {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::AsRawFd;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::{Duration, Instant};

    pub(super) struct DaemonConfig {
        socket: PathBuf,
        state_dir: PathBuf,
        core_bin: PathBuf,
        allowed_uid: u32,
    }

    struct TunRuntime {
        child: Child,
        pid: u32,
        generation: u64,
    }

    struct TunState {
        runtime: Option<TunRuntime>,
    }

    struct DaemonState {
        config: DaemonConfig,
        tun: Mutex<TunState>,
        next_generation: AtomicU64,
    }

    fn peer_uid(stream: &UnixStream) -> Result<u32, String> {
        let mut uid: libc::uid_t = 0;
        let mut gid: libc::gid_t = 0;
        let result = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) };
        if result != 0 {
            return Err(format!(
                "无法读取连接方身份: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(uid)
    }

    fn run_script(script: &str) -> Result<String, String> {
        let output = Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .output()
            .map_err(|e| format!("无法执行系统管理脚本: {e}"))?;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).trim_end().to_string());
        }
        let mut detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if detail.is_empty() {
            detail = String::from_utf8_lossy(&output.stdout).trim().to_string();
        }
        if detail.is_empty() {
            detail = format!("退出码 {:?}", output.status.code());
        }
        Err(detail.chars().take(1200).collect())
    }

    fn output_summary(output: &std::process::Output) -> String {
        let combined = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let mut lines: Vec<&str> = combined
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        if lines.len() > 12 {
            lines = lines.split_off(lines.len() - 12);
        }
        let text = lines.join("\n");
        let text: String = text.chars().take(1200).collect();
        if text.is_empty() {
            "内核配置校验失败".into()
        } else {
            text
        }
    }

    fn terminate_child(child: &mut Child) -> Result<(), String> {
        let pid = child.id() as i32;
        unsafe {
            libc::kill(-pid, libc::SIGTERM);
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match child.try_wait() {
                Ok(Some(_)) => return Ok(()),
                Ok(None) if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(40));
                }
                Ok(None) => break,
                Err(error) => return Err(format!("等待内核退出失败: {error}")),
            }
        }
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
        let _ = child.kill();
        child
            .wait()
            .map(|_| ())
            .map_err(|e| format!("结束 TUN 内核失败: {e}"))
    }

    impl DaemonState {
        fn log_path(&self) -> PathBuf {
            self.config.state_dir.join("core.log")
        }

        fn config_path(&self) -> PathBuf {
            self.config.state_dir.join("config.yaml")
        }

        fn pid_path(&self) -> PathBuf {
            self.config.state_dir.join("tun.pid")
        }

        fn core_data_dir(&self) -> PathBuf {
            self.config.state_dir.join("core")
        }

        fn stop_tun_locked(&self, tun: &mut TunState) -> Result<(), String> {
            if let Some(mut runtime) = tun.runtime.take() {
                let _ = fs::remove_file(self.pid_path());
                terminate_child(&mut runtime.child)?;
            }
            Ok(())
        }

        fn start_tun(
            &self,
            app_pid: u32,
            store: &AppStore,
        ) -> Result<(TunStartData, u64), String> {
            let yaml = validate_start_tun(app_pid, store)?;
            let mut tun = self.tun.lock().unwrap();
            self.stop_tun_locked(&mut tun)?;
            crate::storage::write_private_file(&self.config_path(), yaml.as_bytes())?;
            let core_data = self.core_data_dir();
            if !core_data.is_dir() {
                return Err("特权助手缺少 Geo 数据目录，请重新安装助手".into());
            }
            let validation = Command::new(&self.config.core_bin)
                .arg("-d")
                .arg(&core_data)
                .arg("-f")
                .arg(self.config_path())
                .arg("-t")
                .output()
                .map_err(|e| format!("无法校验 TUN 配置: {e}"))?;
            if !validation.status.success() {
                return Err(format!(
                    "内核配置校验失败：{}",
                    output_summary(&validation)
                ));
            }

            let log = fs::OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .mode(0o600)
                .open(self.log_path())
                .map_err(|e| format!("无法写入 TUN 日志: {e}"))?;
            let stderr_log = log.try_clone().map_err(|e| format!("无法准备 TUN 日志: {e}"))?;
            let mut command = Command::new(&self.config.core_bin);
            command
                .arg("-d")
                .arg(&core_data)
                .arg("-f")
                .arg(self.config_path())
                .stdin(Stdio::null())
                .stdout(Stdio::from(log))
                .stderr(Stdio::from(stderr_log));
            command.process_group(0);
            let mut child = command
                .spawn()
                .map_err(|e| format!("启动 TUN 内核失败: {e}"))?;
            let pid = child.id();
            let generation = self.next_generation.fetch_add(1, Ordering::SeqCst) + 1;
            if let Err(error) = crate::storage::write_private_file(
                &self.pid_path(),
                format!("{pid}\n").as_bytes(),
            ) {
                let _ = terminate_child(&mut child);
                return Err(error);
            }
            tun.runtime = Some(TunRuntime {
                child,
                pid,
                generation,
            });
            drop(tun);
            Ok((TunStartData { pid }, generation))
        }

        fn tun_status(&self) -> TunStatusData {
            let mut tun = self.tun.lock().unwrap();
            let exited = match tun.runtime.as_mut() {
                Some(runtime) => match runtime.child.try_wait() {
                    Ok(Some(_)) => true,
                    Ok(None) => false,
                    Err(_) => true,
                },
                None => false,
            };
            if exited {
                tun.runtime = None;
                let _ = fs::remove_file(self.pid_path());
            }
            TunStatusData {
                running: tun.runtime.is_some(),
                pid: tun.runtime.as_ref().map(|runtime| runtime.pid),
            }
        }

        fn spawn_monitor(self: &Arc<Self>, generation: u64, app_pid: u32) {
            let shared = Arc::clone(self);
            thread::spawn(move || {
                loop {
                    thread::sleep(Duration::from_secs(1));
                    let mut tun = shared.tun.lock().unwrap();
                    let current_generation = tun.runtime.as_ref().map(|runtime| runtime.generation);
                    if current_generation != Some(generation) {
                        break;
                    }
                    let child_exited = match tun.runtime.as_mut() {
                        Some(runtime) => matches!(runtime.child.try_wait(), Ok(Some(_)) | Err(_)),
                        None => true,
                    };
                    if child_exited {
                        tun.runtime = None;
                        let _ = fs::remove_file(shared.pid_path());
                        break;
                    }
                    if !process_alive(app_pid) {
                        let _ = shared.stop_tun_locked(&mut tun);
                        break;
                    }
                }
            });
        }

        fn read_log(&self, max_lines: usize) -> LogData {
            let max_lines = max_lines.clamp(1, MAX_LOG_LINES);
            let Ok(mut file) = fs::File::open(self.log_path()) else {
                return LogData { lines: Vec::new() };
            };
            let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
            let start = len.saturating_sub(LOG_TAIL_BYTES);
            if file.seek(SeekFrom::Start(start)).is_err() {
                return LogData { lines: Vec::new() };
            }
            let mut bytes = Vec::new();
            if file.read_to_end(&mut bytes).is_err() {
                return LogData { lines: Vec::new() };
            }
            let text = String::from_utf8_lossy(&bytes);
            let mut collected: Vec<&str> = text
                .lines()
                .skip(if start > 0 { 1 } else { 0 })
                .collect();
            if collected.len() > max_lines {
                collected = collected.split_off(collected.len() - max_lines);
            }
            let lines = collected.into_iter().map(str::to_string).collect();
            LogData { lines }
        }

        fn reset_runtime(&self) -> Result<(), String> {
            let mut tun = self.tun.lock().unwrap();
            self.stop_tun_locked(&mut tun)?;
            for name in ["config.yaml", "core.log", "tun.pid"] {
                let _ = fs::remove_file(self.config.state_dir.join(name));
            }
            let core = self.core_data_dir();
            let _ = fs::remove_file(core.join("cache.db"));
            if let Ok(entries) = fs::read_dir(core.join("proxies")) {
                for entry in entries.flatten() {
                    let _ = fs::remove_file(entry.path());
                }
            }
            Ok(())
        }

        fn handle(self: &Arc<Self>, request: Request) -> Response {
            let result = match request {
                Request::Ping => Ok(json!(HelperInfo {
                    version: env!("CARGO_PKG_VERSION").to_string(),
                    build: HELPER_BUILD.to_string(),
                    protocol: HELPER_PROTOCOL,
                })),
                Request::ApplySystemProxy {
                    services,
                    port,
                    bypass,
                } => validate_services(&services)
                    .and_then(|_| validate_bypass(&bypass))
                    .and_then(|_| {
                        let script = sysproxy::apply_script(&services, "127.0.0.1", port, &bypass);
                        run_script(&script).map(|_| Value::Null)
                    }),
                Request::RestoreSystemProxy { snapshot } => validate_snapshot(&snapshot)
                    .and_then(|_| {
                        let script = sysproxy::restore_script(&snapshot);
                        run_script(&script).map(|_| Value::Null)
                    }),
                Request::DisableSystemProxy { services } => validate_services(&services)
                    .and_then(|_| {
                        let script = sysproxy::disable_script(&services);
                        run_script(&script).map(|_| Value::Null)
                    }),
                Request::StartTun { app_pid, store } => {
                    self.start_tun(app_pid, &store).map(|(data, generation)| {
                        self.spawn_monitor(generation, app_pid);
                        json!(data)
                    })
                }
                Request::StopTun => {
                    let mut tun = self.tun.lock().unwrap();
                    self.stop_tun_locked(&mut tun).map(|_| Value::Null)
                }
                Request::TunStatus => Ok(json!(self.tun_status())),
                Request::ReadLog { max_lines } => Ok(json!(self.read_log(max_lines))),
                Request::ResetRuntime => self.reset_runtime().map(|_| Value::Null),
            };
            match result {
                Ok(data) => Response::ok(data),
                Err(error) => Response::err(error),
            }
        }
    }

    fn serve_connection(state: Arc<DaemonState>, stream: UnixStream) {
        let uid = match peer_uid(&stream) {
            Ok(uid) => uid,
            Err(error) => {
                let _ = write_response(&stream, &Response::err(error));
                return;
            }
        };
        if uid != state.config.allowed_uid {
            let _ = write_response(&stream, &Response::err("未授权的本地用户"));
            return;
        }
        let response = read_request(&stream)
            .and_then(|request| {
                let response = state.handle(request);
                Ok::<Response, String>(response)
            })
            .unwrap_or_else(Response::err);
        let _ = write_response(&stream, &response);
    }

    fn read_request(stream: &UnixStream) -> Result<Request, String> {
        let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
        let mut line = String::new();
        reader
            .by_ref()
            .take(4 * 1024 * 1024)
            .read_line(&mut line)
            .map_err(|e| format!("读取请求失败: {e}"))?;
        if line.trim().is_empty() {
            return Err("请求为空".into());
        }
        serde_json::from_str(line.trim()).map_err(|e| format!("请求格式无效: {e}"))
    }

    fn write_response(stream: &UnixStream, response: &Response) -> Result<(), String> {
        let mut writer = stream.try_clone().map_err(|e| e.to_string())?;
        let text = serde_json::to_string(response).map_err(|e| e.to_string())?;
        writer
            .write_all(format!("{text}\n").as_bytes())
            .map_err(|e| e.to_string())?;
        writer.flush().map_err(|e| e.to_string())
    }

    fn parse_daemon_config() -> Result<DaemonConfig, String> {
        let mut socket = PathBuf::from(HELPER_SOCKET);
        let mut state_dir = PathBuf::from(HELPER_STATE_DIR);
        let mut core_bin = PathBuf::from(HELPER_CORE);
        let mut allowed_uid: Option<u32> = None;
        let mut args = std::env::args().skip(2);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--socket" => {
                    socket = PathBuf::from(args.next().ok_or("--socket 缺少路径")?);
                }
                "--state-dir" => {
                    state_dir = PathBuf::from(args.next().ok_or("--state-dir 缺少路径")?);
                }
                "--core-bin" => {
                    core_bin = PathBuf::from(args.next().ok_or("--core-bin 缺少路径")?);
                }
                "--allowed-uid" => {
                    let raw = args.next().ok_or("--allowed-uid 缺少 UID")?;
                    allowed_uid = Some(raw.parse().map_err(|_| "allowed uid 无效")?);
                }
                other => return Err(format!("未知参数: {other}")),
            }
        }
        let allowed_uid = match allowed_uid {
            Some(uid) => uid,
            None => {
                let path = state_dir.join("allowed_uid");
                let text = fs::read_to_string(&path)
                    .map_err(|e| format!("读取 {} 失败: {e}", path.display()))?;
                text.trim()
                    .parse()
                    .map_err(|_| "allowed_uid 格式无效".to_string())?
            }
        };
        Ok(DaemonConfig {
            socket,
            state_dir,
            core_bin,
            allowed_uid,
        })
    }

    fn reap_orphan_tun(state: &DaemonState) {
        let pid_file = state.pid_path();
        let Ok(text) = fs::read_to_string(&pid_file) else {
            return;
        };
        let _ = fs::remove_file(&pid_file);
        let Ok(pid) = text.trim().parse::<i32>() else {
            return;
        };
        if pid <= 0 {
            return;
        }
        let output = Command::new("/bin/ps")
            .args(["-p", &pid.to_string(), "-o", "command="])
            .output();
        let command = output
            .ok()
            .map(|out| String::from_utf8_lossy(&out.stdout).to_string())
            .unwrap_or_default();
        if !command.contains(&state.config.core_bin.to_string_lossy().to_string()) {
            return;
        }
        unsafe {
            libc::kill(pid, libc::SIGTERM);
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while process_alive(pid as u32) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(60));
        }
        if process_alive(pid as u32) {
            unsafe {
                libc::kill(pid, libc::SIGKILL);
            }
        }
    }

    fn install_signal_cleanup(shared: Arc<DaemonState>) {
        use signal_hook::consts::signal::{SIGHUP, SIGINT, SIGTERM};
        use signal_hook::iterator::Signals;
        let Ok(mut signals) = Signals::new([SIGHUP, SIGINT, SIGTERM]) else {
            return;
        };
        thread::spawn(move || {
            if signals.forever().next().is_none() {
                return;
            }
            if let Ok(mut tun) = shared.tun.lock() {
                let _ = shared.stop_tun_locked(&mut tun);
            }
            std::process::exit(0);
        });
    }

    pub fn run() -> Result<(), String> {
        let config = parse_daemon_config()?;
        fs::create_dir_all(&config.state_dir)
            .map_err(|e| format!("无法创建助手状态目录: {e}"))?;
        fs::set_permissions(&config.state_dir, fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("无法设置助手状态目录权限: {e}"))?;
        let _ = fs::remove_file(&config.socket);
        let listener =
            UnixListener::bind(&config.socket).map_err(|e| format!("无法监听助手 socket: {e}"))?;
        fs::set_permissions(&config.socket, fs::Permissions::from_mode(0o666))
            .map_err(|e| format!("无法设置助手 socket 权限: {e}"))?;
        let shared = Arc::new(DaemonState {
            config,
            tun: Mutex::new(TunState {
                runtime: None,
            }),
            next_generation: AtomicU64::new(0),
        });
        reap_orphan_tun(&shared);
        install_signal_cleanup(shared.clone());
        for stream in listener.incoming() {
            match stream {
                Ok(stream) => {
                    let shared = shared.clone();
                    thread::spawn(move || serve_connection(shared, stream));
                }
                Err(error) => eprintln!("MP helper accept error: {error}"),
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
pub fn run_daemon() -> Result<(), String> {
    platform::run()
}

#[cfg(target_os = "macos")]
fn connect() -> Result<std::os::unix::net::UnixStream, String> {
    use std::os::unix::net::UnixStream;
    use std::time::Duration;
    let stream = UnixStream::connect(HELPER_SOCKET)
        .map_err(|_| "无法连接 MP 特权助手".to_string())?;
    let timeout = Some(Duration::from_secs(SOCKET_TIMEOUT_SECS));
    stream.set_read_timeout(timeout).map_err(|e| e.to_string())?;
    stream.set_write_timeout(timeout).map_err(|e| e.to_string())?;
    Ok(stream)
}

#[cfg(target_os = "macos")]
fn call(request: &Request) -> Result<Value, String> {
    use std::io::{BufRead, BufReader, Write};
    let mut stream = connect()?;
    let text = serde_json::to_string(request).map_err(|e| format!("序列化请求失败: {e}"))?;
    stream
        .write_all(format!("{text}\n").as_bytes())
        .map_err(|e| format!("发送请求失败: {e}"))?;
    stream.flush().map_err(|e| format!("发送请求失败: {e}"))?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .map_err(|e| format!("读取助手响应失败: {e}"))?;
    if line.trim().is_empty() {
        return Err("特权助手没有返回结果".into());
    }
    let response: Response = serde_json::from_str(line.trim())
        .map_err(|e| format!("解析助手响应失败: {e}"))?;
    if response.ok {
        Ok(response.data.unwrap_or(Value::Null))
    } else {
        Err(response
            .error
            .unwrap_or_else(|| "特权助手操作失败".to_string()))
    }
}

#[cfg(target_os = "macos")]
fn ping_retry(attempts: usize, delay_ms: u64) -> Result<HelperInfo, String> {
    let mut last_error = String::new();
    for attempt in 0..attempts.max(1) {
        match call(&Request::Ping) {
            Ok(value) => {
                return serde_json::from_value::<HelperInfo>(value)
                    .map_err(|e| format!("助手响应格式无效: {e}"));
            }
            Err(error) => last_error = error,
        }
        if attempt + 1 < attempts && delay_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis(delay_ms));
        }
    }
    Err(last_error)
}

#[cfg(target_os = "macos")]
fn helper_is_current(info: &HelperInfo) -> bool {
    info.build == HELPER_BUILD && info.protocol == HELPER_PROTOCOL
}

#[cfg(target_os = "macos")]
pub fn helper_available() -> bool {
    ping_retry(1, 0)
        .map(|info| helper_is_current(&info))
        .unwrap_or(false)
}

#[cfg(target_os = "macos")]
fn install_helper(core_bin: &Path, geo_src: &Path, legacy_data_dir: &Path) -> Result<(), String> {
    let helper_src = std::env::current_exe()
        .map_err(|e| format!("无法确定 MP 可执行文件路径: {e}"))?;
    if !helper_src.is_file() {
        return Err("找不到 MP 可执行文件，无法安装特权助手".into());
    }
    if !core_bin.is_file() {
        return Err("找不到内置内核文件，无法安装特权助手".into());
    }
    if !geo_src.is_dir() {
        return Err("找不到内置 Geo 数据，无法安装特权助手".into());
    }
    let uid = unsafe { libc::getuid() };
    let script = install_script(
        &helper_src,
        core_bin,
        geo_src,
        legacy_data_dir,
        uid,
    );
    sysproxy::run_admin_script(&script)
        .map(|_| ())
        .map_err(|error| format!("安装特权助手失败：{error}"))
}

#[cfg(target_os = "macos")]
fn ensure_ready(resources_dir: &Path, data_dir: &Path) -> Result<(), String> {
    if let Ok(info) = ping_retry(2, 60) {
        if helper_is_current(&info) {
            return Ok(());
        }
    }
    install_helper(
        &resources_dir.join("bin").join("mihomo"),
        &resources_dir.join("geo"),
        data_dir,
    )?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut last_error;
    loop {
        last_error = match ping_retry(1, 0) {
            Ok(info) if helper_is_current(&info) => return Ok(()),
            Ok(_) => "特权助手版本不匹配".to_string(),
            Err(error) => error,
        };
        if std::time::Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(120));
    }
    Err(format!(
        "特权助手已安装但未能启动：{last_error}。请查看 /var/log/com.myproxy.desktop.helper.log"
    ))
}

#[cfg(target_os = "macos")]
fn helper_call(
    resources_dir: &Path,
    data_dir: &Path,
    request: Request,
) -> Result<Value, String> {
    ensure_ready(resources_dir, data_dir)?;
    call(&request)
}

#[cfg(target_os = "macos")]
pub fn apply_system_proxy(
    resources_dir: &Path,
    data_dir: &Path,
    services: &[String],
    port: u16,
    bypass: &[String],
) -> Result<(), String> {
    helper_call(
        resources_dir,
        data_dir,
        Request::ApplySystemProxy {
            services: services.to_vec(),
            port,
            bypass: bypass.to_vec(),
        },
    )
    .map(|_| ())
}

#[cfg(target_os = "macos")]
pub fn restore_system_proxy(
    resources_dir: &Path,
    data_dir: &Path,
    snapshot: &ProxySnapshot,
) -> Result<(), String> {
    helper_call(
        resources_dir,
        data_dir,
        Request::RestoreSystemProxy {
            snapshot: snapshot.clone(),
        },
    )
    .map(|_| ())
}

#[cfg(target_os = "macos")]
pub fn disable_system_proxy(
    resources_dir: &Path,
    data_dir: &Path,
    services: &[String],
) -> Result<(), String> {
    helper_call(
        resources_dir,
        data_dir,
        Request::DisableSystemProxy {
            services: services.to_vec(),
        },
    )
    .map(|_| ())
}

#[cfg(target_os = "macos")]
pub fn start_tun(
    resources_dir: &Path,
    data_dir: &Path,
    app_pid: u32,
    store: &AppStore,
) -> Result<u32, String> {
    let value = helper_call(
        resources_dir,
        data_dir,
        Request::StartTun {
            app_pid,
            store: Box::new(store.clone()),
        },
    )?;
    let data: TunStartData =
        serde_json::from_value(value).map_err(|e| format!("助手响应格式无效: {e}"))?;
    Ok(data.pid)
}

#[cfg(target_os = "macos")]
pub fn stop_tun(resources_dir: &Path, data_dir: &Path) -> Result<(), String> {
    let _ = (resources_dir, data_dir);
    if ping_retry(1, 0).is_err() {
        return Ok(());
    }
    call(&Request::StopTun).map(|_| ())
}

#[cfg(target_os = "macos")]
pub fn tun_logs(
    resources_dir: &Path,
    data_dir: &Path,
    max_lines: usize,
) -> Result<Vec<String>, String> {
    if ping_retry(1, 0).is_err() {
        return Ok(Vec::new());
    }
    let value = call(&Request::ReadLog { max_lines })?;
    let data: LogData =
        serde_json::from_value(value).map_err(|e| format!("助手响应格式无效: {e}"))?;
    let _ = (resources_dir, data_dir);
    Ok(data.lines)
}

#[cfg(target_os = "macos")]
pub fn clear_runtime(resources_dir: &Path, data_dir: &Path) -> Result<(), String> {
    let _ = (resources_dir, data_dir);
    if ping_retry(1, 0).is_err() {
        return Ok(());
    }
    call(&Request::ResetRuntime).map(|_| ())
}

#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
pub fn run_daemon() -> Result<(), String> {
    Err("特权助手仅支持 macOS".into())
}

#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
pub fn helper_available() -> bool {
    false
}

#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
pub fn apply_system_proxy(
    _resources_dir: &Path,
    _data_dir: &Path,
    _services: &[String],
    _port: u16,
    _bypass: &[String],
) -> Result<(), String> {
    Err("仅支持 macOS".into())
}

#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
pub fn restore_system_proxy(
    _resources_dir: &Path,
    _data_dir: &Path,
    _snapshot: &ProxySnapshot,
) -> Result<(), String> {
    Err("仅支持 macOS".into())
}

#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
pub fn disable_system_proxy(
    _resources_dir: &Path,
    _data_dir: &Path,
    _services: &[String],
) -> Result<(), String> {
    Err("仅支持 macOS".into())
}

#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
pub fn start_tun(
    _resources_dir: &Path,
    _data_dir: &Path,
    _app_pid: u32,
    _store: &AppStore,
) -> Result<u32, String> {
    Err("仅支持 macOS".into())
}

#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
pub fn stop_tun(_resources_dir: &Path, _data_dir: &Path) -> Result<(), String> {
    Err("仅支持 macOS".into())
}

#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
pub fn tun_logs(
    _resources_dir: &Path,
    _data_dir: &Path,
    _max_lines: usize,
) -> Result<Vec<String>, String> {
    Ok(Vec::new())
}

#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
pub fn clear_runtime(_resources_dir: &Path, _data_dir: &Path) -> Result<(), String> {
    Ok(())
}

/// Windows 使用 UAC 提权助手（见 `winhelper`）与 WinINet 注册表代理（见
/// `winproxy`）；这里只是把同名入口转发过去，保持 `commands.rs` 的平台无关。
#[cfg(target_os = "windows")]
pub use crate::winhelper::{
    apply_system_proxy, clear_runtime, disable_system_proxy, restore_system_proxy, run_daemon,
    start_tun, stop_tun, tun_logs,
};

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_store() -> AppStore {
        let mut store = AppStore::default();
        store.settings.controller_secret = "test-secret".into();
        store.settings.tun_enabled = true;
        store.subscriptions.push(crate::model::Subscription {
            id: "sub_12345678".into(),
            name: "测试订阅".into(),
            url: "https://example.com/sub?token=abc".into(),
            enabled: true,
            auto_update: true,
            ..Default::default()
        });
        store
    }

    #[test]
    fn request_round_trips_through_tagged_json() {
        let request = Request::ApplySystemProxy {
            services: vec!["Wi-Fi".into()],
            port: 7897,
            bypass: vec!["localhost".into()],
        };
        let json = serde_json::to_string(&request).unwrap();
        assert!(json.contains("\"op\":\"apply_system_proxy\""));
        let decoded: Request = serde_json::from_str(&json).unwrap();
        match decoded {
            Request::ApplySystemProxy { services, port, .. } => {
                assert_eq!(services, vec!["Wi-Fi".to_string()]);
                assert_eq!(port, 7897);
            }
            _ => panic!("unexpected request"),
        }
        let ping = serde_json::to_string(&Request::Ping).unwrap();
        assert!(ping.contains("ping"));
        let _: Request = serde_json::from_str(&ping).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn install_script_is_valid_shell_and_quotes_paths() {
        let script = install_script(
            Path::new("/Applications/My Proxy.app/Contents/MacOS/myproxy"),
            Path::new("/Applications/My Proxy.app/Contents/Resources/bin/mihomo"),
            Path::new("/Applications/My Proxy.app/Contents/Resources/geo"),
            Path::new("/Users/test user/Library/Application Support/com.myproxy.desktop"),
            501,
        );
        let output = std::process::Command::new("/bin/sh")
            .arg("-n")
            .arg("-c")
            .arg(&script)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(script.contains("HELPER_BIN='/Library/PrivilegedHelperTools/com.myproxy.desktop.helper'"));
        assert!(script.contains("'/Applications/My Proxy.app/Contents/MacOS/myproxy'"));
        assert!(script.contains("'/Users/test user/Library/Application Support/com.myproxy.desktop/core.pid'"));
        assert!(script.contains("printf '%s\\n' 501"));
        assert!(script.contains("launchctl bootstrap system"));
    }

    /// Execute the real generated install script the way `do shell script`
    /// does (decoded from a pipe into `/bin/sh`), but against a sandbox: every
    /// system path is redirected under a temp dir and root-only commands are
    /// neutralised. A bare `cp geosite.dat GeoSite.dat` used to abort the whole
    /// script on case-insensitive APFS ("are identical"), leaving the helper
    /// half-installed with no LaunchDaemon plist.
    #[cfg(target_os = "macos")]
    #[test]
    fn install_script_runs_to_completion_in_sandbox() {
        use std::io::Write;
        use std::process::Stdio;

        let sandbox = std::env::temp_dir().join(format!(
            "myproxy-install-sandbox-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&sandbox);
        let helper_dir = sandbox.join("PrivilegedHelperTools");
        let state_dir = sandbox.join("state helper");
        let legacy_dir = sandbox.join("legacy");
        let geo_src = sandbox.join("geo");
        let helper_src = sandbox.join("myproxy");
        let core_src = sandbox.join("mihomo");
        let plist_path = sandbox.join("LaunchDaemons/com.myproxy.desktop.helper.plist");
        for dir in [
            helper_dir.clone(),
            state_dir.clone(),
            legacy_dir.clone(),
            geo_src.clone(),
            plist_path.parent().unwrap().to_path_buf(),
        ] {
            std::fs::create_dir_all(&dir).unwrap();
        }
        std::fs::write(&helper_src, b"helper").unwrap();
        std::fs::write(&core_src, b"core").unwrap();
        for name in ["country.mmdb", "geoip.metadb", "geosite.dat"] {
            std::fs::write(geo_src.join(name), b"geo").unwrap();
        }

        let script = install_script(&helper_src, &core_src, &geo_src, &legacy_dir, 501);
        let sandboxed = script
            .replace(HELPER_BIN, &helper_dir.join("helper").to_string_lossy())
            .replace(HELPER_CORE, &helper_dir.join("core").to_string_lossy())
            .replace(HELPER_STATE_DIR, &state_dir.to_string_lossy())
            .replace(HELPER_UID_FILE, &state_dir.join("allowed_uid").to_string_lossy())
            .replace(HELPER_PLIST, &plist_path.to_string_lossy())
            .replace(HELPER_SOCKET, &sandbox.join("helper.sock").to_string_lossy())
            .replace(HELPER_DIR, &helper_dir.to_string_lossy())
            .replace("/usr/sbin/chown root:wheel", "/usr/bin/true")
            .replace("/bin/launchctl", "/usr/bin/true");

        let mut child = std::process::Command::new("/bin/sh")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(sandboxed.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();

        assert!(
            output.status.success(),
            "install script failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(plist_path.exists(), "LaunchDaemon plist was not written");
        let _ = std::fs::remove_dir_all(&sandbox);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn install_plist_is_valid() {
        let plist = install_plist();
        assert!(plist.contains("<string>com.myproxy.desktop.helper</string>"));
        assert!(plist.contains("<string>--helper-daemon</string>"));
        assert!(plist.contains("<key>KeepAlive</key>"));
        let path = std::env::temp_dir().join(format!(
            "myproxy-helper-test-{}.plist",
            std::process::id()
        ));
        std::fs::write(&path, &plist).unwrap();
        let output = std::process::Command::new("/usr/bin/plutil")
            .arg("-lint")
            .arg(&path)
            .output()
            .unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn rejects_bad_service_names_and_bypass_entries() {
        assert!(validate_services(&["Wi-Fi".into()]).is_ok());
        assert!(validate_services(&["".into()]).is_err());
        assert!(validate_services(&["Wi-Fi\nrm".into()]).is_err());
        assert!(validate_services(&["x".repeat(2000)]).is_err());
        assert!(validate_bypass(&["localhost".into()]).is_ok());
        assert!(validate_bypass(&["".into()]).is_err());
        assert!(validate_bypass(&["bad\nline".into()]).is_err());
    }

    #[test]
    fn validates_snapshot_strings() {
        let mut snapshot = ProxySnapshot {
            services: vec![],
            windows: None,
        };
        assert!(validate_snapshot(&snapshot).is_ok());
        snapshot.services.push(crate::sysproxy::ServiceProxySnapshot {
            service: "Wi-Fi".into(),
            web: crate::sysproxy::ProxySetting {
                enabled: true,
                server: "proxy.example".into(),
                port: 8080,
                authenticated: false,
                username: String::new(),
            },
            secure_web: crate::sysproxy::ProxySetting {
                enabled: false,
                server: String::new(),
                port: 0,
                authenticated: false,
                username: String::new(),
            },
            socks: crate::sysproxy::ProxySetting {
                enabled: false,
                server: String::new(),
                port: 0,
                authenticated: false,
                username: String::new(),
            },
            bypass: vec!["localhost".into()],
        });
        assert!(validate_snapshot(&snapshot).is_ok());
        snapshot.services[0].service = "Wi-Fi\nbad".into();
        assert!(validate_snapshot(&snapshot).is_err());
    }

    #[test]
    fn start_tun_request_is_validated() {
        let store = fixture_store();
        let pid = std::process::id();
        assert!(validate_start_tun(pid, &store).unwrap().contains("tun:"));
        let mut disabled = store.clone();
        disabled.settings.tun_enabled = false;
        assert!(validate_start_tun(pid, &disabled).is_err());
        let mut bad = store.clone();
        bad.settings.controller_secret = "secret".into();
        bad.subscriptions[0].update_interval_min = Some(1);
        assert!(validate_start_tun(pid, &bad).is_err());
        let mut bad_rule = store;
        bad_rule.settings.custom_rules = vec!["MATCH,DIRECT".into()];
        assert!(validate_start_tun(pid, &bad_rule).is_err());
    }
}
