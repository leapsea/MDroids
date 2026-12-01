//! 组合根：在这里完成依赖装配，服务之间只通过构造参数注入依赖。

use std::sync::Arc;

use tauri::{AppHandle, Manager};

use crate::adb::server::AdbServerManager;
use crate::adb::AdbClient;
use crate::config::ConfigStore;
use crate::domain::{CapabilityRepository, DeviceRepository, GroupRepository, TaskRepository};
use crate::error::AppResult;
use crate::services::apps::AppService;
use crate::services::capability::CapabilityService;
use crate::services::devices::DeviceService;
use crate::services::discovery::DiscoveryService;
use crate::services::executor::Executor;
use crate::services::files::FileService;
use crate::services::scheduler::Scheduler;
use crate::services::scrcpy::ScrcpyService;
use crate::services::screenshot::ScreenshotService;
use crate::storage::SqliteStore;

pub struct AppState {
    pub app: AppHandle,
    pub config: Arc<ConfigStore>,
    pub adb: Arc<AdbClient>,
    pub server: Arc<AdbServerManager>,
    pub tasks_repo: Arc<dyn TaskRepository>,
    pub groups_repo: Arc<dyn GroupRepository>,
    pub devices: Arc<DeviceService>,
    pub screenshots: Arc<ScreenshotService>,
    pub apps: Arc<AppService>,
    pub executor: Arc<Executor>,
    pub scheduler: Arc<Scheduler>,
    pub files: Arc<FileService>,
    pub discovery: Arc<DiscoveryService>,
    pub scrcpy: Arc<ScrcpyService>,
}

impl AppState {
    pub fn build(app: AppHandle) -> AppResult<Self> {
        let config = Arc::new(ConfigStore::load(app.path().app_config_dir()?)?);
        let store = Arc::new(SqliteStore::open(&app.path().app_data_dir()?.join("mdroids.db"))?);
        let device_repo: Arc<dyn DeviceRepository> = store.clone();
        let groups_repo: Arc<dyn GroupRepository> = store.clone();
        let caps_repo: Arc<dyn CapabilityRepository> = store.clone();
        let tasks_repo: Arc<dyn TaskRepository> = store;

        let adb = Arc::new(AdbClient::default());
        let server = Arc::new(AdbServerManager::new(app.clone(), config.clone(), adb.clone()));
        let devices = Arc::new(DeviceService::new(app.clone(), adb.clone(), server.clone(), device_repo));
        let caps = Arc::new(CapabilityService::new(caps_repo, devices.clone()));
        let screenshots =
            Arc::new(ScreenshotService::new(app.clone(), adb.clone(), devices.clone(), config.clone(), caps));
        let apps = Arc::new(AppService::new(adb.clone()));
        let executor = Arc::new(Executor::new(adb.clone(), apps.clone(), devices.clone(), screenshots.clone()));
        let scheduler = Arc::new(Scheduler::new(
            app.clone(),
            tasks_repo.clone(),
            groups_repo.clone(),
            devices.clone(),
            executor.clone(),
        ));
        let files = Arc::new(FileService::new(app.clone(), adb.clone(), devices.clone(), config.clone()));
        let discovery = Arc::new(DiscoveryService::new(app.clone(), adb.clone(), devices.clone()));
        let scrcpy = Arc::new(ScrcpyService::new(app.clone(), adb.clone(), config.clone(), screenshots.clone()));

        Ok(Self {
            app,
            config,
            adb,
            server,
            tasks_repo,
            groups_repo,
            devices,
            screenshots,
            apps,
            executor,
            scheduler,
            files,
            discovery,
            scrcpy,
        })
    }

    /// 启动常驻后台任务
    pub fn start_background(&self) {
        self.devices.start();
        self.screenshots.start();
        self.scheduler.start();
        self.discovery.start();
    }
}
