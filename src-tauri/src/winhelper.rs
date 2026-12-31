//! Windows 特权助手与内核进程守护。
//!
//! Windows 没有 launchd：TUN 模式通过 UAC 以当前用户的管理员令牌启动本程序的
//! `--helper-daemon` 模式。助手的构建产物与配置复制到受管理员 ACL 保护的
//! `%ProgramData%\MP\helper`，只从安装目录（或开发时的 `resources/`）读取内核
//! 与 Wintun 驱动。应用与助手通过 `127.0.0.1` 的本地 TCP 交换单行 JSON，
//! 令牌保存在当前用户 AppData 的 `helper-ipc/endpoint.json`（只有该用户与
//! 管理员可读）。助手每秒检查应用 PID，应用退出或崩溃后结束 TUN 内核并退出。
//!
//! 系统代理不需要管理员权限，不走这里：见 [`crate::winproxy`]。

use crate::config::{build_config, random_hex};
use crate::model::AppStore;
use crate::storage;
use sha2::{Digest, Sha256};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, SetInformationJobObject, TerminateJobObject,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JobObjectExtendedLimitInformation,
};
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Shell::{
    ShellExecuteExW, SHELLEXECUTEINFOW, SEE_MASK_NOCLOSEPROCESS,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

pub const HELPER_PROTOCOL: u32 = 1;
pub const HELPER_BUILD: &str = env!("MP_HELPER_BUILD");

const APP_IDENTIFIER: &str = "com.myproxy.desktop";
const IPC_DIR_NAME: &str = "helper-ipc";
const ENDPOINT_FILE: &str = "endpoint.json";
const MAX_REQUEST_BYTES: u64 = 8 * 1024 * 1024;
const MAX_LOG_LINES: usize = 1000;
const LOG_TAIL_BYTES: u64 = 256 * 1024;
const CLIENT_TIMEOUT_SECS: u64 = 75;
const HELPER_READY_TIMEOUT_SECS: u64 = 75;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const STILL_ACTIVE: u32 = 259;
const ERROR_CANCELLED: u32 = 1223;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
/// 随应用分发的 mihomo.exe（v1.19.36，windows-amd64）的 SHA-256。
const CORE_EXE_SHA256: &str = "f57bb7a7989c0a47aa48d397d0a7bd389e04780a1d2021afb34ad84da851d9aa";
/// 随应用分发的 wintun.dll（0.14.1，amd64）的 SHA-256。
const WINTUN_DLL_SHA256: &str = "e5da8447dc2c320edc0fc52fa01885c103de8c118481f683643cacc3220dafce";

// ---------------------------------------------------------------------------
// IPC 协议
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Request {
    Ping,
    StartTun {
        app_pid: u32,
        store: Box<AppStore>,
    },
    StopTun,
    ReadLog {
        max_lines: usize,
    },
    ResetRuntime,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Envelope {
    token: String,
    request: Request,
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
#[serde(rename_all = "camelCase")]
struct Endpoint {
    pid: u32,
    port: u16,
    token: String,
    build: String,
    protocol: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct TunStartData {
    pid: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct LogData {
    lines: Vec<String>,
}

// ---------------------------------------------------------------------------
// 路径与进程基础
// ---------------------------------------------------------------------------

/// 判断进程是否仍然存活。对同用户的高完整性进程使用
/// `PROCESS_QUERY_LIMITED_INFORMATION` 即可查询退出码。
pub fn process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return false;
    }
    let mut code: u32 = 0;
    let ok = unsafe { GetExitCodeProcess(handle, &mut code) };
    unsafe { CloseHandle(handle) };
    ok != 0 && code == STILL_ACTIVE
}

fn app_data_dir() -> Result<PathBuf, String> {
    let appdata = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| "无法确定 APPDATA 目录".to_string())?;
    Ok(appdata.join(APP_IDENTIFIER))
}

fn ipc_dir_for(data_dir: &Path) -> PathBuf {
    data_dir.join(IPC_DIR_NAME)
}

fn endpoint_path(data_dir: &Path) -> PathBuf {
    ipc_dir_for(data_dir).join(ENDPOINT_FILE)
}

fn program_data_dir() -> Result<PathBuf, String> {
    std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .ok_or_else(|| "无法确定 ProgramData 目录".to_string())
}

fn privileged_base() -> Result<PathBuf, String> {
    Ok(program_data_dir()?.join("MP"))
}

/// 助手只信任自己可定位到的资源目录，不接受调用方通过命令行传入任意路径。
fn locate_resources() -> Result<PathBuf, String> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.to_path_buf());
            candidates.push(dir.join("resources"));
        }
    }
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"));
    for dir in candidates {
        if dir.join("bin").join("mihomo.exe").is_file()
            && dir.join("bin").join("wintun.dll").is_file()
            && dir.join("geo").join("country.mmdb").is_file()
        {
            return Ok(dir);
        }
    }
    Err("找不到内置 mihomo.exe、wintun.dll 与 Geo 数据，请重新安装 MP".into())
}

