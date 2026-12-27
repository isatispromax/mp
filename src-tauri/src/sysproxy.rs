//! System proxy takeover for macOS.
//!
//! Only enabled network services attached to a hardware port are read or
//! changed. VPN and app-created virtual services are excluded by intersecting
//! `-listnetworkserviceorder` with the devices reported by
//! `-listallhardwareports`.
//!
//! The command shells are thin wrappers. Parsing, validation, shell quoting
//! and script generation are pure functions, so they compile and can be tested
//! on every platform without touching the host's network settings.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::collections::HashSet;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};

#[cfg(target_os = "macos")]
use std::process::Command;

/// One proxy protocol's configuration for a single network service.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProxySetting {
    pub enabled: bool,
    pub server: String,
    pub port: u16,
    pub authenticated: bool,
    pub username: String,
}

/// Proxy state captured from one physical network service.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ServiceProxySnapshot {
    pub service: String,
    pub web: ProxySetting,
    pub secure_web: ProxySetting,
    pub socks: ProxySetting,
    pub bypass: Vec<String>,
}

/// Complete pre-change state. [`apply`] returns it and [`restore`] accepts it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProxySnapshot {
    pub services: Vec<ServiceProxySnapshot>,
}

const NETWORKSETUP: &str = "/usr/sbin/networksetup";
const SCRIPT_PREAMBLE: &str = "#!/bin/sh\nset -eu\n";
const ADMIN_CANCELLED: &str = "已取消管理员授权，系统代理设置未修改";
#[cfg(target_os = "macos")]
const NO_PHYSICAL_SERVICE: &str = "未找到已启用的物理网络服务，无法读取或修改系统代理";
#[cfg(not(target_os = "macos"))]
const UNSUPPORTED_PLATFORM: &str = "系统代理设置仅支持 macOS";
#[cfg(target_os = "macos")]
const OSASCRIPT: &str = "/usr/bin/osascript";

const APPLY_PROXY_COMMANDS: [(&str, &str); 3] = [
    ("-setwebproxy", "-setwebproxystate"),
    ("-setsecurewebproxy", "-setsecurewebproxystate"),
    ("-setsocksfirewallproxy", "-setsocksfirewallproxystate"),
];

// ---------------------------------------------------------------------------
// Validation and pure script generation
// ---------------------------------------------------------------------------

fn validate_apply_target(host: &str, port: u16) -> Result<(), String> {
    let loopback = host == "127.0.0.1" || host.eq_ignore_ascii_case("localhost");
    if !loopback {
        return Err(format!(
            "代理主机必须是回环地址 127.0.0.1 或 localhost，收到 {host:?}"
        ));
    }
    if !(1024..=65535).contains(&port) {
        return Err(format!("代理端口必须在 1024 到 65535 之间，收到 {port}"));
    }
    Ok(())
}

/// Quote one argument for `/bin/sh` using single quotes. Single quotes inside
/// the value are closed, escaped and reopened, so every other character stays
/// literal.
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn refusal_script(reason: &str) -> String {
    format!(
        "{SCRIPT_PREAMBLE}/bin/echo {} >&2\nexit 1\n",
        shell_quote(reason)
    )
}

fn bypass_command(service: &str, bypass: &[String], clear_when_empty: bool) -> String {
    if bypass.is_empty() && !clear_when_empty {
        return String::new();
    }
    let mut line = format!(
        "{NETWORKSETUP} -setproxybypassdomains {}",
        shell_quote(service)
    );
    if bypass.is_empty() {
        // networksetup's documented sentinel for an empty bypass list.
        line.push_str(" 'Empty'");
    } else {
        for domain in bypass {
            line.push(' ');
            line.push_str(&shell_quote(domain));
        }
    }
    line.push('\n');
    line
}

/// Build the privileged shell script that enables HTTP, HTTPS and SOCKS
/// proxies on `services`.
///
/// The script reads nothing and contains no snapshot step. Every
/// caller-supplied value is single-quoted. An invalid host or port yields a
/// script that only reports the error and exits non-zero, so callers that run
/// this script directly still cannot apply an unsafe target.
pub fn apply_script(services: &[String], host: &str, port: u16, bypass: &[String]) -> String {
    if let Err(reason) = validate_apply_target(host, port) {
        return refusal_script(&reason);
    }

    let host_arg = shell_quote(host);
    let port_arg = shell_quote(&port.to_string());
    let mut script = String::from(SCRIPT_PREAMBLE);
    for service in services {
        let service_arg = shell_quote(service);
        for (setter, state) in APPLY_PROXY_COMMANDS {
            script.push_str(&format!(
                "{NETWORKSETUP} {setter} {service_arg} {host_arg} {port_arg}\n"
            ));
            script.push_str(&format!("{NETWORKSETUP} {state} {service_arg} on\n"));
        }
        script.push_str(&bypass_command(service, bypass, true));
    }
    script
}

fn original_is_restorable(setting: &ProxySetting) -> bool {
    setting.enabled
        && !setting.authenticated
        && !setting.server.trim().is_empty()
        && setting.port != 0
}

/// Build the privileged shell script that puts every captured proxy back.
///
/// Disabled originals are switched off. Enabled, unauthenticated originals
/// with a server and a non-zero port get their server and port back, then are
/// switched on. Authenticated originals (macOS never discloses the password),
/// enabled entries with an empty server, and enabled entries with port 0 are
/// switched off without inventing credentials. Bypass domains are always
/// restored; an empty captured list is cleared with networksetup's `Empty`
/// sentinel.
pub fn restore_script(snapshot: &ProxySnapshot) -> String {
    let mut script = String::from(SCRIPT_PREAMBLE);
    for service in &snapshot.services {
        let service_arg = shell_quote(&service.service);
        for (setter, state, setting) in [
            ("-setwebproxy", "-setwebproxystate", &service.web),
            (
                "-setsecurewebproxy",
                "-setsecurewebproxystate",
                &service.secure_web,
            ),
            (
                "-setsocksfirewallproxy",
                "-setsocksfirewallproxystate",
                &service.socks,
            ),
        ] {
            if original_is_restorable(setting) {
                let server_arg = shell_quote(setting.server.trim());
                let port_arg = shell_quote(&setting.port.to_string());
                script.push_str(&format!(
                    "{NETWORKSETUP} {setter} {service_arg} {server_arg} {port_arg}\n"
                ));
                script.push_str(&format!("{NETWORKSETUP} {state} {service_arg} on\n"));
            } else {
                script.push_str(&format!("{NETWORKSETUP} {state} {service_arg} off\n"));
            }
        }
        script.push_str(&bypass_command(&service.service, &service.bypass, true));
    }
    script
}

