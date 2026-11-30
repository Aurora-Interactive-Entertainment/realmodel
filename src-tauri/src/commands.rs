use std::sync::Arc;

use base64::Engine;
use tauri::{AppHandle, Emitter, State};

use crate::adapters::test_endpoint_connection;
use crate::engine::{execute_full_audit, record_official_baseline_flow};
use crate::export::{
    build_pdf_from_jpeg_pages, render_markdown_report, render_standalone_html_report,
    PdfPagePayload,
};
use crate::models::{
    AuditReport, AuditReportListItem, ConnectionTestResult, EphemeralEndpointConfig,
    OfficialBaselineSummary, PortableBaselineBundle, RecordBaselineOnlyRequest, StartAuditRequest,
};
use crate::storage::AppStorage;

pub struct AppState {
    pub storage: Arc<AppStorage>,
    pub tasks: crate::tasks::TaskManager,
}

type UpdatePayload = (tauri_plugin_updater::Update, Vec<u8>);
pub type UpdateCache = tokio::sync::Mutex<Option<crate::updates::PendingUpdate<UpdatePayload>>>;

fn install_update((update, bytes): &UpdatePayload) -> Result<(), String> {
    update.install(bytes).map_err(|e| format!("安装更新失败：{e}"))
}

#[tauri::command]
pub async fn prepare_app_update(app: AppHandle, state: State<'_,AppState>, cache: State<'_,UpdateCache>) -> Result<Option<String>,String> {
    use tauri_plugin_updater::UpdaterExt;
    use std::time::Duration;
    if cfg!(debug_assertions) || state.tasks.is_busy()? { return Ok(None); }
    let mut slot = cache.lock().await;
    if slot.is_none() {
        let updater = app.updater_builder().timeout(Duration::from_secs(20))
            .version_comparator(|current, release| release.version.pre.is_empty() && release.version > current)
            .restart_after_install(false).build().map_err(|e| e.to_string())?;
        let Some(mut update) = updater.check().await.map_err(|e| format!("检查更新失败：{e}"))? else { return Ok(None); };
        if state.tasks.is_busy()? { return Ok(None); }
        // 下载超时独立于轻量清单请求；插件依据内置公钥验证签名和版本。
        update.timeout = Some(Duration::from_secs(600));
        let bytes = update.download(|_,_| {}, || {}).await.map_err(|e| format!("下载或验证更新失败：{e}"))?;
        *slot = Some(crate::updates::PendingUpdate::Downloaded(update.version.clone(), (update, bytes)));
    }
    // Windows 运行安装包时会退出应用，因此等待用户确认重启再交接。
    slot.as_mut().expect("已缓存更新").prepare(&state.tasks, !cfg!(windows), install_update)
}

#[tauri::command]
pub async fn restart_for_update(app: AppHandle, state: State<'_,AppState>, cache: State<'_,UpdateCache>) -> Result<(),String> {
    let mut slot = cache.lock().await;
    slot.as_mut().ok_or("没有已准备好的更新")?.restart(&state.tasks, install_update, || app.restart())
}