// ---------------------------------------------------------------------------
// Job Object
// ---------------------------------------------------------------------------

/// 持有一个 Job Object 句柄。设置了 `KILL_ON_JOB_CLOSE` 后，句柄关闭（包括
/// 进程崩溃或被强杀）时系统会结束作业中的所有进程。
pub struct Job {
    handle: HANDLE,
}

// HANDLE 是内核对象句柄，可以跨线程持有。
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

impl Job {
    pub fn new_kill_on_close() -> Result<Self, String> {
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(format!(
                "创建内核作业对象失败: {}",
                std::io::Error::last_os_error()
            ));
        }
        let job = Self { handle };
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = unsafe {
            SetInformationJobObject(
                job.handle,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            return Err(format!(
                "设置内核作业对象失败: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(job)
    }

    pub fn assign(&self, child: &Child) -> Result<(), String> {
        let ok = unsafe { AssignProcessToJobObject(self.handle, child.as_raw_handle() as HANDLE) };
        if ok == 0 {
            return Err(format!(
                "将内核加入作业对象失败: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }

    pub fn terminate(&self) {
        unsafe {
            TerminateJobObject(self.handle, 1);
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.handle);
        }
    }
}

// ---------------------------------------------------------------------------
// 管理员目录与特权资源
// ---------------------------------------------------------------------------

fn check_not_reparse(path: &Path) -> Result<(), String> {
    use std::os::windows::fs::MetadataExt;
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                Err(format!(
                    "拒绝使用重解析点（符号链接或联接）作为特权目录: {}",
                    path.display()
                ))
            } else {
                Ok(())
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("无法检查目录 {}: {error}", path.display())),
    }
}

fn run_icacls(args: &[&std::ffi::OsStr]) -> Result<(), String> {
    let output = Command::new("icacls.exe")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| format!("无法执行 icacls.exe: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let detail = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Err(format!("无法设置特权目录权限：{}", detail.trim()))
}

/// 把 `%ProgramData%\MP` 收紧为只有 SYSTEM 与 Administrators 可访问，
/// 并拒绝重解析点。这样普通用户无法预先植入内核、配置或 Wintun 驱动。
fn secure_privileged_base(base: &Path) -> Result<(), String> {
    use std::ffi::OsStr;
    check_not_reparse(base)?;
    fs::create_dir_all(base).map_err(|error| format!("无法创建 {}: {error}", base.display()))?;
    check_not_reparse(base)?;
    // 已有子项重置为纯继承：预先植入的显式 ACE 被清除，旧版本助手清空了 DACL
    // 的文件也在这里重新继承父目录。
    run_icacls(&[
        base.as_os_str(),
        OsStr::new("/reset"),
        OsStr::new("/T"),
        OsStr::new("/C"),
        OsStr::new("/Q"),
    ])?;
    apply_base_acl(base)?;
    if tree_has_denied_entry(base) {
        // `/reset` 修不好的树（例如文件所有者不是 Administrators）只能整棵重建。
        let _ = run_icacls(&[
            base.as_os_str(),
            OsStr::new("/grant"),
            OsStr::new("*S-1-5-32-544:F"),
            OsStr::new("/T"),
            OsStr::new("/C"),
            OsStr::new("/Q"),
        ]);
        fs::remove_dir_all(base).map_err(|error| {
            format!(
                "特权目录 {} 已损坏且无法重建（{error}），请以管理员身份删除该目录后重试",
                base.display()
            )
        })?;
        fs::create_dir_all(base).map_err(|error| format!("无法创建 {}: {error}", base.display()))?;
        apply_base_acl(base)?;
    }
    Ok(())
}

/// 只调整目录本身：所有者设为 Administrators，DACL 收紧为仅 SYSTEM 与
/// Administrators 可完全访问。带 (OI)(CI) 的 ACE 会自动传给现有与之后创建的
/// 子项，普通用户预先创建的目录因此不再可写。
///
/// 这两条命令不能加 `/T`：`/inheritance:r` 会递归删掉已有文件的全部继承 ACE，
/// 而 icacls 对文件会忽略带 (OI)(CI) 的授权，并以退出码 0 报告成功，结果文件
/// 的 DACL 为空，连管理员都无法读写，之后每次启动助手都会在复制内核时失败。
fn apply_base_acl(base: &Path) -> Result<(), String> {
    use std::ffi::OsStr;
    // 先取得所有权，避免目录原先由普通用户创建时仍保留 WRITE_DAC 权限。
    run_icacls(&[
        base.as_os_str(),
        OsStr::new("/setowner"),
        OsStr::new("*S-1-5-32-544"),
        OsStr::new("/C"),
        OsStr::new("/Q"),
    ])?;
    run_icacls(&[
        base.as_os_str(),
        OsStr::new("/inheritance:r"),
        OsStr::new("/grant:r"),
        OsStr::new("*S-1-5-18:(OI)(CI)F"),
        OsStr::new("*S-1-5-32-544:(OI)(CI)F"),
        OsStr::new("/C"),
        OsStr::new("/Q"),
    ])
}

/// 特权目录里是否有助手无权读写的条目。只把"拒绝访问"当作损坏，文件被其他
/// 进程占用等错误交给后续复制步骤报告；重解析点一律按损坏处理，不会被打开。
fn tree_has_denied_entry(dir: &Path) -> bool {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => return error.kind() == std::io::ErrorKind::PermissionDenied,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let denied = match entry.file_type() {
            Ok(kind) if kind.is_symlink() => true,
            Ok(kind) if kind.is_dir() => tree_has_denied_entry(&path),
            Ok(_) => match fs::OpenOptions::new().read(true).write(true).open(&path) {
                Err(error) => error.kind() == std::io::ErrorKind::PermissionDenied,
                Ok(_) => false,
            },
            Err(error) => error.kind() == std::io::ErrorKind::PermissionDenied,
        };
        if denied {
            return true;
        }
    }
    false
}

fn copy_if_needed(src: &Path, dst: &Path, label: &str) -> Result<(), String> {
    if !src.is_file() {
        return Err(format!("缺少内置{label}：{}", src.display()));
    }
    check_not_reparse(dst)?;
    let needs_copy = match (fs::metadata(src), fs::metadata(dst)) {
        (Ok(a), Ok(b)) => a.len() != b.len(),
        _ => true,
    };
    if needs_copy {
        fs::copy(src, dst)
            .map_err(|error| format!("复制{label}失败 {} → {}: {error}", src.display(), dst.display()))?;
    }
    Ok(())
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file =
        fs::File::open(path).map_err(|error| format!("无法读取 {}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("无法读取 {}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hasher.finalize();
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// 校验后再复制到受保护目录，复制后再次校验。内核与 Wintun 驱动会以
/// 管理员权限运行，不能信任安装目录里被替换过的同名文件。
fn copy_verified(
    src: &Path,
    dst: &Path,
    label: &str,
    expected_sha256: &str,
) -> Result<(), String> {
    if !src.is_file() {
        return Err(format!("缺少内置{label}：{}", src.display()));
    }
    check_not_reparse(dst)?;
    let source_hash = sha256_file(src)?;
    if source_hash != expected_sha256 {
        return Err(format!(
            "内置{label}校验失败，已拒绝以管理员权限运行：{}",
            src.display()
        ));
    }
    let destination_ok = fs::metadata(dst).is_ok()
        && sha256_file(dst).ok().as_deref() == Some(expected_sha256);
    if !destination_ok {
        fs::copy(src, dst)
            .map_err(|error| format!("复制{label}失败 {} → {}: {error}", src.display(), dst.display()))?;
        if sha256_file(dst)? != expected_sha256 {
            let _ = fs::remove_file(dst);
            return Err(format!("{label}复制后校验失败"));
        }
    }
    Ok(())
}

fn prepare_privileged_home(resources_dir: &Path) -> Result<PathBuf, String> {
    let base = privileged_base()?;
    secure_privileged_base(&base)?;
    let home = base.join("helper");
    for dir in [
        home.clone(),
        home.join("bin"),
        home.join("core"),
        home.join("core").join("proxies"),
        home.join("core").join("rules"),
    ] {
        check_not_reparse(&dir)?;
        fs::create_dir_all(&dir).map_err(|error| format!("无法创建 {}: {error}", dir.display()))?;
    }
    copy_verified(
        &resources_dir.join("bin").join("mihomo.exe"),
        &home.join("bin").join("mihomo.exe"),
        "内核",
        CORE_EXE_SHA256,
    )?;
    copy_verified(
        &resources_dir.join("bin").join("wintun.dll"),
        &home.join("bin").join("wintun.dll"),
        "Wintun 驱动",
        WINTUN_DLL_SHA256,
    )?;
    let geo_src = resources_dir.join("geo");
    let geo_dst = home.join("core");
    for name in ["country.mmdb", "geoip.metadb", "geosite.dat"] {
        copy_if_needed(&geo_src.join(name), &geo_dst.join(name), "地理数据库")?;
    }
    Ok(home)
}

// ---------------------------------------------------------------------------
// 应用侧客户端
// ---------------------------------------------------------------------------

fn read_endpoint(data_dir: &Path) -> Option<Endpoint> {
    let text = fs::read_to_string(endpoint_path(data_dir)).ok()?;
    let endpoint: Endpoint = serde_json::from_str(&text).ok()?;
    if endpoint.protocol != HELPER_PROTOCOL || endpoint.build != HELPER_BUILD {
        return None;
    }
    Some(endpoint)
}

fn is_connect_failure(error: &str) -> bool {
    error.starts_with("无法连接管理员助手")
}

fn send_request(endpoint: &Endpoint, request: &Request) -> Result<Value, String> {
    let address = SocketAddr::from(([127, 0, 0, 1], endpoint.port));
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(3))
        .map_err(|error| format!("无法连接管理员助手: {error}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(CLIENT_TIMEOUT_SECS)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let envelope = Envelope {
        token: endpoint.token.clone(),
        request: request.clone(),
    };
    let line = serde_json::to_string(&envelope).map_err(|error| format!("序列化助手请求失败: {error}"))?;
    stream
        .write_all(format!("{line}\n").as_bytes())
        .map_err(|error| format!("发送助手请求失败: {error}"))?;
    stream.flush().ok();

    let mut reader = BufReader::new(&stream);
    let mut response_line = String::new();
    reader
        .by_ref()
        .take(MAX_REQUEST_BYTES)
        .read_line(&mut response_line)
        .map_err(|error| format!("读取助手响应失败: {error}"))?;
    if response_line.trim().is_empty() {
        return Err("管理员助手没有返回结果".into());
    }
    let response: Response = serde_json::from_str(response_line.trim())
        .map_err(|error| format!("解析助手响应失败: {error}"))?;
    if response.ok {
        Ok(response.data.unwrap_or(Value::Null))
    } else {
        Err(response
            .error
            .unwrap_or_else(|| "管理员助手返回未知错误".into()))
    }
}

fn ping(endpoint: &Endpoint) -> bool {
    match send_request(endpoint, &Request::Ping) {
        Ok(data) => {
            data.get("protocol").and_then(Value::as_u64) == Some(HELPER_PROTOCOL as u64)
                && data.get("build").and_then(Value::as_str) == Some(HELPER_BUILD)
        }
        Err(_) => false,
    }
}

fn launch_elevated(app_pid: u32) -> Result<(), String> {
    use std::iter;
    use std::os::windows::ffi::OsStrExt;
    let exe = std::env::current_exe().map_err(|error| format!("无法确定 MP 可执行文件路径: {error}"))?;
    let parameters = format!("--helper-daemon --helper-app-pid {app_pid}");
    let exe_wide: Vec<u16> = exe.as_os_str().encode_wide().chain(iter::once(0)).collect();
    let verb_wide: Vec<u16> = "runas".encode_utf16().chain(iter::once(0)).collect();
    let params_wide: Vec<u16> = parameters.encode_utf16().chain(iter::once(0)).collect();
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    info.lpVerb = verb_wide.as_ptr();
    info.lpFile = exe_wide.as_ptr();
    info.lpParameters = params_wide.as_ptr();
    info.nShow = SW_HIDE;
    let ok = unsafe { ShellExecuteExW(&mut info) };
    if ok == 0 {
        let code = unsafe { GetLastError() };
        return Err(if code == ERROR_CANCELLED {
            "已取消管理员授权，TUN 模式未开启".into()
        } else {
            format!(
                "无法以管理员身份启动助手（错误 {}）：{}",
                code,
                std::io::Error::from_raw_os_error(code as i32)
            )
        });
    }
    if !info.hProcess.is_null() {
        unsafe { CloseHandle(info.hProcess) };
    }
    Ok(())
}

fn ensure_helper(data_dir: &Path, app_pid: u32) -> Result<Endpoint, String> {
    if let Some(endpoint) = read_endpoint(data_dir) {
        if ping(&endpoint) {
            return Ok(endpoint);
        }
    }
    let _ = fs::remove_file(endpoint_path(data_dir));
    launch_elevated(app_pid)?;
    let deadline = Instant::now() + Duration::from_secs(HELPER_READY_TIMEOUT_SECS);
    loop {
        if let Some(endpoint) = read_endpoint(data_dir) {
            if ping(&endpoint) {
                return Ok(endpoint);
            }
        }
        if Instant::now() >= deadline {
            return Err("等待管理员助手启动超时，请重试".into());
        }
        thread::sleep(Duration::from_millis(200));
    }
}

pub fn run_daemon() -> Result<(), String> {
    let mut app_pid: Option<u32> = None;
    let mut args = std::env::args().skip(2);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--helper-app-pid" => {
                let raw = args.next().ok_or("--helper-app-pid 缺少 PID")?;
                app_pid = Some(raw.parse().map_err(|_| "无效的应用 PID")?);
            }
            other => return Err(format!("未知参数: {other}")),
        }
    }
    let app_pid = app_pid.ok_or("缺少 --helper-app-pid")?;
    if !process_alive(app_pid) {
        return Err("应用进程已退出".into());
    }
    let resources_dir = locate_resources()?;
    let home = prepare_privileged_home(&resources_dir)?;
    let data_dir = app_data_dir()?;
    let ipc_dir = ipc_dir_for(&data_dir);
    check_not_reparse(&ipc_dir)?;
    storage::ensure_private_dir(&ipc_dir)?;

    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|error| format!("无法监听本地助手端口: {error}"))?;
    let port = listener
        .local_addr()
        .map_err(|error| format!("无法读取助手端口: {error}"))?
        .port();
    let token = random_hex(32);
    let endpoint = Endpoint {
        pid: std::process::id(),
        port,
        token: token.clone(),
        build: HELPER_BUILD.to_string(),
        protocol: HELPER_PROTOCOL,
    };
    let endpoint_line = serde_json::to_vec(&endpoint)
        .map_err(|error| format!("无法序列化助手端点: {error}"))?;
    storage::write_private_file(&endpoint_path(&data_dir), &endpoint_line)?;

    let context = Arc::new(DaemonContext {
        home,
        data_dir: data_dir.clone(),
        app_pid,
        token,
        tun: Mutex::new(TunRuntime::default()),
        shutdown: AtomicBool::new(false),
    });

    // 应用退出或崩溃后清理 TUN 内核并退出助手；否则系统会留下提权进程。
    {
        let context = Arc::clone(&context);
        thread::spawn(move || loop {
            thread::sleep(Duration::from_secs(1));
            if !process_alive(context.app_pid) {
                if let Ok(mut runtime) = context.tun.lock() {
                    stop_child_locked(&context.home, &mut runtime);
                }
                cleanup_endpoint(&context.data_dir);
                std::process::exit(0);
            }
        });
    }

    for stream in listener.incoming() {
        let Ok(stream) = stream else {
            continue;
        };
        let context = Arc::clone(&context);
        thread::spawn(move || {
            if let Err(error) = handle_connection(stream, &context) {
                eprintln!("MP helper: {error}");
            }
        });
    }
    Ok(())
}

fn cleanup_endpoint(data_dir: &Path) {
    let path = endpoint_path(data_dir);
    if let Ok(text) = fs::read_to_string(&path) {
        if let Ok(endpoint) = serde_json::from_str::<Endpoint>(&text) {
            if endpoint.pid == std::process::id() {
                let _ = fs::remove_file(path);
            }
        }
    }
}

fn handle_connection(stream: TcpStream, context: &Arc<DaemonContext>) -> Result<(), String> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(20)));
    let response = match read_envelope(&stream) {
        Ok(envelope) if envelope.token == context.token => context.handle(envelope.request),
        Ok(_) => Response::err("未授权的本地客户端"),
        Err(error) => Response::err(error),
    };
    let text = serde_json::to_string(&response).map_err(|error| error.to_string())?;
    let mut writer = &stream;
    writer
        .write_all(format!("{text}\n").as_bytes())
        .map_err(|error| format!("写入助手响应失败: {error}"))?;
    writer.flush().ok();
    if context.shutdown.load(Ordering::SeqCst) {
        cleanup_endpoint(&context.data_dir);
        std::process::exit(0);
    }
    Ok(())
}

