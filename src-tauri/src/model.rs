use serde::{Deserialize, Serialize};

pub const CORE_VERSION: &str = "1.19.36";
pub const STORE_VERSION: u32 = 1;
pub const MIN_SUBSCRIPTION_INTERVAL_MIN: u32 = 15;
pub const MAX_SUBSCRIPTION_INTERVAL_MIN: u32 = 10080;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct AppSettings {
    pub theme: String,
    pub mixed_port: u16,
    pub controller_port: u16,
    pub allow_lan: bool,
    pub ipv6: bool,
    pub mode: String,
    pub system_proxy_enabled: bool,
    pub system_proxy_bypass: Vec<String>,
    pub tun_enabled: bool,
    pub tun_stack: String,
    pub tun_auto_route: bool,
    pub tun_auto_detect_interface: bool,
    pub tun_strict_route: bool,
    pub tun_dns_hijack: bool,
    pub tun_mtu: u16,
    pub dns_enable: bool,
    pub dns_mode: String,
    pub dns_ipv6: bool,
    pub fake_ip_range: String,
    pub nameservers: Vec<String>,
    pub default_nameservers: Vec<String>,
    pub test_url: String,
    pub log_level: String,
    pub sniffing: bool,
    pub find_process: bool,
    pub close_to_tray: bool,
    pub auto_launch: bool,
    pub launch_minimized: bool,
    pub custom_rules: Vec<String>,
    pub subscription_interval_min: u32,
    pub controller_secret: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            mixed_port: 7897,
            controller_port: 19090,
            allow_lan: false,
            ipv6: true,
            mode: "rule".into(),
            system_proxy_enabled: false,
            system_proxy_bypass: vec![
                "localhost".into(),
                "127.0.0.1".into(),
                "*.local".into(),
                "10.0.0.0/8".into(),
                "172.16.0.0/12".into(),
                "192.168.0.0/16".into(),
                "<local>".into(),
            ],
            tun_enabled: false,
            tun_stack: "gvisor".into(),
            tun_auto_route: true,
            tun_auto_detect_interface: true,
            tun_strict_route: false,
            tun_dns_hijack: true,
            tun_mtu: 9000,
            dns_enable: true,
            dns_mode: "fake-ip".into(),
            dns_ipv6: false,
            fake_ip_range: "198.18.0.1/16".into(),
            nameservers: vec![
                "https://dns.alidns.com/dns-query".into(),
                "https://doh.pub/dns-query".into(),
            ],
            default_nameservers: vec!["223.5.5.5".into(), "119.29.29.29".into()],
            test_url: "https://www.gstatic.com/generate_204".into(),
            log_level: "info".into(),
            sniffing: true,
            find_process: true,
            close_to_tray: true,
            auto_launch: false,
            launch_minimized: false,
            custom_rules: Vec::new(),
            subscription_interval_min: 720,
            controller_secret: String::new(),
        }
    }
}

impl AppSettings {
    pub fn validate(&self) -> Result<(), String> {
        if !(1024..=65535).contains(&self.mixed_port) {
            return Err("混合端口必须在 1024 到 65535 之间".into());
        }
        if !(1024..=65535).contains(&self.controller_port) {
            return Err("控制端口必须在 1024 到 65535 之间".into());
        }
        if self.mixed_port == self.controller_port {
            return Err("混合端口不能与控制端口相同".into());
        }
        if !["rule", "global", "direct"].contains(&self.mode.as_str()) {
            return Err("未知的代理模式".into());
        }
        if !["system", "light", "dark"].contains(&self.theme.as_str()) {
            return Err("未知的外观主题".into());
        }
        if !["gvisor", "system", "mixed"].contains(&self.tun_stack.as_str()) {
            return Err("TUN 协议栈必须是 gvisor、system 或 mixed".into());
        }
        if !["fake-ip", "redir-host"].contains(&self.dns_mode.as_str()) {
            return Err("DNS 模式必须是 fake-ip 或 redir-host".into());
        }
        if !["debug", "info", "warning", "error", "silent"].contains(&self.log_level.as_str()) {
            return Err("未知的日志等级".into());
        }
        if !(1280..=9000).contains(&self.tun_mtu) {
            return Err("TUN MTU 必须在 1280 到 9000 之间".into());
        }
        if !(MIN_SUBSCRIPTION_INTERVAL_MIN..=MAX_SUBSCRIPTION_INTERVAL_MIN)
            .contains(&self.subscription_interval_min)
        {
            return Err("订阅更新间隔必须在 15 到 10080 分钟之间".into());
        }
        if self.controller_secret.trim().is_empty() {
            return Err("控制端口密钥不能为空".into());
        }
        if self.controller_secret.chars().any(|c| c.is_whitespace()) {
            return Err("控制端口密钥不能包含空白字符".into());
        }
        if !(self.test_url.starts_with("http://") || self.test_url.starts_with("https://")) {
            return Err("测速地址必须以 http:// 或 https:// 开头".into());
        }
        if self.test_url.chars().any(|c| c.is_whitespace()) {
            return Err("测速地址不能包含空白字符".into());
        }
        if self.tun_enabled && !self.dns_enable {
            return Err("TUN 模式需要开启 DNS".into());
        }
        if self.dns_enable {
            if self.nameservers.is_empty() {
                return Err("DNS 服务器不能为空".into());
            }
            if self.default_nameservers.is_empty() {
                return Err("默认 DNS 服务器不能为空".into());
            }
            for server in self.nameservers.iter().chain(self.default_nameservers.iter()) {
                if server.trim().is_empty() || server.chars().any(|c| c.is_whitespace()) {
                    return Err("DNS 服务器地址不能为空或包含空白字符".into());
                }
            }
        }
        for domain in &self.system_proxy_bypass {
            if domain.trim().is_empty() || domain.chars().any(|c| c == '\n' || c == '\r') {
                return Err("代理绕过列表包含无效条目".into());
            }
        }
        if !is_ipv4_cidr(&self.fake_ip_range) && self.dns_mode == "fake-ip" {
            return Err("Fake IP 范围必须是有效的 IPv4 CIDR，例如 198.18.0.1/16".into());
        }
        normalize_custom_rules(&self.custom_rules)?;
        Ok(())
    }
}

