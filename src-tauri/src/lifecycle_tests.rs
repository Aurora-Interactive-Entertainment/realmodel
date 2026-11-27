use crate::models::*;
use crate::regression_tests::fixture;

#[tokio::test]
async fn cancellation_is_task_scoped_and_busy_tasks_are_rejected() {
    let manager = crate::tasks::TaskManager::default();
    let task = manager.start().unwrap();
    assert!(manager.start().is_err());
    manager.cancel().unwrap();
    task.token.cancelled().await;
    drop(task);
    let next = manager.start().unwrap();
    assert!(!next.token.is_cancelled());
}

#[test]
fn baseline_validation_rejects_incompatible_or_forged_evidence() {
    let (summary, probes, _) = fixture();
    let good = PortableBaselineBundle { format_version: crate::baseline::BASELINE_FORMAT.into(),
        exported_at: "2026-11-27".into(), summary, probes };
    let mut bundle = good.clone();
    crate::baseline::validate_bundle(&mut bundle).unwrap();
    assert!(crate::baseline::select_records(bundle.clone(), AuditTier::Deep, false, BaselineReuseStrategy::SnapshotLock).is_err());
    assert!(crate::baseline::select_records(bundle.clone(), AuditTier::Quick, true, BaselineReuseStrategy::PoolSample).is_err());
    let selected = crate::baseline::select_records(bundle, AuditTier::Quick, false, BaselineReuseStrategy::PoolSample).unwrap();
    assert_eq!(selected.len(),18);
    for failure in 0..5 {
        let mut bad = good.clone();
        match failure {
            0 => bad.format_version = "future-format".into(),
            1 => bad.probes[1].probe.probe_id = bad.probes[0].probe.probe_id.clone(),
            2 => bad.probes[0].probe.stage = 8,
            3 => bad.probes[0].official_primary = CanonicalTrace::default(),
            _ => bad.probes[0].official_secondary = None,
        }
        assert!(crate::baseline::validate_bundle(&mut bad).is_err(), "未拒绝非法基准 {failure}");
    }
}

#[tokio::test]
async fn cancellation_drops_inflight_requests_without_saving_baseline() {
    use crate::test_support::{MockServer,MockResponse};
    let server = MockServer::start(|_| MockResponse {status:200,body:String::new(),content_type:"text/event-stream",delay_ms:5000}).await;
    let directory = std::env::temp_dir().join(format!("realmodel_test_{}",uuid::Uuid::new_v4()));
    let storage = crate::storage::AppStorage::new(&directory).unwrap();
    let cancel = tokio_util::sync::CancellationToken::new();
    let request = RecordBaselineOnlyRequest {baseline_name:"取消测试".into(),official:server.endpoint(ProtocolType::OpenAiChat),
        tier:AuditTier::Quick,enable_vision:false,custom_seed:None};
    let result = tokio::time::timeout(std::time::Duration::from_millis(500), async {
        let (result,_) = tokio::join!(crate::engine::record_official_baseline_flow(&request,&storage,&cancel,|_| {}), async {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            cancel.cancel();
        });
        result
    }).await.expect("取消不能等待 HTTP 超时");
    assert!(result.unwrap_err().contains("取消"));
    assert!(server.requests.lock().unwrap().len() <= 4);
    assert!(storage.list_baselines().unwrap().is_empty());
    drop(storage);
    std::fs::remove_dir_all(directory).unwrap();
}
