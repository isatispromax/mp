//! Windows 系统代理：按用户写入 WinINet 注册表设置，并通知正在运行的
//! WinINet 客户端重新加载代理配置。
//!
//! 纯转换逻辑（代理字符串、绕过列表、快照序列化）不依赖 Win32 API，
//! 因此在 macOS/Linux 上也能被单元测试覆盖；真正的注册表读写只在
//! `cfg(target_os = "windows")` 下编译。

#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use serde::{Deserialize, Serialize};

/// WinINet 当前用户代理设置所在的注册表路径。
pub const INTERNET_SETTINGS_KEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings";

/// 开启系统代理前捕获的原始 WinINet 设置。`None` 表示该值原本不存在，
/// 恢复时需要删除而不是写成空值。
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct WindowsProxyState {
    pub proxy_enable: Option<u32>,
    pub proxy_server: Option<String>,
    pub proxy_override: Option<String>,
    pub auto_config_url: Option<String>,
    pub auto_detect: Option<u32>,
}

/// 生成 WinINet 的 `ProxyServer` 值。HTTP 与 HTTPS 都指向本地混合端口。
///
/// 不要追加 `socks=`：Chromium 把它当作"其余所有流量"的兜底并按 SOCKS4 理解，
/// 而 WebSocket（ws/wss）连接会优先使用这个兜底代理。SOCKS4 不能把域名交给
/// 代理解析，客户端只能先用系统 DNS 解析再连接 IP，在 DNS 被污染的网络上就会
/// 连到错误地址（ChatGPT/Codex 桌面端因此报"无法连接网络"）。只写 `http=` 与
/// `https=` 时 WebSocket 走 HTTPS 代理，域名由内核远程解析。
pub fn manual_proxy_value(port: u16) -> String {
    format!("http=127.0.0.1:{port};https=127.0.0.1:{port}")
}

/// 生成 WinINET 的 `ProxyOverride` 值（分号分隔）。WinINET 不支持分号
/// 转义，因此含分号的条目会被拒绝，而不是悄悄拆成两条。
pub fn bypass_value(entries: &[String]) -> Result<String, String> {
    let mut normalized = Vec::new();
    for entry in entries {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.chars().any(|c| c.is_control()) {
            return Err("系统代理绕过列表包含控制字符".into());
        }
        if trimmed.contains(';') {
            return Err("系统代理绕过列表条目不能包含分号".into());
        }
        normalized.push(trimmed);
    }
    Ok(normalized.join(";"))
}

/// 把 WinINET 设置的读取结果转换成一次快照。
#[cfg(target_os = "windows")]
mod imp {
    use super::*;
    use crate::sysproxy::ProxySnapshot;
    use std::io;
    use windows_sys::Win32::Networking::WinInet::{
        InternetSetOptionW, INTERNET_OPTION_REFRESH, INTERNET_OPTION_SETTINGS_CHANGED,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
    };
    use winreg::enums::*;
    use winreg::types::FromRegValue;
    use winreg::RegKey;

    const PROXY_ENABLE: &str = "ProxyEnable";
    const PROXY_SERVER: &str = "ProxyServer";
    const PROXY_OVERRIDE: &str = "ProxyOverride";
    const AUTO_CONFIG_URL: &str = "AutoConfigURL";
    const AUTO_DETECT: &str = "AutoDetect";

