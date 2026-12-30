use crate::model::{normalize_custom_rules, AppSettings, AppStore, CORE_VERSION};
use rand::RngCore;
use serde_json::{json, Map, Value};

const PRIVATE_RULES: &[&str] = &[
    "DOMAIN-SUFFIX,local,DIRECT",
    "DOMAIN,localhost,DIRECT",
    "IP-CIDR,127.0.0.0/8,DIRECT,no-resolve",
    "IP-CIDR,10.0.0.0/8,DIRECT,no-resolve",
    "IP-CIDR,172.16.0.0/12,DIRECT,no-resolve",
    "IP-CIDR,192.168.0.0/16,DIRECT,no-resolve",
    "IP-CIDR,100.64.0.0/10,DIRECT,no-resolve",
    "IP-CIDR,169.254.0.0/16,DIRECT,no-resolve",
    "IP-CIDR6,::1/128,DIRECT,no-resolve",
    "GEOSITE,private,DIRECT",
];

const FAKE_IP_FILTER: &[&str] = &[
    "*.lan",
    "*.local",
    "+.local",
    "localhost.ptlogin2.qq.com",
    "+.msftconnecttest.com",
    "+.msftncsi.com",
    "time.*.com",
    "ntp.*.com",
    "+.pool.ntp.org",
];

pub fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::thread_rng().fill_bytes(&mut buf);
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn new_subscription_id() -> String {
    format!("sub_{}", random_hex(4))
}

pub fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn config_differs_for_engine(old: &AppSettings, new: &AppSettings) -> bool {
    let mut a = old.clone();
    let mut b = new.clone();
    for settings in [&mut a, &mut b] {
        settings.theme.clear();
        settings.close_to_tray = false;
        settings.auto_launch = false;
        settings.launch_minimized = false;
    }
    a != b
}

pub fn build_config(store: &AppStore) -> Result<String, String> {
    let settings = &store.settings;
    settings.validate()?;
    let custom_rules = normalize_custom_rules(&settings.custom_rules)?;
    let enabled_subscriptions: Vec<_> = store
        .subscriptions
        .iter()
        .filter(|sub| sub.enabled)
        .collect();

    let mut root = Map::new();
    root.insert("mixed-port".into(), json!(settings.mixed_port));
    root.insert("allow-lan".into(), json!(settings.allow_lan));
    root.insert(
        "bind-address".into(),
        json!(if settings.allow_lan { "*" } else { "127.0.0.1" }),
    );
    root.insert("mode".into(), json!(settings.mode));
    root.insert("log-level".into(), json!(settings.log_level));
    root.insert("ipv6".into(), json!(settings.ipv6));
    root.insert("unified-delay".into(), json!(true));
    root.insert("tcp-concurrent".into(), json!(true));
    root.insert(
        "find-process-mode".into(),
        json!(if settings.find_process { "strict" } else { "off" }),
    );
    root.insert("geodata-mode".into(), json!(false));
    root.insert("geo-auto-update".into(), json!(false));
    root.insert(
        "external-controller".into(),
        json!(format!("127.0.0.1:{}", settings.controller_port)),
    );
    root.insert("secret".into(), json!(settings.controller_secret));
    root.insert(
        "external-controller-cors".into(),
        json!({"allow-origins": ["*"], "allow-private-network": true}),
    );
    root.insert(
        "profile".into(),
        json!({"store-selected": true, "store-fake-ip": true}),
    );
    root.insert("ipv6".into(), json!(settings.ipv6));
    root.insert("dns".into(), build_dns(settings));
    root.insert("tun".into(), build_tun(settings));
    root.insert("sniffer".into(), build_sniffer(settings));

    let provider_ids: Vec<String> = enabled_subscriptions
        .iter()
        .map(|sub| sub.id.clone())
        .collect();

    if !enabled_subscriptions.is_empty() {
        let mut providers = Map::new();
        for sub in &enabled_subscriptions {
            sub.validate()?;
            let interval_min =
                sub.effective_interval_min(settings.subscription_interval_min);
            let mut provider = Map::new();
            provider.insert("type".into(), json!("http"));
            provider.insert("url".into(), json!(sub.url));
            provider.insert("path".into(), json!(format!("./proxies/{}.yaml", sub.id)));
            if sub.auto_update {
                provider.insert(
                    "interval".into(),
                    json!(interval_min * 60),
                );
            }
            provider.insert("proxy".into(), json!("DIRECT"));
            provider.insert(
                "header".into(),
                json!({"User-Agent": ["clash.meta", format!("mihomo/{CORE_VERSION}")]}),
            );
            provider.insert(
                "health-check".into(),
                json!({
                    "enable": true,
                    "lazy": true,
                    "url": settings.test_url,
                    "interval": 300,
                    "timeout": 5000
                }),
            );
            provider.insert(
                "override".into(),
                json!({
                    "udp": true,
                    "proxy-name": [{
                        "pattern": "^[^@]+@([^.]+).*$",
                        "target": "$1"
                    }],
                    "additional-prefix": format!("[{}] ", sub.name.trim())
                }),
            );
            providers.insert(sub.id.clone(), Value::Object(provider));
        }

        root.insert("proxy-providers".into(), Value::Object(providers));

        let mut groups = Vec::new();
        groups.push(json!({
            "name": "Proxy",
            "type": "select",
            "proxies": ["Auto", "Fallback", "Balance"],
            "use": provider_ids
        }));
        groups.push(json!({
            "name": "Auto",
            "type": "url-test",
            "use": provider_ids,
            "url": settings.test_url,
            "interval": 300,
            "timeout": 5000,
            "tolerance": 50
        }));
        groups.push(json!({
            "name": "Fallback",
            "type": "fallback",
            "use": provider_ids,
            "url": settings.test_url,
            "interval": 300,
            "timeout": 5000
        }));
        groups.push(json!({
            "name": "Balance",
            "type": "load-balance",
            "strategy": "consistent-hashing",
            "use": provider_ids,
            "url": settings.test_url,
            "interval": 300,
            "timeout": 5000
        }));
        root.insert("proxy-groups".into(), Value::Array(groups));
    }

    let mut rules: Vec<String> = PRIVATE_RULES.iter().map(|s| s.to_string()).collect();
    rules.extend(custom_rules);
    if enabled_subscriptions.is_empty() {
        rules.push("MATCH,DIRECT".into());
    } else {
        rules.push("GEOSITE,cn,DIRECT".into());
        rules.push("GEOIP,CN,DIRECT".into());
        rules.push("MATCH,Proxy".into());
    }
    root.insert("rules".into(), json!(rules));

    let yaml = serde_yaml_ng::to_string(&Value::Object(root))
        .map_err(|e| format!("生成内核配置失败: {e}"))?;
    Ok(format!("# Generated by MP. Changes are overwritten on restart.\n{yaml}"))
}