fn is_ipv4_cidr(value: &str) -> bool {
    let Some((addr, prefix)) = value.split_once('/') else {
        return false;
    };
    if addr.parse::<std::net::Ipv4Addr>().is_err() {
        return false;
    }
    matches!(prefix.parse::<u8>(), Ok(0..=32))
}

pub fn normalize_custom_rules(lines: &[String]) -> Result<Vec<String>, String> {
    let mut rules = Vec::new();
    for raw in lines {
        for piece in raw.lines() {
            let line = piece.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.chars().count() > 2048 {
                return Err("自定义规则中有超过 2048 个字符的行".into());
            }
            if line.chars().any(|c| c.is_control()) {
                return Err("自定义规则不能包含控制字符".into());
            }
            if line
                .split(',')
                .next()
                .map(|kind| kind.trim().eq_ignore_ascii_case("MATCH"))
                .unwrap_or(false)
            {
                return Err("自定义规则不能包含 MATCH，最终兜底规则由应用维护".into());
            }
            if !line.contains(',') {
                return Err(format!("规则格式无效：{line}"));
            }
            rules.push(line.to_string());
        }
    }
    Ok(rules)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Subscription {
    pub id: String,
    pub name: String,
    pub url: String,
    pub enabled: bool,
    pub auto_update: bool,
    pub update_interval_min: Option<u32>,
    pub created_at: u64,
    pub updated_at: Option<u64>,
    pub node_count: Option<usize>,
    pub upload: Option<u64>,
    pub download: Option<u64>,
    pub total: Option<u64>,
    pub expires_at: Option<u64>,
}

impl Default for Subscription {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            url: String::new(),
            enabled: true,
            auto_update: true,
            update_interval_min: None,
            created_at: 0,
            updated_at: None,
            node_count: None,
            upload: None,
            download: None,
            total: None,
            expires_at: None,
        }
    }
}

impl Subscription {
    pub fn effective_interval_min(&self, global: u32) -> u32 {
        self.update_interval_min.unwrap_or(global)
    }

    pub fn validate(&self) -> Result<(), String> {
        if let Some(minutes) = self.update_interval_min {
            if !(MIN_SUBSCRIPTION_INTERVAL_MIN..=MAX_SUBSCRIPTION_INTERVAL_MIN).contains(&minutes) {
                return Err(format!(
                    "订阅「{}」的更新间隔必须在 15 到 10080 分钟之间",
                    self.name
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct AppStore {
    pub version: u32,
    pub settings: AppSettings,
    pub subscriptions: Vec<Subscription>,
}

impl Default for AppStore {
    fn default() -> Self {
        Self {
            version: STORE_VERSION,
            settings: AppSettings::default(),
            subscriptions: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CoreSnapshot {
    pub status: String,
    pub version: Option<String>,
    pub pid: Option<u32>,
    pub message: Option<String>,
    pub privileged: bool,
}

impl Default for CoreSnapshot {
    fn default() -> Self {
        Self {
            status: "stopped".into(),
            version: None,
            pid: None,
            message: None,
            privileged: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bootstrap {
    pub store: AppStore,
    pub core: CoreSnapshot,
    pub app_version: String,
    pub data_dir: String,
    pub platform: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct SubscriptionPreview {
    pub upload: Option<u64>,
    pub download: Option<u64>,
    pub total: Option<u64>,
    pub expires_at: Option<u64>,
    pub updated_at: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupFile {
    pub app: String,
    pub version: u32,
    pub store: AppStore,
}