/// Build the exact AppleScript passed to `osascript -e`.
///
/// The UTF-8 script travels as standard base64. Base64 never contains a double
/// quote, backslash, single quote, or `$`, so the only AppleScript and shell
/// literal delimiters are the fixed ones below. User text is never parsed as
/// either language.
fn admin_applescript(script: &str) -> String {
    let encoded = STANDARD.encode(script.as_bytes());
    format!(
        "do shell script \"/usr/bin/printf '%s' '{encoded}' | /usr/bin/base64 -D | /bin/sh\" with administrator privileges"
    )
}

fn admin_error_message(stderr: &str, exit_code: Option<i32>) -> String {
    let stderr = stderr.trim();
    let lower = stderr.to_lowercase();
    if lower.contains("user canceled")
        || lower.contains("user cancelled")
        || stderr.contains("(-128)")
    {
        return ADMIN_CANCELLED.to_string();
    }
    if stderr.is_empty() {
        return match exit_code {
            Some(code) => format!("执行管理员脚本失败（退出码 {code}）"),
            None => "执行管理员脚本失败".to_string(),
        };
    }
    format!("执行管理员脚本失败：{stderr}")
}

// ---------------------------------------------------------------------------
// Pure parsers for networksetup output
// ---------------------------------------------------------------------------

fn parse_hardware_port_devices(output: &str) -> HashSet<String> {
    let mut devices = HashSet::new();
    let mut expect_device = false;
    for raw in output.lines() {
        let line = raw.trim();
        if line.is_empty() {
            expect_device = false;
            continue;
        }
        // Anything after the VLAN section is user-created, not a hardware port.
        if line.chars().all(|c| c == '=') || line.eq_ignore_ascii_case("VLAN Configurations") {
            break;
        }
        if let Some(port) = line.strip_prefix("Hardware Port:") {
            expect_device = !port.trim().is_empty();
            continue;
        }
        if let Some(device) = line.strip_prefix("Device:") {
            let device = device.trim();
            if expect_device && !device.is_empty() {
                devices.insert(device.to_string());
            }
            expect_device = false;
            continue;
        }
        expect_device = false;
    }
    devices
}

/// Parse `(N) ServiceName`, `(*) ServiceName` and the `(* N)` / `(N*)`
/// variants. Returns the service name and whether it is disabled.
fn parse_service_header(line: &str) -> Option<(String, bool)> {
    let rest = line.trim().strip_prefix('(')?;
    let (marker, after) = rest.split_once(')')?;
    let name = after.trim();
    if name.is_empty() {
        return None;
    }
    let mut has_marker = false;
    let mut disabled = false;
    for ch in marker.chars() {
        match ch {
            '*' => {
                disabled = true;
                has_marker = true;
            }
            c if c.is_ascii_digit() => has_marker = true,
            c if c.is_whitespace() => {}
            _ => return None,
        }
    }
    if !has_marker {
        return None;
    }
    Some((name.to_string(), disabled))
}

/// Parse the parenthesized second line of a service-order entry. Both
/// `(Hardware Port: ..., Device: ...)` and the older `(Device: ...)` form are
/// accepted. An empty device (VPN, app-created tunnel) returns `None`.
fn parse_service_device_line(line: &str) -> Option<String> {
    let inner = line.trim().strip_prefix('(')?.strip_suffix(')')?;
    let (_, device) = inner.rsplit_once("Device:")?;
    let device = device.split(',').next().unwrap_or(device).trim();
    if device.is_empty() {
        None
    } else {
        Some(device.to_string())
    }
}

#[derive(Debug, PartialEq)]
struct ServiceEntry {
    name: String,
    device: String,
    enabled: bool,
}

fn parse_service_order(output: &str) -> Vec<ServiceEntry> {
    let lines: Vec<&str> = output.lines().collect();
    let mut entries = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let Some((name, disabled)) = parse_service_header(lines[index].trim()) else {
            index += 1;
            continue;
        };
        let mut next = index + 1;
        while next < lines.len() && lines[next].trim().is_empty() {
            next += 1;
        }
        if next < lines.len() {
            if let Some(device) = parse_service_device_line(lines[next]) {
                entries.push(ServiceEntry {
                    name,
                    device,
                    enabled: !disabled,
                });
                index = next + 1;
                continue;
            }
        }
        index += 1;
    }
    entries
}

/// Intersect enabled services with the devices that `-listallhardwareports`
/// reports as hardware ports. Service display names are never consulted.
fn parse_physical_services(hardware_ports: &str, service_order: &str) -> Vec<String> {
    let hardware_devices = parse_hardware_port_devices(hardware_ports);
    let mut seen = HashSet::new();
    parse_service_order(service_order)
        .into_iter()
        .filter(|entry| entry.enabled && hardware_devices.contains(&entry.device))
        .filter(|entry| seen.insert(entry.name.clone()))
        .map(|entry| entry.name)
        .collect()
}

fn parse_marker_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "yes" | "true" | "on" => Some(true),
        "0" | "no" | "false" | "off" => Some(false),
        _ => None,
    }
}

fn parse_port(value: &str) -> Result<u16, String> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(0);
    }
    value
        .parse::<u16>()
        .map_err(|_| format!("无效的端口号 {value:?}"))
}