fn build_dns(settings: &AppSettings) -> Value {
    let mut dns = Map::new();
    dns.insert("enable".into(), json!(settings.dns_enable));
    if settings.dns_enable {
        dns.insert("ipv6".into(), json!(settings.dns_ipv6));
        dns.insert("enhanced-mode".into(), json!(settings.dns_mode));
        if settings.dns_mode == "fake-ip" {
            dns.insert("fake-ip-range".into(), json!(settings.fake_ip_range));
        }
        dns.insert("fake-ip-filter".into(), json!(FAKE_IP_FILTER));
        dns.insert(
            "default-nameserver".into(),
            json!(settings.default_nameservers),
        );
        dns.insert("nameserver".into(), json!(settings.nameservers));
        dns.insert(
            "proxy-server-nameserver".into(),
            json!(settings.default_nameservers),
        );
        dns.insert("use-hosts".into(), json!(true));
        dns.insert("use-system-hosts".into(), json!(true));
    }
    Value::Object(dns)
}

fn build_tun(settings: &AppSettings) -> Value {
    let mut tun = Map::new();
    tun.insert("enable".into(), json!(settings.tun_enabled));
    tun.insert("stack".into(), json!(settings.tun_stack));
    tun.insert("auto-route".into(), json!(settings.tun_auto_route));
    tun.insert(
        "auto-detect-interface".into(),
        json!(settings.tun_auto_detect_interface),
    );
    tun.insert("strict-route".into(), json!(settings.tun_strict_route));
    tun.insert("mtu".into(), json!(settings.tun_mtu));
    if settings.tun_dns_hijack {
        tun.insert("dns-hijack".into(), json!(["any:53"]));
        tun.insert("dns-mode".into(), json!("hijack"));
    } else {
        tun.insert("dns-mode".into(), json!("disabled"));
    }
    Value::Object(tun)
}