fn read_envelope(stream: &TcpStream) -> Result<Envelope, String> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader
        .by_ref()
        .take(MAX_REQUEST_BYTES)
        .read_line(&mut line)
        .map_err(|error| format!("读取助手请求失败: {error}"))?;
    if line.trim().is_empty() {
        return Err("请求为空".into());
    }
    serde_json::from_str(line.trim()).map_err(|error| format!("请求格式无效: {error}"))
}

struct DaemonContext {
    home: PathBuf,
    data_dir: PathBuf,
    app_pid: u32,
    token: String,
    tun: Mutex<TunRuntime>,
    shutdown: AtomicBool,
}

#[derive(Default)]
struct TunRuntime {
    child: Option<Child>,
    job: Option<Job>,
}

impl DaemonContext {
    fn handle(&self, request: Request) -> Response {
        let result = match request {
            Request::Ping => Ok(json!(HelperInfo {
                version: env!("CARGO_PKG_VERSION").to_string(),
                build: HELPER_BUILD.to_string(),
                protocol: HELPER_PROTOCOL,
            })),
            Request::StartTun { app_pid, store } => {
                if app_pid != self.app_pid {
                    Err("应用 PID 不匹配".to_string())
                } else {
                    let yaml = validate_start_tun(app_pid, &store);
                    yaml.and_then(|yaml| self.start_tun(&yaml, &store))
                        .map(|data| json!(data))
                }
            }
            Request::StopTun => {
                let mut runtime = self.tun.lock().unwrap();
                stop_child_locked(&self.home, &mut runtime);
                Ok(Value::Null)
            }
            Request::ReadLog { max_lines } => Ok(json!(read_log(&self.home, max_lines))),
            Request::ResetRuntime => {
                let mut runtime = self.tun.lock().unwrap();
                stop_child_locked(&self.home, &mut runtime);
                drop(runtime);
                reset_runtime_files(&self.home);
                self.shutdown.store(true, Ordering::SeqCst);
                Ok(Value::Null)
            }
        };
        match result {
            Ok(data) => Response::ok(data),
            Err(error) => Response::err(error),
        }
    }