    fn open_key(access: u32) -> Result<RegKey, String> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        hkcu.open_subkey_with_flags(INTERNET_SETTINGS_KEY, access)
            .map_err(|error| format!("无法打开系统代理注册表设置: {error}"))
    }

    fn is_missing(error: &io::Error) -> bool {
        error.kind() == io::ErrorKind::NotFound || error.raw_os_error() == Some(2)
    }

    fn read_optional<T>(
        key: &RegKey,
        name: &str,
        convert: impl Fn(&winreg::RegValue) -> Result<T, String>,
    ) -> Result<Option<T>, String> {
        match key.get_raw_value(name) {
            Ok(value) => convert(&value).map(Some),
            Err(error) if is_missing(&error) => Ok(None),
            Err(error) => Err(format!("读取注册表值 {name} 失败: {error}")),
        }
    }

    fn read_dword(key: &RegKey, name: &str) -> Result<Option<u32>, String> {
        read_optional(key, name, |value| {
            if value.vtype != REG_DWORD || value.bytes.len() < 4 {
                return Err(format!("注册表值 {name} 不是有效的 DWORD"));
            }
            Ok(u32::from_le_bytes([
                value.bytes[0],
                value.bytes[1],
                value.bytes[2],
                value.bytes[3],
            ]))
        })
    }

    fn read_string(key: &RegKey, name: &str) -> Result<Option<String>, String> {
        read_optional(key, name, |value| {
            String::from_reg_value(value).map_err(|error| format!("注册表值 {name} 不是有效的字符串: {error}"))
        })
    }

    fn write_dword(key: &RegKey, name: &str, value: u32) -> Result<(), String> {
        key.set_value(name, &value)
            .map_err(|error| format!("写入注册表值 {name} 失败: {error}"))
    }

    fn write_string(key: &RegKey, name: &str, value: &str) -> Result<(), String> {
        key.set_value(name, &value.to_string())
            .map_err(|error| format!("写入注册表值 {name} 失败: {error}"))
    }

    fn delete_value(key: &RegKey, name: &str) -> Result<(), String> {
        match key.delete_value(name) {
            Ok(()) => Ok(()),
            Err(error) if is_missing(&error) => Ok(()),
            Err(error) => Err(format!("删除注册表值 {name} 失败: {error}")),
        }
    }

    fn restore_optional_dword(key: &RegKey, name: &str, value: Option<u32>) -> Result<(), String> {
        match value {
            Some(value) => write_dword(key, name, value),
            None => delete_value(key, name),
        }
    }

    fn restore_optional_string(key: &RegKey, name: &str, value: Option<&str>) -> Result<(), String> {
        match value {
            Some(value) => write_string(key, name, value),
            None => delete_value(key, name),
        }
    }

    /// 通知 WinINet 及顶层窗口代理设置已变化。注册表是事实来源，通知失败
    /// 不会回滚已写入的设置；新启动的进程本来就会重新读取注册表。
    fn refresh() {
        let mut setting: Vec<u16> = INTERNET_SETTINGS_KEY
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut result: usize = 0;
        unsafe {
            InternetSetOptionW(
                std::ptr::null(),
                INTERNET_OPTION_SETTINGS_CHANGED,
                std::ptr::null(),
                0,
            );
            InternetSetOptionW(std::ptr::null(), INTERNET_OPTION_REFRESH, std::ptr::null(), 0);
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                0,
                setting.as_mut_ptr() as isize,
                SMTO_ABORTIFHUNG,
                2000,
                &mut result,
            );
        }
    }

    pub fn snapshot() -> Result<WindowsProxyState, String> {
        let key = open_key(KEY_READ)?;
        Ok(WindowsProxyState {
            proxy_enable: read_dword(&key, PROXY_ENABLE)?,
            proxy_server: read_string(&key, PROXY_SERVER)?,
            proxy_override: read_string(&key, PROXY_OVERRIDE)?,
            auto_config_url: read_string(&key, AUTO_CONFIG_URL)?,
            auto_detect: read_dword(&key, AUTO_DETECT)?,
        })
    }

    pub fn snapshot_for_store() -> Result<ProxySnapshot, String> {
        Ok(ProxySnapshot {
            services: Vec::new(),
            windows: Some(snapshot()?),
        })
    }

    pub fn apply(port: u16, bypass: &[String]) -> Result<(), String> {
        if port == 0 {
            return Err("混合端口无效".into());
        }
        let override_value = bypass_value(bypass)?;
        let key = open_key(KEY_READ | KEY_WRITE)?;
        write_string(&key, PROXY_SERVER, &manual_proxy_value(port))?;
        if override_value.is_empty() {
            delete_value(&key, PROXY_OVERRIDE)?;
        } else {
            write_string(&key, PROXY_OVERRIDE, &override_value)?;
        }
        // PAC 脚本优先级高于手动代理，开启手动代理前必须移除。
        delete_value(&key, AUTO_CONFIG_URL)?;
        write_dword(&key, AUTO_DETECT, 0)?;
        write_dword(&key, PROXY_ENABLE, 1)?;
        refresh();
        Ok(())
    }

    pub fn restore(state: &WindowsProxyState) -> Result<(), String> {
        let key = open_key(KEY_READ | KEY_WRITE)?;
        restore_optional_dword(&key, PROXY_ENABLE, state.proxy_enable)?;
        restore_optional_string(&key, PROXY_SERVER, state.proxy_server.as_deref())?;
        restore_optional_string(&key, PROXY_OVERRIDE, state.proxy_override.as_deref())?;
        restore_optional_string(&key, AUTO_CONFIG_URL, state.auto_config_url.as_deref())?;
        restore_optional_dword(&key, AUTO_DETECT, state.auto_detect)?;
        refresh();
        Ok(())
    }

    /// 没有快照时（例如快照文件被删除）的兜底关闭。
    pub fn disable() -> Result<(), String> {
        let key = open_key(KEY_READ | KEY_WRITE)?;
        write_dword(&key, PROXY_ENABLE, 0)?;
        delete_value(&key, AUTO_CONFIG_URL)?;
        write_dword(&key, AUTO_DETECT, 0)?;
        refresh();
        Ok(())
    }
}

#[cfg(target_os = "windows")]
pub use imp::{apply, disable, restore, snapshot_for_store};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sysproxy::ProxySnapshot;

    #[test]
    fn manual_proxy_maps_http_and_https_without_socks_fallback() {
        // 不能带 socks=：Chromium 会把 WebSocket 交给它（按 SOCKS4）并本地解析域名。
        assert_eq!(
            manual_proxy_value(7897),
            "http=127.0.0.1:7897;https=127.0.0.1:7897"
        );
    }

    #[test]
    fn bypass_entries_are_trimmed_and_semicolon_joined() {
        let entries = vec![
            " localhost ".into(),
            "".into(),
            "*.local".into(),
            "<local>".into(),
        ];
        assert_eq!(
            bypass_value(&entries).unwrap(),
            "localhost;*.local;<local>"
        );
        assert_eq!(bypass_value(&[]).unwrap(), "");
    }

    #[test]
    fn bypass_rejects_semicolons_and_control_characters() {
        assert!(bypass_value(&["localhost;evil".into()]).is_err());
        assert!(bypass_value(&["bad\nentry".into()]).is_err());
    }

    #[test]
    fn snapshot_round_trips_inside_proxy_snapshot() {
        let snapshot = ProxySnapshot {
            services: Vec::new(),
            windows: Some(WindowsProxyState {
                proxy_enable: Some(1),
                proxy_server: Some("http=127.0.0.1:8080".into()),
                proxy_override: Some("localhost;<local>".into()),
                auto_config_url: Some("http://wpad.example/proxy.pac".into()),
                auto_detect: Some(1),
            }),
        };
        let json = serde_json::to_string(&snapshot).unwrap();
        assert!(json.contains("\"windows\""));
        let decoded: ProxySnapshot = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, snapshot);
    }

    #[test]
    fn snapshot_absent_windows_block_deserializes() {
        let decoded: ProxySnapshot =
            serde_json::from_str(r#"{"services":[]}"#).unwrap();
        assert!(decoded.windows.is_none());
    }
}
