use std::sync::Mutex;
use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub struct TaskManager { active: Mutex<Option<CancellationToken>> }

pub struct TaskLease<'a> { manager: &'a TaskManager, pub token: CancellationToken }

impl TaskManager {
    pub fn start(&self) -> Result<TaskLease<'_>, String> {
        self.try_start()?.ok_or_else(|| "已有任务运行中，请等待结束或取消".into())
    }
    pub fn is_busy(&self) -> Result<bool, String> {
        Ok(self.active.lock().map_err(|_| "任务状态锁异常")?.is_some())
    }
    pub fn try_start(&self) -> Result<Option<TaskLease<'_>>, String> {
        let mut active = self.active.lock().map_err(|_| "任务状态锁异常")?;
        if active.is_some() { return Ok(None); }
        let token = CancellationToken::new();
        *active = Some(token.clone());
        Ok(Some(TaskLease { manager: self, token }))
    }
    pub fn cancel(&self) -> Result<(), String> {
        if let Some(token) = self.active.lock().map_err(|_| "任务状态锁异常")?.as_ref() { token.cancel(); }
        Ok(())
    }
}

impl Drop for TaskLease<'_> {
    fn drop(&mut self) {
        self.token.cancel();
        if let Ok(mut active) = self.manager.active.lock() { *active = None; }
    }
}
