use crate::tasks::TaskManager;

pub enum PendingUpdate<P> {
    Downloaded(String, P),
    Installed(String),
}

impl<P> PendingUpdate<P> {
    fn install(&mut self, install: impl FnOnce(&P) -> Result<(), String>) -> Result<(), String> {
        if let Self::Downloaded(version, payload) = self {
            install(payload)?;
            *self = Self::Installed(version.clone());
        }
        Ok(())
    }

    pub fn prepare(&mut self, tasks: &TaskManager, install_now: bool,
        install: impl FnOnce(&P) -> Result<(), String>) -> Result<Option<String>, String> {
        // 获取与探测共用的任务锁，避免下载结束的瞬间有新采样任务启动。
        let Some(_lease) = tasks.try_start()? else { return Ok(None); };
        if install_now { self.install(install)?; }
        let version = match self { Self::Downloaded(v, _) | Self::Installed(v) => v };
        Ok(Some(version.clone()))
    }

    pub fn restart(&mut self, tasks: &TaskManager, install: impl FnOnce(&P) -> Result<(), String>,
        restart: impl FnOnce()) -> Result<(), String> {
        let _lease = tasks.start()?;
        self.install(install)?;
        restart();
        Ok(())
    }
}
