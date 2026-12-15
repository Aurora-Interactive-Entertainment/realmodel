use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{params, Connection};

use crate::models::{
    AuditReport, AuditReportListItem, BaselineProbeRecord, OfficialBaselineSummary,
    PortableBaselineBundle,
};

pub struct AppStorage {
    db_path: PathBuf,
    conn_lock: Mutex<()>,
}

impl AppStorage {
    pub fn new(data_dir: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(data_dir)
            .map_err(|e| format!("无法创建本地应用数据目录: {}", e))?;
        let db_path = data_dir.join("realmodel_v1.db");
        let store = Self {
            db_path,
            conn_lock: Mutex::new(()),
        };
        store.init_schema()?;
        Ok(store)
    }

    fn open_conn(&self) -> Result<Connection, String> {
        let conn = Connection::open(&self.db_path)
            .map_err(|e| format!("打开本地 SQLite 数据库失败: {}", e))?;
        let _ = conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;");
        Ok(conn)
    }

    fn init_schema(&self) -> Result<(), String> {
        let _guard = self.conn_lock.lock().map_err(|_| "DB lock poisoned")?;
        let conn = self.open_conn()?;
        conn.execute_batch(
            r#"
            BEGIN IMMEDIATE;
            CREATE TABLE IF NOT EXISTS official_baselines (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                model_id TEXT NOT NULL,
                protocol TEXT NOT NULL,
                tier TEXT NOT NULL,
                enable_vision INTEGER NOT NULL DEFAULT 0,
                seed_hex TEXT NOT NULL,
                created_at TEXT NOT NULL,
                probe_count INTEGER NOT NULL,
                summary_json TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS baseline_probes (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                baseline_id TEXT NOT NULL,
                seq_idx INTEGER NOT NULL,
                record_json TEXT NOT NULL,
                FOREIGN KEY(baseline_id) REFERENCES official_baselines(id) ON DELETE CASCADE
            );

            CREATE INDEX IF NOT EXISTS idx_baseline_probes_bid
                ON baseline_probes(baseline_id, seq_idx);

            CREATE TABLE IF NOT EXISTS audit_reports (
                id TEXT PRIMARY KEY,
                report_title TEXT NOT NULL,
                created_at TEXT NOT NULL,
                tier TEXT NOT NULL,
                baseline_name TEXT NOT NULL,
                official_model_id TEXT NOT NULL,
                suspect_label TEXT NOT NULL,
                suspect_model_id TEXT NOT NULL,
                calibrated_similarity REAL NOT NULL,
                ci_95_low REAL NOT NULL,
                ci_95_high REAL NOT NULL,
                verdict TEXT NOT NULL,
                dilution_rate REAL NOT NULL,
                red_line_count INTEGER NOT NULL,
                report_json TEXT NOT NULL
            );
            COMMIT;
            "#,
        )
        .map_err(|e| format!("初始化数据库表结构失败: {}", e))?;
        Ok(())
    }

    pub fn save_baseline(
        &self,
        summary: &OfficialBaselineSummary,
        probes: &[BaselineProbeRecord],
    ) -> Result<(), String> {
        let _guard = self.conn_lock.lock().map_err(|_| "DB lock poisoned")?;
        let mut conn = self.open_conn()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("开启事务失败: {}", e))?;

        let summary_json =
            serde_json::to_string(summary).map_err(|e| format!("序列化基准摘要失败: {}", e))?;
        let proto_str = serde_json::to_string(&summary.protocol).unwrap_or_default();
        let tier_str = serde_json::to_string(&summary.tier).unwrap_or_default();

        tx.execute(
            "DELETE FROM baseline_probes WHERE baseline_id = ?1",
            params![summary.id],
        )
        .map_err(|e| e.to_string())?;

        tx.execute(
            r#"
            INSERT OR REPLACE INTO official_baselines
            (id, name, model_id, protocol, tier, enable_vision, seed_hex, created_at, probe_count, summary_json)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
            "#,
            params![
                summary.id,
                summary.name,
                summary.model_id,
                proto_str.trim_matches('"'),
                tier_str.trim_matches('"'),
                if summary.enable_vision { 1 } else { 0 },
                summary.seed_hex,
                summary.created_at,
                summary.probe_count as i64,
                summary_json
            ],
        )
        .map_err(|e| format!("保存官方基准元信息失败: {}", e))?;

        for (idx, rec) in probes.iter().enumerate() {
            let rec_json =
                serde_json::to_string(rec).map_err(|e| format!("序列化探针记录失败: {}", e))?;
            tx.execute(
                "INSERT INTO baseline_probes (baseline_id, seq_idx, record_json) VALUES (?1, ?2, ?3)",
                params![summary.id, idx as i64, rec_json],
            )
            .map_err(|e| format!("写入官方探针数据失败: {}", e))?;
        }

        tx.commit().map_err(|e| format!("提交基准数据失败: {}", e))
    }

