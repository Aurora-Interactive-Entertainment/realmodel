use crate::{tasks::TaskManager, updates::PendingUpdate};

#[test]
fn busy_tasks_defer_install_and_restart_and_failures_remain_retryable() {
    let tasks = TaskManager::default();
    let mut pending = PendingUpdate::Downloaded("0.2.0".into(), 42);
    let lease = tasks.start().unwrap();
    assert!(tasks.is_busy().unwrap());
    assert_eq!(pending.prepare(&tasks, true, |_| panic!()).unwrap(), None);
    assert!(pending.restart(&tasks, |_| panic!(), || panic!()).is_err());
    drop(lease);
    assert!(pending.prepare(&tasks, true, |_| Err("权限不足".into())).is_err());
    assert!(!tasks.is_busy().unwrap());
    assert_eq!(pending.prepare(&tasks, true, |n| {assert_eq!(*n,42); Ok(())}).unwrap().as_deref(),Some("0.2.0"));
    assert!(pending.prepare(&tasks,true, |_| panic!()).unwrap().is_some());
    pending.restart(&tasks, |_| panic!(), || assert!(tasks.is_busy().unwrap())).unwrap();
}

#[test]
fn windows_waits_for_confirmation_before_launching_installer() {
    let tasks=TaskManager::default();
    let mut pending=PendingUpdate::Downloaded("1.0.0".into(), 7);
    assert!(pending.prepare(&tasks,false, |_| panic!()).unwrap().is_some());
    assert!(pending.restart(&tasks, |_|Err("启动失败".into()),||panic!()).is_err());
    pending.restart(&tasks, |p| {assert_eq!(*p,7);Ok(())}, ||assert!(tasks.is_busy().unwrap())).unwrap();
}