/// Parse `-getwebproxy` / `-getsecurewebproxy` / `-getsocksfirewallproxy`.
///
/// Current macOS prints `Enabled: Yes|No` and `Authenticated Proxy Enabled:
/// 0|1`. The format in the integration contract (`Enabled: 1`, `Authenticated:`
/// and `Username:`) is accepted as well. The password line is deliberately
/// ignored and never stored.
fn parse_proxy_setting(output: &str) -> Result<ProxySetting, String> {
    let mut setting = ProxySetting {
        enabled: false,
        server: String::new(),
        port: 0,
        authenticated: false,
        username: String::new(),
    };
    let mut recognised = 0usize;
    for line in output.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match key.trim().to_ascii_lowercase().as_str() {
            "enabled" => {
                setting.enabled = parse_marker_bool(value)
                    .ok_or_else(|| format!("无效的 Enabled 值 {value:?}"))?;
                recognised += 1;
            }
            "server" => {
                setting.server = value.to_string();
                recognised += 1;
            }
            "port" => {
                setting.port = parse_port(value)?;
                recognised += 1;
            }
            "authenticated" | "authenticated proxy enabled" => {
                setting.authenticated = parse_marker_bool(value)
                    .ok_or_else(|| format!("无效的认证标记 {value:?}"))?;
                recognised += 1;
            }
            "username" => {
                setting.username = value.to_string();
                recognised += 1;
            }
            "password" => {}
            _ => {}
        }
    }
    if recognised == 0 {
        return Err(format!("无法识别的代理配置输出：{:?}", output.trim()));
    }
    Ok(setting)
}

fn is_no_bypass_message(line: &str) -> bool {
    let lower = line.to_lowercase();
    lower.contains("bypass domain")
        && (lower.contains("aren't any")
            || lower.contains("no bypass")
            || lower.contains("are no"))
}

fn parse_bypass_domains(output: &str) -> Vec<String> {
    output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter(|line| !is_no_bypass_message(line))
        .map(ToOwned::to_owned)
        .collect()
}

// ---------------------------------------------------------------------------
// macOS command wrappers
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
fn run_networksetup(args: &[&str]) -> Result<String, String> {
    let output = Command::new(NETWORKSETUP)
        .args(args)
        .output()
        .map_err(|error| format!("无法执行 {NETWORKSETUP}：{error}"))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let detail = if stderr.trim().is_empty() {
        stdout.trim()
    } else {
        stderr.trim()
    };
    Err(format!(
        "{NETWORKSETUP} {} 失败（{}）：{detail}",
        args.first().copied().unwrap_or(""),
        output.status
    ))
}

/// List enabled network services backed by a hardware-port device, in the
/// order macOS reports them. Returns an error when there is no such service.
#[cfg(target_os = "macos")]
pub fn list_physical_services() -> Result<Vec<String>, String> {
    let hardware = run_networksetup(&["-listallhardwareports"])?;
    let order = run_networksetup(&["-listnetworkserviceorder"])?;
    let services = parse_physical_services(&hardware, &order);
    if services.is_empty() {
        return Err(NO_PHYSICAL_SERVICE.to_string());
    }
    Ok(services)
}

#[cfg(not(target_os = "macos"))]
pub fn list_physical_services() -> Result<Vec<String>, String> {
    Err(UNSUPPORTED_PLATFORM.to_string())
}

#[cfg(target_os = "macos")]
fn read_proxy_setting(service: &str, getter: &str) -> Result<ProxySetting, String> {
    let output = run_networksetup(&[getter, service])
        .map_err(|error| format!("读取服务 {service:?} 的代理设置失败：{error}"))?;
    parse_proxy_setting(&output)
        .map_err(|error| format!("解析服务 {service:?} 的 {getter} 输出失败：{error}"))
}

#[cfg(target_os = "macos")]
fn read_bypass_domains(service: &str) -> Result<Vec<String>, String> {
    let output = run_networksetup(&["-getproxybypassdomains", service])
        .map_err(|error| format!("读取服务 {service:?} 的绕过域名失败：{error}"))?;
    Ok(parse_bypass_domains(&output))
}

/// Read the current proxy settings for every enabled physical service.
#[cfg(target_os = "macos")]
pub fn snapshot() -> Result<ProxySnapshot, String> {
    let services = list_physical_services()?;
    let mut snapshots = Vec::with_capacity(services.len());
    for service in services {
        let web = read_proxy_setting(&service, "-getwebproxy")?;
        let secure_web = read_proxy_setting(&service, "-getsecurewebproxy")?;
        let socks = read_proxy_setting(&service, "-getsocksfirewallproxy")?;
        let bypass = read_bypass_domains(&service)?;
        snapshots.push(ServiceProxySnapshot {
            service,
            web,
            secure_web,
            socks,
            bypass,
        });
    }
    Ok(ProxySnapshot {
        services: snapshots,
    })
}

#[cfg(not(target_os = "macos"))]
pub fn snapshot() -> Result<ProxySnapshot, String> {
    Err(UNSUPPORTED_PLATFORM.to_string())
}

/// Validate the target, snapshot every enabled physical service, then turn on
/// HTTP, HTTPS and SOCKS proxies pointing at `host:port`.
///
/// Mutations run as root through [`run_admin_script`]. The returned snapshot
/// is the state from before the change, which is what [`restore`] expects. No
/// mutation happens when validation, the snapshot, or the authorization fails.
pub fn apply(host: &str, port: u16, bypass: &[String]) -> Result<ProxySnapshot, String> {
    validate_apply_target(host, port)?;
    apply_platform(host, port, bypass)
}

#[cfg(target_os = "macos")]
fn apply_platform(host: &str, port: u16, bypass: &[String]) -> Result<ProxySnapshot, String> {
    let original = snapshot()?;
    let services: Vec<String> = original
        .services
        .iter()
        .map(|service| service.service.clone())
        .collect();
    let script = apply_script(&services, host, port, bypass);
    run_admin_script(&script)?;
    Ok(original)
}