    pub fn list_baselines(&self) -> Result<Vec<OfficialBaselineSummary>, String> {
        let _guard = self.conn_lock.lock().map_err(|_| "DB lock poisoned")?;
        let conn = self.open_conn()?;
        let mut stmt = conn
            .prepare("SELECT summary_json FROM official_baselines ORDER BY created_at DESC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| e.to_string())?;

        let mut list = Vec::new();
        for r in rows {
            let s = r.map_err(|e| e.to_string())?;
            if let Ok(parsed) = serde_json::from_str::<OfficialBaselineSummary>(&s) {
                list.push(parsed);
            }
        }
        Ok(list)
    }

    pub fn load_baseline_bundle(&self, baseline_id: &str) -> Result<PortableBaselineBundle, String> {
        let _guard = self.conn_lock.lock().map_err(|_| "DB lock poisoned")?;
        let conn = self.open_conn()?;

        let summary_json: String = conn
            .query_row(
                "SELECT summary_json FROM official_baselines WHERE id = ?1",
                params![baseline_id],
                |row| row.get(0),
            )
            .map_err(|_| format!("未找到 ID 为 {} 的官方基准数据", baseline_id))?;

        let summary: OfficialBaselineSummary =
            serde_json::from_str(&summary_json).map_err(|e| e.to_string())?;

        let mut stmt = conn
            .prepare(
                "SELECT record_json FROM baseline_probes WHERE baseline_id = ?1 ORDER BY seq_idx ASC",
            )
            .map_err(|e| e.to_string())?;

        let rows = stmt
            .query_map(params![baseline_id], |row| row.get::<_, String>(0))
            .map_err(|e| e.to_string())?;

        let mut probes = Vec::new();
        for r in rows {
            let js = r.map_err(|e| e.to_string())?;
            let rec: BaselineProbeRecord = serde_json::from_str(&js).map_err(|e| e.to_string())?;
            probes.push(rec);
        }

        Ok(PortableBaselineBundle {
            format_version: format!("realmodel.baseline.v{}", summary.probe_revision),
            exported_at: chrono::Local::now().to_rfc3339(),
            summary,
            probes,
        })
    }

    pub fn rename_baseline(&self, baseline_id: &str, new_name: &str) -> Result<(), String> {
        let mut bundle = self.load_baseline_bundle(baseline_id)?;
        bundle.summary.name = new_name.trim().to_string();
        self.save_baseline(&bundle.summary, &bundle.probes)
    }

    pub fn delete_baseline(&self, baseline_id: &str) -> Result<(), String> {
        let _guard = self.conn_lock.lock().map_err(|_| "DB lock poisoned")?;
        let conn = self.open_conn()?;
        conn.execute(
            "DELETE FROM official_baselines WHERE id = ?1",
            params![baseline_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn save_report(&self, report: &AuditReport) -> Result<(), String> {
        let _guard = self.conn_lock.lock().map_err(|_| "DB lock poisoned")?;
        let conn = self.open_conn()?;
        let report_json =
            serde_json::to_string(report).map_err(|e| format!("序列化报告失败: {}", e))?;
        let tier_str = serde_json::to_string(&report.tier).unwrap_or_default();
        let verdict_str = serde_json::to_string(&report.verdict).unwrap_or_default();

        conn.execute(
            r#"
            INSERT OR REPLACE INTO audit_reports
            (id, report_title, created_at, tier, baseline_name, official_model_id,
             suspect_label, suspect_model_id, calibrated_similarity, ci_95_low, ci_95_high,
             verdict, dilution_rate, red_line_count, report_json)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
            "#,
            params![
                report.id,
                report.report_title,
                report.created_at,
                tier_str.trim_matches('"'),
                report.baseline_name,
                report.official_model_id,
                report.suspect_label,
                report.suspect_model_id,
                report.calibrated_similarity,
                report.ci_95_low,
                report.ci_95_high,
                verdict_str.trim_matches('"'),
                report.dilution.estimated_diluted_ratio,
                report.red_line_alerts.len() as i64,
                report_json
            ],
        )
        .map_err(|e| format!("保存评测报告失败: {}", e))?;
        Ok(())
    }

    pub fn list_reports(&self) -> Result<Vec<AuditReportListItem>, String> {
        let _guard = self.conn_lock.lock().map_err(|_| "DB lock poisoned")?;
        let conn = self.open_conn()?;
        let mut stmt = conn
            .prepare("SELECT report_json FROM audit_reports ORDER BY created_at DESC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| e.to_string())?;

        let mut items = Vec::new();
        for r in rows {
            let js = r.map_err(|e| e.to_string())?;
            if let Ok(rep) = serde_json::from_str::<AuditReport>(&js) {
                items.push(AuditReportListItem {
                    comparison_key:crate::evidence::comparison_key(&rep),
                    scoring_revision:rep.scoring_revision,
                    id: rep.id,
                    report_title: rep.report_title,
                    created_at: rep.created_at,
                    tier: rep.tier,
                    baseline_name: rep.baseline_name,
                    official_model_id: rep.official_model_id,
                    suspect_label: rep.suspect_label,
                    suspect_model_id: rep.suspect_model_id,
                    calibrated_similarity: rep.calibrated_similarity,
                    ci_95_low: rep.ci_95_low,
                    ci_95_high: rep.ci_95_high,
                    verdict: rep.verdict,
                    dilution_rate: rep.dilution.estimated_diluted_ratio,
                    red_line_count: rep.red_line_alerts.len(),
                });
            }
        }
        Ok(items)
    }

    pub fn load_report(&self, report_id: &str) -> Result<AuditReport, String> {
        let _guard = self.conn_lock.lock().map_err(|_| "DB lock poisoned")?;
        let conn = self.open_conn()?;
        let js: String = conn
            .query_row(
                "SELECT report_json FROM audit_reports WHERE id = ?1",
                params![report_id],
                |row| row.get(0),
            )
            .map_err(|_| format!("未找到报告 ID: {}", report_id))?;
        let mut report:AuditReport=serde_json::from_str(&js).map_err(|e| format!("解析报告数据失败: {}", e))?;
        crate::evidence::annotate_report(&mut report);
        Ok(report)
    }

    pub fn delete_report(&self, report_id: &str) -> Result<(), String> {
        let _guard = self.conn_lock.lock().map_err(|_| "DB lock poisoned")?;
        let conn = self.open_conn()?;
        conn.execute(
            "DELETE FROM audit_reports WHERE id = ?1",
            params![report_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }
}
