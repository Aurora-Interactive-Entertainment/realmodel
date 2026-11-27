use std::sync::Mutex;
use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub struct TaskManager { active: Mutex<Option<CancellationToken>> }

pub struct TaskLease<'a> { manager: &'a TaskManager, pub token: CancellationToken }

impl TaskManager {
    pub fn start(&self) -> Result<TaskLease<'_>, String> {
        let mut active = self.active.lock().map_err(|_| "任务状态锁异常")?;
        if active.is_some() { return Err("已有探测任务运行中，请等待结束或取消".into()); }
        let token = CancellationToken::new();
        *active = Some(token.clone());
        Ok(TaskLease { manager: self, token })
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