fn build_sniffer(settings: &AppSettings) -> Value {
    json!({
        "enable": settings.sniffing,
        "override-destination": false,
        "force-dns-mapping": true,
        "parse-pure-ip": true,
        "sniff": {
            "HTTP": {"ports": ["80", "8080-8880"], "override-destination": true},
            "TLS": {"ports": ["443", "8443"]},
            "QUIC": {"ports": ["443", "8443"]}
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Subscription;

    fn fixture_store() -> AppStore {
        let mut store = AppStore::default();
        store.settings.controller_secret = "test-secret".into();
        store.settings.custom_rules =
            vec!["DOMAIN-SUFFIX,internal.example,Proxy".into(), "# comment".into()];
        store.subscriptions.push(Subscription {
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
    fn generates_provider_groups_and_rules() {
        let yaml = build_config(&fixture_store()).unwrap();
        assert!(yaml.contains("mixed-port: 7897"));
        assert!(yaml.contains("external-controller: 127.0.0.1:19090"));
        assert!(yaml.contains("proxy-providers:"));
        assert!(yaml.contains("sub_12345678:"));
        assert!(yaml.contains("proxy-groups:"));
        assert!(yaml.contains("name: Proxy"));
        assert!(yaml.contains("name: Auto"));
        assert!(yaml.contains("name: Balance"));
        let custom = yaml.find("internal.example").unwrap();
        let cn = yaml.find("GEOSITE,cn,DIRECT").unwrap();
        let fallback = yaml.find("MATCH,Proxy").unwrap();
        assert!(custom < cn && cn < fallback, "custom rules must precede built-in CN rules");
        assert!(yaml.contains("target: $1"));
        assert!(yaml.contains("additional-prefix: '[测试订阅] '"));
    }

    #[test]
    fn no_subscriptions_means_direct_only() {
        let mut store = fixture_store();
        store.subscriptions.clear();
        store.settings.custom_rules.clear();
        let yaml = build_config(&store).unwrap();
        assert!(!yaml.contains("proxy-providers:"));
        assert!(!yaml.contains("proxy-groups:"));
        assert!(yaml.contains("MATCH,DIRECT"));
    }

    #[test]
    fn disabled_subscription_is_omitted() {
        let mut store = fixture_store();
        store.subscriptions[0].enabled = false;
        store.settings.custom_rules.clear();
        let yaml = build_config(&store).unwrap();
        assert!(!yaml.contains("sub_12345678:"));
        assert!(yaml.contains("MATCH,DIRECT"));
    }

    #[test]
    fn rejects_bad_rule_input() {
        let mut store = fixture_store();
        store.settings.custom_rules = vec!["MATCH,DIRECT".into()];
        assert!(build_config(&store).unwrap_err().contains("MATCH"));
        store.settings.custom_rules = vec!["just some words".into()];
        assert!(build_config(&store).unwrap_err().contains("格式无效"));
    }

    #[test]
    fn validation_rejects_port_and_dns_mistakes() {
        let mut settings = AppSettings::default();
        settings.controller_secret = "secret".into();
        settings.mixed_port = 80;
        assert!(settings.validate().is_err());
        settings = AppSettings::default();
        settings.controller_secret = "secret".into();
        settings.controller_port = settings.mixed_port;
        assert!(settings.validate().is_err());
        settings = AppSettings::default();
        settings.controller_secret = "secret".into();
        settings.fake_ip_range = "not-a-cidr".into();
        assert!(settings.validate().is_err());
    }

    #[test]
    fn cosmetic_settings_do_not_require_restart() {
        let old = AppSettings::default();
        let mut new = old.clone();
        new.theme = "dark".into();
        new.auto_launch = true;
        new.launch_minimized = true;
        new.close_to_tray = false;
        assert!(!config_differs_for_engine(&old, &new));
        new.mixed_port = 7999;
        assert!(config_differs_for_engine(&old, &new));
    }

    #[test]
    fn subscription_interval_uses_override_or_global_default() {
        let mut store = fixture_store();
        store.settings.subscription_interval_min = 720;
        let yaml = build_config(&store).unwrap();
        assert!(yaml.contains("interval: 43200"));

        store.subscriptions[0].update_interval_min = Some(30);
        let yaml = build_config(&store).unwrap();
        assert!(yaml.contains("interval: 1800"));
        assert!(!yaml.contains("interval: 43200"));

        store.subscriptions[0].auto_update = false;
        let yaml = build_config(&store).unwrap();
        assert!(!yaml.contains("interval: 1800"));
    }

    #[test]
    fn subscription_interval_override_is_validated() {
        let mut store = fixture_store();
        store.subscriptions[0].update_interval_min = Some(14);
        assert!(build_config(&store).unwrap_err().contains("更新间隔"));
        store.subscriptions[0].update_interval_min = Some(10081);
        assert!(build_config(&store).unwrap_err().contains("更新间隔"));
    }
}