    fn start_tun(&self, yaml: &str, _store: &AppStore) -> Result<TunStartData, String> {
        let config_path = self.home.join("config.yaml");
        let core_data = self.home.join("core");
        let core_bin = self.home.join("bin").join("mihomo.exe");
        if !core_data.is_dir() {
            return Err("特权助手缺少 Geo 数据目录，请重新启动 MP".into());
        }
        let mut runtime = self.tun.lock().unwrap();
        stop_child_locked(&self.home, &mut runtime);
        storage::write_private_file(&config_path, yaml.as_bytes())?;
        let validation = Command::new(&core_bin)
            .arg("-d")
            .arg(&core_data)
            .arg("-f")
            .arg(&config_path)
            .arg("-t")
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|error| format!("无法校验 TUN 配置: {error}"))?;
        if !validation.status.success() {
            return Err(format!(
                "内核配置校验失败：{}",
                summarize_output(&validation)
            ));
        }

        let log_path = self.home.join("core.log");
        let log = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&log_path)
            .map_err(|error| format!("无法写入 TUN 日志: {error}"))?;
        let stderr_log = log
            .try_clone()
            .map_err(|error| format!("无法准备 TUN 日志: {error}"))?;
        let mut command = Command::new(&core_bin);
        command
            .arg("-d")
            .arg(&core_data)
            .arg("-f")
            .arg(&config_path)
            .current_dir(self.home.join("bin"))
            .stdin(Stdio::null())
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(stderr_log))
            .creation_flags(CREATE_NO_WINDOW);
        let mut child = command
            .spawn()
            .map_err(|error| format!("启动 TUN 内核失败: {error}"))?;
        let job = match Job::new_kill_on_close().and_then(|job| {
            job.assign(&child)?;
            Ok(job)
        }) {
            Ok(job) => job,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        };
        let pid = child.id();
        if let Err(error) = storage::write_private_file(
            &self.home.join("tun.pid"),
            format!("{pid}\n").as_bytes(),
        ) {
            let _ = job;
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        runtime.child = Some(child);
        runtime.job = Some(job);
        Ok(TunStartData { pid })
    }
}