#[cfg(not(target_os = "macos"))]
fn apply_platform(_host: &str, _port: u16, _bypass: &[String]) -> Result<ProxySnapshot, String> {
    Err(UNSUPPORTED_PLATFORM.to_string())
}

/// Restore the proxy settings captured by [`snapshot`] or returned by [`apply`].
#[cfg(target_os = "macos")]
pub fn restore(snapshot: &ProxySnapshot) -> Result<(), String> {
    if snapshot.services.is_empty() {
        return Ok(());
    }
    let script = restore_script(snapshot);
    run_admin_script(&script).map(|_| ())
}

#[cfg(not(target_os = "macos"))]
pub fn restore(_snapshot: &ProxySnapshot) -> Result<(), String> {
    Err(UNSUPPORTED_PLATFORM.to_string())
}

/// Run `script` as root with `osascript`'s `do shell script ... with
/// administrator privileges`.
///
/// The script is base64-encoded and decoded through `/usr/bin/base64 -D`
/// piped to `/bin/sh`, so no user text is ever interpolated into AppleScript
/// or shell source. On failure the message carries stderr; a canceled
/// authorization dialog (AppleScript error -128) maps to a clear Chinese
/// message containing "已取消管理员授权".
#[cfg(target_os = "macos")]
pub fn run_admin_script(script: &str) -> Result<String, String> {
    let applescript = admin_applescript(script);
    let output = Command::new(OSASCRIPT)
        .arg("-e")
        .arg(&applescript)
        .output()
        .map_err(|error| format!("无法执行 {OSASCRIPT}：{error}"))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_string());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(admin_error_message(&stderr, output.status.code()))
}

