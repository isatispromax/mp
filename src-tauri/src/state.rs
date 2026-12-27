use crate::model::{AppStore, CoreSnapshot};
use crate::storage;
use std::path::PathBuf;
use std::process::Child;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

pub struct CoreRuntime {
    pub snapshot: CoreSnapshot,
    pub child: Option<Child>,
    pub generation: u64,
}

impl Default for CoreRuntime {
    fn default() -> Self {
        Self {
            snapshot: CoreSnapshot::default(),
            child: None,
            generation: 0,
        }
    }
}

pub struct AppState {
    pub data_dir: PathBuf,
    pub resources_dir: PathBuf,
    pub store: Mutex<AppStore>,
    pub core: Mutex<CoreRuntime>,
    pub proc_lock: Mutex<()>,
    pub exiting: AtomicBool,
}

impl AppState {
    pub fn new(app: &AppHandle) -> Result<Self, String> {
        let data_dir = app
            .path()
            .app_data_dir()
            .map_err(|e| format!("无法确定应用数据目录: {e}"))?;
        storage::ensure_private_dir(&data_dir)?;

        let mut resources_dir = app
            .path()
            .resource_dir()
            .map_err(|e| format!("无法确定资源目录: {e}"))?;
        if !resources_dir.join("bin/mihomo").exists() {
            let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources");
            if dev.join("bin/mihomo").exists() {
                resources_dir = dev;
            }
        }

        let store = storage::load_store(&data_dir)?;
        Ok(Self {
            data_dir,
            resources_dir,
            store: Mutex::new(store),
            core: Mutex::new(CoreRuntime::default()),
            proc_lock: Mutex::new(()),
            exiting: AtomicBool::new(false),
        })
    }
}
