use crate::config::random_hex;
use crate::model::{AppStore, STORE_VERSION};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;

pub fn store_path(data_dir: &Path) -> PathBuf {
    data_dir.join("store.json")
}

#[cfg(unix)]
pub fn set_mode(path: &Path, mode: u32) -> Result<(), String> {
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .map_err(|e| format!("无法设置文件权限 {}: {e}", path.display()))
}

#[cfg(not(unix))]
pub fn set_mode(_path: &Path, _mode: u32) -> Result<(), String> {
    Ok(())
}

pub fn ensure_private_dir(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|e| format!("无法创建目录 {}: {e}", path.display()))?;
    set_mode(path, 0o700)
}

pub fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        ensure_private_dir(parent)?;
    }
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options
        .open(&tmp)
        .map_err(|e| format!("无法写入 {}: {e}", tmp.display()))?;
    file.write_all(bytes)
        .map_err(|e| format!("无法写入 {}: {e}", tmp.display()))?;
    file.sync_all().ok();
    drop(file);
    set_mode(&tmp, 0o600)?;
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(path);
        fs::rename(&tmp, path).map_err(|e| format!("无法替换 {}: {e}", path.display()))?;
    }
    Ok(())
}

pub fn write_secure_export(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("无法创建导出目录 {}: {e}", parent.display()))?;
        }
    }
    fs::write(path, bytes).map_err(|e| format!("无法写入 {}: {e}", path.display()))?;
    set_mode(path, 0o600)
}

pub fn load_store(data_dir: &Path) -> Result<AppStore, String> {
    ensure_private_dir(data_dir)?;
    let path = store_path(data_dir);
    let mut store = if path.exists() {
        let bytes = fs::read(&path).map_err(|e| format!("无法读取配置: {e}"))?;
        serde_json::from_slice::<AppStore>(&bytes)
            .map_err(|e| format!("配置文件格式损坏，已拒绝加载: {e}"))?
    } else {
        AppStore::default()
    };
    if store.version == 0 {
        store.version = STORE_VERSION;
    }
    if store.settings.controller_secret.trim().is_empty() {
        store.settings.controller_secret = random_hex(24);
    }
    store.settings.validate()?;
    save_store(data_dir, &store)?;
    Ok(store)
}

pub fn save_store(data_dir: &Path, store: &AppStore) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(store).map_err(|e| format!("序列化配置失败: {e}"))?;
    write_private_file(&store_path(data_dir), &bytes)
}