#[cfg(not(target_os = "macos"))]
pub fn run_admin_script(_script: &str) -> Result<String, String> {
    Err(UNSUPPORTED_PLATFORM.to_string())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::io::Write;
    #[cfg(unix)]
    use std::process::Stdio;

    const HARDWARE_PORTS: &str = "\
Hardware Port: Wi-Fi
Device: en0
Ethernet Address: aa:bb:cc:dd:ee:ff

Hardware Port: Thunderbolt Bridge
Device: bridge0
Ethernet Address: 02:00:00:00:00:00

Hardware Port: USB 10/100/1000 LAN
Device: en5
Ethernet Address: 11:22:33:44:55:66

VLAN Configurations
===================
Hardware Port: Office VLAN
Device: vlan0
Ethernet Address: 00:11:22:33:44:55
";

    // Shape copied from real macOS `-listnetworkserviceorder` output, with
    // localized service names, virtual services and disabled entries added.
    const SERVICE_ORDER: &str = "\
An asterisk (*) denotes that a network service is disabled.
(1) 无线局域网
(Hardware Port: Wi-Fi, Device: en0)

(2) 公司 VPN
(Hardware Port: io.tailscale.ipn.macsys, Device: )

(3) Tailscale
(Hardware Port: io.tailscale.ipn.macsys, Device: utun6)

(* 4) 已停用的网卡
(Hardware Port: USB 10/100/1000 LAN, Device: en5)

(5) Thunderbolt Bridge
(Hardware Port: Thunderbolt Bridge, Device: bridge0)

(6) Wi-Fi
(Hardware Port: Fake, Device: utun3)

(7) USB 网卡
(Hardware Port: USB 10/100/1000 LAN, Device: en5)

(8) 旧格式设备行
(Device: en0)

(*) 蓝牙共享
(Hardware Port: Bluetooth PAN, Device: en0)
";

    fn empty_setting() -> ProxySetting {
        ProxySetting {
            enabled: false,
            server: String::new(),
            port: 0,
            authenticated: false,
            username: String::new(),
        }
    }

    fn sample_service() -> ServiceProxySnapshot {
        ServiceProxySnapshot {
            service: "My 'Wi-Fi' Service".to_string(),
            web: ProxySetting {
                enabled: true,
                server: "proxy.example".to_string(),
                port: 8080,
                authenticated: false,
                username: String::new(),
            },
            secure_web: empty_setting(),
            socks: ProxySetting {
                enabled: true,
                server: "socks.example".to_string(),
                port: 1080,
                authenticated: true,
                username: "bob".to_string(),
            },
            bypass: vec![
                "localhost".to_string(),
                "*.local".to_string(),
                "weird 'domain' with spaces".to_string(),
            ],
        }
    }

    fn snapshot_with(service: ServiceProxySnapshot) -> ProxySnapshot {
        ProxySnapshot {
            services: vec![service],
        }
    }

    fn has_line(script: &str, expected: &str) -> bool {
        script.lines().any(|line| line == expected)
    }

    #[test]
    fn hardware_port_devices_are_collected_before_the_vlan_section() {
        let devices = parse_hardware_port_devices(HARDWARE_PORTS);
        assert!(devices.contains("en0"));
        assert!(devices.contains("bridge0"));
        assert!(devices.contains("en5"));
        assert!(!devices.contains("vlan0"));

        let empty = parse_hardware_port_devices("VLAN Configurations\n===================\nDevice: en0\n");
        assert!(empty.is_empty());
    }

    #[test]
    fn service_headers_handle_disabled_markers_of_every_layout() {
        assert_eq!(
            parse_service_header("(1) Wi-Fi"),
            Some(("Wi-Fi".to_string(), false))
        );
        assert_eq!(
            parse_service_header("(12) 公司 VPN（旧）"),
            Some(("公司 VPN（旧）".to_string(), false))
        );
        assert_eq!(
            parse_service_header("(4) My (VPN) Service"),
            Some(("My (VPN) Service".to_string(), false))
        );
        for disabled in ["(*) Disabled Thing", "(* 3) Disabled Thing", "(*3) Disabled Thing", "(3*) Disabled Thing"] {
            assert_eq!(
                parse_service_header(disabled),
                Some(("Disabled Thing".to_string(), true)),
                "{disabled:?}"
            );
        }
        assert_eq!(
            parse_service_header("(Hardware Port: Wi-Fi, Device: en0)"),
            None
        );
        assert_eq!(
            parse_service_header("An asterisk (*) denotes that a network service is disabled."),
            None
        );
        assert_eq!(parse_service_header("(1)"), None);
        assert_eq!(parse_service_header("not a service"), None);
    }

    #[test]
    fn service_device_lines_accept_both_formats_and_reject_empty_devices() {
        assert_eq!(
            parse_service_device_line("(Hardware Port: Wi-Fi, Device: en0)"),
            Some("en0".to_string())
        );
        assert_eq!(
            parse_service_device_line("(Device: en0)"),
            Some("en0".to_string())
        );
        assert_eq!(
            parse_service_device_line("(Hardware Port: Comma, Inc., Device: en9)"),
            Some("en9".to_string())
        );
        assert_eq!(
            parse_service_device_line("(Hardware Port: io.tailscale.ipn.macsys, Device: )"),
            None
        );
        assert_eq!(parse_service_device_line("garbage"), None);
    }

    #[test]
    fn only_enabled_services_on_hardware_devices_are_selected() {
        let services = parse_physical_services(HARDWARE_PORTS, SERVICE_ORDER);
        assert_eq!(
            services,
            vec![
                "无线局域网".to_string(),
                "Thunderbolt Bridge".to_string(),
                "USB 网卡".to_string(),
                "旧格式设备行".to_string(),
            ]
        );
        // Disabled services, VPNs and app tunnels are excluded, even when
        // their display names look physical.
        assert!(!services.iter().any(|name| name == "已停用的网卡"));
        assert!(!services.iter().any(|name| name == "公司 VPN"));
        assert!(!services.iter().any(|name| name == "Tailscale"));
        assert!(!services.iter().any(|name| name == "Wi-Fi"));
        assert!(!services.iter().any(|name| name == "蓝牙共享"));
    }

    #[test]
    fn virtual_only_service_order_yields_no_physical_services() {
        let order = "\
An asterisk (*) denotes that a network service is disabled.
(1) Tailscale
(Hardware Port: io.tailscale.ipn.macsys, Device: )

(2) MyVPN
(Hardware Port: com.example.vpn, Device: utun4)
";
        assert!(parse_physical_services(HARDWARE_PORTS, order).is_empty());
        assert!(parse_physical_services("", "").is_empty());
        assert!(parse_physical_services(HARDWARE_PORTS, "").is_empty());
    }

    #[test]
    fn parses_real_macos_disabled_proxy_output() {
        let setting = parse_proxy_setting(
            "Enabled: No\nServer: \nPort: 0\nAuthenticated Proxy Enabled: 0\n",
        )
        .unwrap();
        assert_eq!(setting, empty_setting());
    }

    #[test]
    fn parses_real_macos_enabled_proxy_output() {
        let setting = parse_proxy_setting(
            "Enabled: Yes\nServer: 127.0.0.1\nPort: 8866\nAuthenticated Proxy Enabled: 0\n",
        )
        .unwrap();
        assert_eq!(
            setting,
            ProxySetting {
                enabled: true,
                server: "127.0.0.1".to_string(),
                port: 8866,
                authenticated: false,
                username: String::new(),
            }
        );
    }

    #[test]
    fn parses_real_macos_authenticated_proxy_output() {
        let setting = parse_proxy_setting(
            "Enabled: Yes\nServer: proxy.corp.example\nPort: 8080\nAuthenticated Proxy Enabled: 1\n",
        )
        .unwrap();
        assert!(setting.enabled);
        assert!(setting.authenticated);
        assert_eq!(setting.server, "proxy.corp.example");
        assert_eq!(setting.port, 8080);
        // Current macOS does not print the username in this output.
        assert_eq!(setting.username, "");
    }

    #[test]
    fn parses_brief_format_with_numeric_flags_and_username() {
        let setting = parse_proxy_setting(
            "Enabled: 1\nServer: proxy.example\nPort: 3128\nAuthenticated: 1\nUsername: alice\nPassword: hunter2\n",
        )
        .unwrap();
        assert_eq!(
            setting,
            ProxySetting {
                enabled: true,
                server: "proxy.example".to_string(),
                port: 3128,
                authenticated: true,
                username: "alice".to_string(),
            }
        );
        assert!(!format!("{setting:?}").contains("hunter2"));
    }

    #[test]
    fn rejects_unrecognised_or_malformed_proxy_output() {
        assert!(parse_proxy_setting("usage: networksetup -getwebproxy\n").is_err());
        assert!(parse_proxy_setting("").is_err());
        assert!(parse_proxy_setting("Enabled: maybe\n").is_err());
        assert!(parse_proxy_setting("Port: 99999\n").is_err());
        assert!(parse_proxy_setting("Authenticated Proxy Enabled: 2\n").is_err());
    }

    #[test]
    fn parses_bypass_domains_and_no_domain_messages() {
        assert_eq!(
            parse_bypass_domains("There aren't any bypass domains set on Wi-Fi.\n"),
            Vec::<String>::new()
        );
        assert_eq!(
            parse_bypass_domains("There are no bypass domains set on Wi-Fi."),
            Vec::<String>::new()
        );
        assert_eq!(
            parse_bypass_domains("localhost\r\n127.0.0.1\n\n*.local\n169.254.0.0/16\n"),
            vec![
                "localhost".to_string(),
                "127.0.0.1".to_string(),
                "*.local".to_string(),
                "169.254.0.0/16".to_string(),
            ]
        );
    }

    #[test]
    fn shell_quote_handles_spaces_and_single_quotes() {
        assert_eq!(shell_quote("plain"), "'plain'");
        assert_eq!(shell_quote("My Wi-Fi"), "'My Wi-Fi'");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
        assert_eq!(shell_quote("a b'c"), r"'a b'\''c'");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(
            shell_quote("My 'Wi-Fi' Service"),
            r"'My '\''Wi-Fi'\'' Service'"
        );
    }

    #[cfg(unix)]
    #[test]
    fn shell_quote_round_trips_through_real_sh() {
        let values = [
            "",
            "plain",
            "with spaces",
            "single'quote",
            "two '' quotes",
            "$(printf INJECTED)",
            "`printf INJECTED`",
            "line1\nline2",
            "中文 ' 值",
            "semi; colon | pipe & amp > redirect",
        ];
        for value in values {
            let command = format!("set -- {}; printf '%s' \"$1\"", shell_quote(value));
            let output = std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg(command)
                .output()
                .unwrap();
            assert!(output.status.success(), "value {value:?}");
            assert_eq!(
                String::from_utf8(output.stdout).unwrap(),
                value,
                "value {value:?} did not survive shell quoting"
            );
        }
    }

    #[cfg(unix)]
    fn assert_valid_shell_syntax(script: &str) {
        let mut child = std::process::Command::new("/bin/sh")
            .arg("-n")
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(script.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "invalid shell syntax: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn apply_target_validation_accepts_loopback_and_privileged_ports() {
        for host in ["127.0.0.1", "localhost", "LOCALHOST"] {
            assert!(validate_apply_target(host, 1024).is_ok(), "{host:?}");
            assert!(validate_apply_target(host, 7897).is_ok(), "{host:?}");
            assert!(validate_apply_target(host, 65535).is_ok(), "{host:?}");
        }
    }

    #[test]
    fn apply_target_validation_rejects_non_loopback_hosts() {
        for host in [
            "",
            "0.0.0.0",
            "::1",
            "192.168.1.10",
            "127.0.0.2",
            "example.com",
            "localhost.evil.example",
            "localhost ",
            " 127.0.0.1",
            "localhost\n; rm -rf /",
        ] {
            assert!(
                validate_apply_target(host, 7897).is_err(),
                "host {host:?} should be rejected"
            );
        }
    }

    #[test]
    fn apply_target_validation_rejects_out_of_range_ports() {
        for port in [0u16, 1, 80, 1023] {
            assert!(
                validate_apply_target("127.0.0.1", port).is_err(),
                "port {port} should be rejected"
            );
        }
        for port in [1024u16, 7897, 65535] {
            assert!(
                validate_apply_target("127.0.0.1", port).is_ok(),
                "port {port} should be accepted"
            );
        }
    }

    #[test]
    fn apply_rejects_invalid_targets_before_running_any_command() {
        // Validation is the first step, so these calls never prompt or read
        // the host's network configuration.
        let error = apply("192.168.1.10", 7897, &[]).unwrap_err();
        assert!(error.contains("127.0.0.1"));
        assert!(apply("127.0.0.1", 1023, &[]).is_err());
        assert!(apply("localhost", 0, &[]).is_err());
    }

    #[test]
    fn apply_script_emits_quoted_mutations_for_all_three_proxies() {
        let service = vec!["My 'Wi-Fi' Service".to_string()];
        let bypass = vec![
            "localhost".to_string(),
            "*.local".to_string(),
            "weird 'domain' with spaces".to_string(),
        ];
        let script = apply_script(&service, "127.0.0.1", 7897, &bypass);

        assert!(script.starts_with(SCRIPT_PREAMBLE));
        assert!(has_line(
            &script,
            r"/usr/sbin/networksetup -setwebproxy 'My '\''Wi-Fi'\'' Service' '127.0.0.1' '7897'"
        ));
        assert!(has_line(
            &script,
            r"/usr/sbin/networksetup -setsecurewebproxy 'My '\''Wi-Fi'\'' Service' '127.0.0.1' '7897'"
        ));
        assert!(has_line(
            &script,
            r"/usr/sbin/networksetup -setsocksfirewallproxy 'My '\''Wi-Fi'\'' Service' '127.0.0.1' '7897'"
        ));
        assert!(has_line(
            &script,
            r"/usr/sbin/networksetup -setwebproxystate 'My '\''Wi-Fi'\'' Service' on"
        ));
        assert!(has_line(
            &script,
            r"/usr/sbin/networksetup -setsecurewebproxystate 'My '\''Wi-Fi'\'' Service' on"
        ));
        assert!(has_line(
            &script,
            r"/usr/sbin/networksetup -setsocksfirewallproxystate 'My '\''Wi-Fi'\'' Service' on"
        ));
        assert!(has_line(
            &script,
            r"/usr/sbin/networksetup -setproxybypassdomains 'My '\''Wi-Fi'\'' Service' 'localhost' '*.local' 'weird '\''domain'\'' with spaces'"
        ));
        assert!(!script.contains("-getwebproxy"));
        assert!(!script.contains("-getsecurewebproxy"));
        assert!(!script.contains("-getsocksfirewallproxy"));
        assert!(!script.contains("-getproxybypassdomains"));
        assert!(!script.contains("snapshot"));
        assert_eq!(script.lines().count(), 2 + 6 + 1);
        #[cfg(unix)]
        assert_valid_shell_syntax(&script);
    }

    #[test]
    fn apply_script_clears_bypass_when_the_list_is_empty() {
        let script = apply_script(&["Wi-Fi".to_string()], "localhost", 1024, &[]);
        assert!(has_line(
            &script,
            "/usr/sbin/networksetup -setproxybypassdomains 'Wi-Fi' 'Empty'"
        ));
        assert!(has_line(
            &script,
            "/usr/sbin/networksetup -setwebproxy 'Wi-Fi' 'localhost' '1024'"
        ));
    }

    #[test]
    fn apply_script_keeps_untrusted_values_inside_single_quoted_words() {
        let name = "Wi-Fi'; touch /tmp/pwned; echo '";
        let domain = "x'; rm -rf /; echo '";
        let script = apply_script(
            &[name.to_string()],
            "127.0.0.1",
            7897,
            &[domain.to_string()],
        );
        let lines: Vec<&str> = script.lines().collect();
        assert_eq!(lines[0], "#!/bin/sh");
        assert_eq!(lines[1], "set -eu");
        for line in &lines[2..] {
            assert!(
                line.starts_with("/usr/sbin/networksetup "),
                "unexpected command line: {line}"
            );
        }
        assert_eq!(lines.len(), 2 + 6 + 1);
        assert!(script.contains(r"'Wi-Fi'\''; touch /tmp/pwned; echo '\'''"));
        assert!(script.contains(r"'x'\''; rm -rf /; echo '\'''"));
        assert!(!script.lines().any(|line| line.trim_start().starts_with("touch ")));
        assert!(!script.lines().any(|line| line.trim_start().starts_with("rm ")));
        #[cfg(unix)]
        {
            assert_valid_shell_syntax(&script);
            let restore = restore_script(&snapshot_with(ServiceProxySnapshot {
                service: name.to_string(),
                web: ProxySetting {
                    enabled: true,
                    server: "old'; echo '".to_string(),
                    port: 8080,
                    authenticated: false,
                    username: String::new(),
                },
                secure_web: empty_setting(),
                socks: empty_setting(),
                bypass: vec![domain.to_string()],
            }));
            assert_valid_shell_syntax(&restore);
        }
    }

    #[test]
    fn apply_script_refuses_invalid_targets() {
        for (host, port) in [("192.168.1.10", 7897u16), ("127.0.0.1", 80u16), ("127.0.0.1", 1023u16)] {
            let script = apply_script(&["Wi-Fi".to_string()], host, port, &[]);
            assert!(!script.contains("-setwebproxy"), "{host}:{port}");
            assert!(!script.contains(NETWORKSETUP), "{host}:{port}");
            assert!(script.contains("exit 1"), "{host}:{port}");
            #[cfg(unix)]
            {
                assert_valid_shell_syntax(&script);
                let output = std::process::Command::new("/bin/sh")
                    .arg("-c")
                    .arg(&script)
                    .output()
                    .unwrap();
                assert_eq!(output.status.code(), Some(1));
                assert!(!output.stderr.is_empty());
            }
        }
    }

    #[test]
    fn restore_script_restores_plain_originals_and_switches_rest_off() {
        let snapshot = snapshot_with(sample_service());
        let script = restore_script(&snapshot);

        assert!(script.starts_with(SCRIPT_PREAMBLE));
        assert!(has_line(
            &script,
            r"/usr/sbin/networksetup -setwebproxy 'My '\''Wi-Fi'\'' Service' 'proxy.example' '8080'"
        ));
        assert!(has_line(
            &script,
            r"/usr/sbin/networksetup -setwebproxystate 'My '\''Wi-Fi'\'' Service' on"
        ));
        // secure_web was disabled: switch off, never invent a server.
        assert!(has_line(
            &script,
            r"/usr/sbin/networksetup -setsecurewebproxystate 'My '\''Wi-Fi'\'' Service' off"
        ));
        assert!(!script.contains("-setsecurewebproxy '"));
        // socks required authentication: switch off, never fabricate credentials.
        assert!(has_line(
            &script,
            r"/usr/sbin/networksetup -setsocksfirewallproxystate 'My '\''Wi-Fi'\'' Service' off"
        ));
        assert!(!script.contains("-setsocksfirewallproxy '"));
        assert!(!script.contains("bob"));
        assert!(!script.contains("socks.example"));
        assert!(has_line(
            &script,
            r"/usr/sbin/networksetup -setproxybypassdomains 'My '\''Wi-Fi'\'' Service' 'localhost' '*.local' 'weird '\''domain'\'' with spaces'"
        ));
        assert!(!script.contains("-getwebproxy"));
        #[cfg(unix)]
        assert_valid_shell_syntax(&script);
    }

    #[test]
    fn restore_script_turns_off_authenticated_empty_server_and_zero_port_originals() {
        let service = ServiceProxySnapshot {
            service: "Wi-Fi".to_string(),
            web: ProxySetting {
                enabled: true,
                server: "corp.example".to_string(),
                port: 8080,
                authenticated: true,
                username: "alice".to_string(),
            },
            secure_web: ProxySetting {
                enabled: true,
                server: "   ".to_string(),
                port: 8443,
                authenticated: false,
                username: String::new(),
            },
            socks: ProxySetting {
                enabled: true,
                server: "socks.example".to_string(),
                port: 0,
                authenticated: false,
                username: String::new(),
            },
            bypass: Vec::new(),
        };
        let script = restore_script(&snapshot_with(service));

        assert!(has_line(
            &script,
            "/usr/sbin/networksetup -setwebproxystate 'Wi-Fi' off"
        ));
        assert!(has_line(
            &script,
            "/usr/sbin/networksetup -setsecurewebproxystate 'Wi-Fi' off"
        ));
        assert!(has_line(
            &script,
            "/usr/sbin/networksetup -setsocksfirewallproxystate 'Wi-Fi' off"
        ));
        assert!(!script.contains("-setwebproxy '"));
        assert!(!script.contains("-setsecurewebproxy '"));
        assert!(!script.contains("-setsocksfirewallproxy '"));
        assert!(!script.contains("corp.example"));
        assert!(!script.contains("socks.example"));
        assert!(!script.contains("alice"));
        assert!(!script.contains("Password"));
        assert!(!script.contains("password"));
        assert!(has_line(
            &script,
            "/usr/sbin/networksetup -setproxybypassdomains 'Wi-Fi' 'Empty'"
        ));
        assert_eq!(script.lines().count(), 2 + 4);
    }

    #[test]
    fn restore_script_allows_original_ports_below_1024() {
        let service = ServiceProxySnapshot {
            service: "Wi-Fi".to_string(),
            web: ProxySetting {
                enabled: true,
                server: "legacy.example".to_string(),
                port: 80,
                authenticated: false,
                username: String::new(),
            },
            secure_web: empty_setting(),
            socks: empty_setting(),
            bypass: Vec::new(),
        };
        let script = restore_script(&snapshot_with(service));
        assert!(has_line(
            &script,
            "/usr/sbin/networksetup -setwebproxy 'Wi-Fi' 'legacy.example' '80'"
        ));
        assert!(has_line(
            &script,
            "/usr/sbin/networksetup -setwebproxystate 'Wi-Fi' on"
        ));
    }

    #[test]
    fn restore_script_handles_multiple_services_and_disabled_originals() {
        let snapshot = ProxySnapshot {
            services: vec![
                ServiceProxySnapshot {
                    service: "Wi-Fi".to_string(),
                    web: ProxySetting {
                        enabled: true,
                        server: "proxy.example".to_string(),
                        port: 8080,
                        authenticated: false,
                        username: String::new(),
                    },
                    secure_web: empty_setting(),
                    socks: empty_setting(),
                    bypass: vec!["localhost".to_string()],
                },
                ServiceProxySnapshot {
                    service: "USB 'LAN' 2".to_string(),
                    web: empty_setting(),
                    secure_web: empty_setting(),
                    socks: empty_setting(),
                    bypass: Vec::new(),
                },
            ],
        };
        let script = restore_script(&snapshot);
        assert!(has_line(
            &script,
            "/usr/sbin/networksetup -setproxybypassdomains 'Wi-Fi' 'localhost'"
        ));
        assert!(has_line(
            &script,
            r"/usr/sbin/networksetup -setwebproxystate 'USB '\''LAN'\'' 2' off"
        ));
        assert!(has_line(
            &script,
            r"/usr/sbin/networksetup -setproxybypassdomains 'USB '\''LAN'\'' 2' 'Empty'"
        ));
        assert_eq!(script.matches("-setwebproxystate ").count(), 2);
        #[cfg(unix)]
        assert_valid_shell_syntax(&script);
    }

    #[test]
    fn admin_applescript_base64_encodes_the_script_without_escaping_bugs() {
        let script = "#!/bin/sh\n/bin/echo \"double 'single' \\$(not-run) 中文\" `id` $HOME\n";
        let applescript = admin_applescript(script);

        assert!(applescript.starts_with("do shell script \""));
        assert!(applescript.ends_with("\" with administrator privileges"));
        assert!(applescript.contains("| /usr/bin/base64 -D | /bin/sh"));
        assert!(applescript.contains("/usr/bin/printf"));
        // Only the two AppleScript literal delimiters survive.
        assert_eq!(applescript.matches('"').count(), 2);
        assert_eq!(applescript.matches('\\').count(), 0);
        // User text never appears raw in AppleScript or shell source.
        assert!(!applescript.contains("not-run"));
        assert!(!applescript.contains("`id`"));
        assert!(!applescript.contains("$HOME"));
        assert!(!applescript.contains("中文"));

        let start_marker = "printf '%s' '";
        let start = applescript.find(start_marker).unwrap() + start_marker.len();
        let end_marker = "' | /usr/bin/base64 -D | /bin/sh";
        let end = start + applescript[start..].find(end_marker).unwrap();
        let encoded = &applescript[start..end];
        assert!(
            encoded
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=')),
            "unexpected character in base64 payload: {encoded}"
        );
        let decoded = STANDARD.decode(encoded).unwrap();
        assert_eq!(String::from_utf8(decoded).unwrap(), script);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn admin_applescript_pipeline_runs_through_real_osascript_without_privileges() {
        let script = "#!/bin/sh\n/bin/echo \"double 'single' \\$(not-run) 中文\"\n";
        let applescript = admin_applescript(script);
        // Drop only the privilege request so the test never shows a dialog.
        let without_admin = applescript
            .strip_suffix(" with administrator privileges")
            .unwrap();
        let output = std::process::Command::new("/usr/bin/osascript")
            .arg("-e")
            .arg(without_admin)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "osascript failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert_eq!(stdout.trim_end_matches(['\n', '\r']), "double 'single' $(not-run) 中文");
    }

    #[test]
    fn admin_errors_preserve_stderr_and_map_cancellation() {
        // Actual stderr shape observed from osascript on a Chinese macOS.
        let localized = admin_error_message("0:17: execution error: 用户已取消。 (-128)\n", Some(1));
        assert!(localized.contains("已取消管理员授权"), "{localized}");

        let english = admin_error_message("execution error: User canceled. (-128)", Some(1));
        assert!(english.contains("已取消管理员授权"), "{english}");

        let other = admin_error_message(
            "execution error: ** Error: Command requires admin privileges. (14)",
            Some(1),
        );
        assert!(other.contains("Command requires admin privileges."), "{other}");
        assert!(!other.contains("已取消管理员授权"), "{other}");

        let empty = admin_error_message("   \n", Some(14));
        assert!(empty.contains("14"), "{empty}");
        assert!(!empty.contains("已取消管理员授权"), "{empty}");
    }

    #[test]
    fn snapshot_types_round_trip_through_camel_case_json() {
        let snapshot = snapshot_with(sample_service());
        let json = serde_json::to_string(&snapshot).unwrap();
        assert!(json.contains("\"secureWeb\""));
        assert!(json.contains("\"bypass\""));
        assert!(!json.contains("secure_web"));
        let decoded: ProxySnapshot = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, snapshot);

        let service_json = serde_json::to_string(&snapshot.services[0]).unwrap();
        let service: ServiceProxySnapshot = serde_json::from_str(&service_json).unwrap();
        assert_eq!(service, snapshot.services[0]);
    }

    #[test]
    fn empty_restore_script_is_only_a_preamble() {
        let script = restore_script(&ProxySnapshot { services: vec![] });
        assert_eq!(script, SCRIPT_PREAMBLE);
    }
}