fn sanitize_filename(name: &str) -> String {
    name.chars()
        .map(|c| {
            if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect::<String>()
}

#[tauri::command]
pub async fn test_connection(
    endpoint: EphemeralEndpointConfig,
) -> Result<ConnectionTestResult, String> {
    Ok(test_endpoint_connection(&endpoint).await)
}

#[tauri::command]
pub async fn start_audit(
    app: AppHandle,
    state: State<'_, AppState>,
    req: StartAuditRequest,
) -> Result<AuditReport, String> {
    let storage = state.storage.clone();
    let task = state.tasks.start()?;
    execute_full_audit(req, &storage, &task.token, |ev| {
        let _ = app.emit("audit-progress", &ev);
    })
    .await
}

#[tauri::command]
pub async fn record_official_baseline(
    app: AppHandle,
    state: State<'_, AppState>,
    req: RecordBaselineOnlyRequest,
) -> Result<OfficialBaselineSummary, String> {
    let storage = state.storage.clone();
    let task = state.tasks.start()?;
    let (summary, _) = record_official_baseline_flow(&req, &storage, &task.token, |ev| {
        let _ = app.emit("audit-progress", &ev);
    })
    .await?;
    Ok(summary)
}

#[tauri::command]
pub async fn cancel_running_task(state: State<'_, AppState>) -> Result<(), String> {
    state.tasks.cancel()
}

#[tauri::command]
pub async fn list_official_baselines(
    state: State<'_, AppState>,
) -> Result<Vec<OfficialBaselineSummary>, String> {
    state.storage.list_baselines()
}

#[tauri::command]
pub async fn rename_official_baseline(
    state: State<'_, AppState>,
    baseline_id: String,
    new_name: String,
) -> Result<(), String> {
    state.storage.rename_baseline(&baseline_id, &new_name)
}

#[tauri::command]
pub async fn delete_official_baseline(
    state: State<'_, AppState>,
    baseline_id: String,
) -> Result<(), String> {
    state.storage.delete_baseline(&baseline_id)
}

#[tauri::command]
pub async fn export_official_baseline_dialog(
    state: State<'_, AppState>,
    baseline_id: String,
) -> Result<Option<String>, String> {
    let bundle = state.storage.load_baseline_bundle(&baseline_id)?;
    let default_file = format!(
        "{}.realbase.json",
        sanitize_filename(&bundle.summary.name)
    );

    let file_handle = rfd::AsyncFileDialog::new()
        .set_title("导出脱敏官方模型基准包 (不含任何 API Key)")
        .set_file_name(&default_file)
        .add_filter("RealModel 官方基准包", &["json"])
        .save_file()
        .await;

    let Some(handle) = file_handle else {
        return Ok(None);
    };

    let json_bytes = serde_json::to_vec_pretty(&bundle)
        .map_err(|e| format!("序列化基准包失败: {}", e))?;
    let path = handle.path().to_path_buf();
    std::fs::write(&path, json_bytes).map_err(|e| format!("写入文件失败: {}", e))?;
    Ok(Some(path.to_string_lossy().to_string()))
}

#[tauri::command]
pub async fn import_official_baseline_dialog(
    state: State<'_, AppState>,
) -> Result<Option<OfficialBaselineSummary>, String> {
    let file_handle = rfd::AsyncFileDialog::new()
        .set_title("导入官方模型基准包 (.realbase.json)")
        .add_filter("RealModel 官方基准包", &["json"])
        .pick_file()
        .await;

    let Some(handle) = file_handle else {
        return Ok(None);
    };

    let size = std::fs::metadata(handle.path()).map_err(|_| "读取基准文件信息失败")?.len();
    if size > crate::baseline::MAX_BASELINE_BYTES { return Err("基准文件超过 16 MiB 上限".into()); }
    let raw = std::fs::read_to_string(handle.path())
        .map_err(|e| format!("读取基准包文件失败: {}", e))?;
    let mut bundle: PortableBaselineBundle =
        serde_json::from_str(&raw).map_err(|e| format!("基准包格式无效: {}", e))?;

    crate::baseline::validate_bundle(&mut bundle)?;

    // Assign a fresh local ID if colliding or keep clean imported tag
    bundle.summary.id = format!("base-{}", uuid::Uuid::new_v4());
    bundle.summary.probe_count = bundle.probes.len();
    state
        .storage
        .save_baseline(&bundle.summary, &bundle.probes)?;
    Ok(Some(bundle.summary))
}

#[tauri::command]
pub async fn list_audit_reports(
    state: State<'_, AppState>,
) -> Result<Vec<AuditReportListItem>, String> {
    state.storage.list_reports()
}

#[tauri::command]
pub async fn get_audit_report(
    state: State<'_, AppState>,
    report_id: String,
) -> Result<AuditReport, String> {
    state.storage.load_report(&report_id)
}

#[tauri::command]
pub async fn delete_audit_report(
    state: State<'_, AppState>,
    report_id: String,
) -> Result<(), String> {
    state.storage.delete_report(&report_id)
}

#[tauri::command]
pub async fn export_report_dialog(
    state: State<'_, AppState>,
    report_id: String,
    format: String,
) -> Result<Option<String>, String> {
    let report = state.storage.load_report(&report_id)?;
    let safe_base = sanitize_filename(&report.report_title);

    let (ext, filter_label, content) = match format.as_str() {
        "html" => (
            "html",
            "单文件交互式 HTML 报告",
            render_standalone_html_report(&report),
        ),
        "markdown" | "md" => (
            "md",
            "Markdown 报告",
            render_markdown_report(&report),
        ),
        "json" => (
            "json",
            "JSON 原始取证包",
            crate::export::render_json_report(&report).map_err(|e| e.to_string())?,
        ),
        other => return Err(format!("不支持的导出格式: {}", other)),
    };

    let default_file = format!("RealModel_{}.{}", safe_base, ext);
    let file_handle = rfd::AsyncFileDialog::new()
        .set_title("导出模型验真报告")
        .set_file_name(&default_file)
        .add_filter(filter_label, &[ext])
        .save_file()
        .await;

    let Some(handle) = file_handle else {
        return Ok(None);
    };

    let path = handle.path().to_path_buf();
    std::fs::write(&path, content.as_bytes()).map_err(|e| format!("导出文件写入失败: {}", e))?;
    Ok(Some(path.to_string_lossy().to_string()))
}

#[tauri::command]
pub async fn save_png_card_dialog(
    default_name: String,
    data_url_or_b64: String,
) -> Result<Option<String>, String> {
    let clean_b64 = data_url_or_b64
        .split_once(',')
        .map(|(_, b)| b)
        .unwrap_or(&data_url_or_b64);

    let bytes = base64::engine::general_purpose::STANDARD
        .decode(clean_b64.trim())
        .map_err(|e| format!("PNG 图像编码解析失败: {}", e))?;

    let safe_name = format!("RealModel_{}.png", sanitize_filename(&default_name));
    let file_handle = rfd::AsyncFileDialog::new()
        .set_title("保存一图流高清验真报告长图")
        .set_file_name(&safe_name)
        .add_filter("PNG 图像", &["png"])
        .save_file()
        .await;

    let Some(handle) = file_handle else {
        return Ok(None);
    };

    let path = handle.path().to_path_buf();
    std::fs::write(&path, bytes).map_err(|e| format!("写入 PNG 文件失败: {}", e))?;
    Ok(Some(path.to_string_lossy().to_string()))
}


#[tauri::command]
pub async fn save_pdf_report_dialog(
    default_name: String,
    pages: Vec<PdfPagePayload>,
) -> Result<Option<String>, String> {
    let pdf_bytes = build_pdf_from_jpeg_pages(&pages)?;

    let safe_name = format!("RealModel_{}.pdf", sanitize_filename(&default_name));
    let file_handle = rfd::AsyncFileDialog::new()
        .set_title("导出多页高清 PDF 模型验真报告")
        .set_file_name(&safe_name)
        .add_filter("PDF 文档", &["pdf"])
        .save_file()
        .await;

    let Some(handle) = file_handle else {
        return Ok(None);
    };

    let path = handle.path().to_path_buf();
    std::fs::write(&path, pdf_bytes).map_err(|e| format!("写入 PDF 文件失败: {}", e))?;
    Ok(Some(path.to_string_lossy().to_string()))
}