fn stop_child_locked(home: &Path, runtime: &mut TunRuntime) {
    if let Some(job) = runtime.job.take() {
        job.terminate();
    }
    if let Some(mut child) = runtime.child.take() {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(50));
                }
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
            }
        }
    }
    let _ = fs::remove_file(home.join("tun.pid"));
}

fn reset_runtime_files(home: &Path) {
    for name in ["config.yaml", "core.log", "tun.pid"] {
        let _ = fs::remove_file(home.join(name));
    }
    let core = home.join("core");
    let _ = fs::remove_file(core.join("cache.db"));
    if let Ok(entries) = fs::read_dir(core.join("proxies")) {
        for entry in entries.flatten() {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn summarize_output(output: &std::process::Output) -> String {
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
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
        .map(|line| line.chars().take(240).collect::<String>())
        .collect();
    if useful.is_empty() {
        useful = lines
            .iter()
            .rev()
            .take(3)
            .rev()
            .map(|line| line.chars().take(240).collect::<String>())
            .collect();
    }
    useful.dedup();
    useful.join("\n").chars().take(900).collect()
}

fn read_log(home: &Path, max_lines: usize) -> LogData {
    let max_lines = max_lines.clamp(1, MAX_LOG_LINES);
    let Ok(mut file) = fs::File::open(home.join("core.log")) else {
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
    LogData {
        lines: collected.into_iter().map(str::to_string).collect(),
    }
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
    build_config(store)
}

// ---------------------------------------------------------------------------
// helper.rs 调用的入口
// ---------------------------------------------------------------------------

pub fn start_tun(
    _resources_dir: &Path,
    data_dir: &Path,
    app_pid: u32,
    store: &AppStore,
) -> Result<u32, String> {
    let endpoint = ensure_helper(data_dir, app_pid)?;
    let data = send_request(
        &endpoint,
        &Request::StartTun {
            app_pid,
            store: Box::new(store.clone()),
        },
    )?;
    let pid = data
        .get("pid")
        .and_then(Value::as_u64)
        .ok_or_else(|| "管理员助手没有返回内核 PID".to_string())?;
    u32::try_from(pid).map_err(|_| "管理员助手返回的 PID 无效".into())
}

pub fn stop_tun(_resources_dir: &Path, data_dir: &Path) -> Result<(), String> {
    let Some(endpoint) = read_endpoint(data_dir) else {
        return Ok(());
    };
    match send_request(&endpoint, &Request::StopTun) {
        Ok(_) => Ok(()),
        Err(error) if is_connect_failure(&error) => {
            // 助手已退出时它的 Job Object 句柄也已关闭，TUN 内核会被系统结束。
            let _ = fs::remove_file(endpoint_path(data_dir));
            Ok(())
        }
        Err(error) => {
            let _ = fs::remove_file(endpoint_path(data_dir));
            Err(format!("停止 TUN 内核失败：{error}"))
        }
    }
}

pub fn tun_logs(
    _resources_dir: &Path,
    data_dir: &Path,
    max_lines: usize,
) -> Result<Vec<String>, String> {
    let Some(endpoint) = read_endpoint(data_dir) else {
        return Ok(Vec::new());
    };
    let data = match send_request(&endpoint, &Request::ReadLog { max_lines }) {
        Ok(data) => data,
        Err(error) if is_connect_failure(&error) => {
            let _ = fs::remove_file(endpoint_path(data_dir));
            return Ok(Vec::new());
        }
        Err(error) => return Err(error),
    };
    Ok(data
        .get("lines")
        .and_then(Value::as_array)
        .map(|lines| {
            lines
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default())
}

pub fn clear_runtime(_resources_dir: &Path, data_dir: &Path) -> Result<(), String> {
    let Some(endpoint) = read_endpoint(data_dir) else {
        return Ok(());
    };
    match send_request(&endpoint, &Request::ResetRuntime) {
        Ok(_) => Ok(()),
        Err(error) if is_connect_failure(&error) => Ok(()),
        Err(error) => Err(error),
    }
}

pub fn apply_system_proxy(
    _resources_dir: &Path,
    _data_dir: &Path,
    _services: &[String],
    port: u16,
    bypass: &[String],
) -> Result<(), String> {
    crate::winproxy::apply(port, bypass)
}

pub fn restore_system_proxy(
    _resources_dir: &Path,
    _data_dir: &Path,
    snapshot: &crate::sysproxy::ProxySnapshot,
) -> Result<(), String> {
    let state = snapshot
        .windows
        .as_ref()
        .ok_or_else(|| "系统代理快照缺少 Windows 设置".to_string())?;
    crate::winproxy::restore(state)
}

pub fn disable_system_proxy(
    _resources_dir: &Path,
    _data_dir: &Path,
    _services: &[String],
) -> Result<(), String> {
    crate::winproxy::disable()
}
