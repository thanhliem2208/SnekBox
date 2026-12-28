use mystack_core::{MyStackError, Result};
use mystack_database::{validate_db_name, DatabaseClient};
use mystack_storage::write_text_atomic;
use regex::Regex;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

const STANDARD_PREFIXES: &[&str] = &[
    "name",
    "desc",
    "description",
    "title",
    "content",
    "noidung",
    "mota",
    "ten",
    "slug",
    "summary",
    "keywords",
    "h1",
    "h2",
    "h3",
    "parameter",
    "incentives",
    "promotion",
];
const ROW_CLONE_COLUMNS: &[&str] = &["lang", "language", "lang_code", "locale"];
const SYSTEM_DBS: &[&str] = &["information_schema", "performance_schema", "mysql", "sys"];

pub fn validate_lang_key(key: &str) -> Result<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^[a-z0-9_]{1,20}$").unwrap());
    if !re.is_match(key) {
        return Err(MyStackError::Validation(
            "Mã ngôn ngữ chỉ chứa chữ thường a-z, số 0-9 và gạch dưới (_), tối đa 20 ký tự.".into(),
        ));
    }
    Ok(key.to_string())
}

pub fn validate_connection(raw: &Value, default_port: u16) -> Result<Value> {
    let host = raw
        .get("host")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("127.0.0.1")
        .trim();
    let port = raw
        .get("port")
        .and_then(|v| v.as_u64())
        .map(|p| p as u16)
        .unwrap_or(default_port);
    if port == 0 {
        return Err(MyStackError::Validation("Cổng database không hợp lệ.".into()));
    }
    let user = raw
        .get("user")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("root");
    let password = raw
        .get("password")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    Ok(json!({
        "host": host,
        "port": port,
        "user": user,
        "password": password
    }))
}

pub fn suggest_database(databases: &[String]) -> String {
    databases
        .iter()
        .find(|d| d.to_ascii_lowercase().contains("nasani"))
        .or_else(|| databases.iter().find(|d| d.to_ascii_lowercase().contains("core")))
        .or_else(|| databases.first())
        .cloned()
        .unwrap_or_default()
}

pub fn list_databases(client: &DatabaseClient) -> Result<Value> {
    let all = client.list()?;
    let filtered: Vec<String> = all
        .iter()
        .filter(|n| !SYSTEM_DBS.contains(&n.to_ascii_lowercase().as_str()))
        .cloned()
        .collect();
    let databases = if filtered.is_empty() { all } else { filtered };
    let suggested = suggest_database(&databases);
    Ok(json!({ "databases": databases, "suggested": suggested }))
}

pub fn detect_table_language_columns(
    table_name: &str,
    columns: &[(String, String)],
    source_lang: &str,
) -> Result<Option<Value>> {
    let lang = validate_lang_key(source_lang)?;
    let mut dup_cols = Vec::new();
    let mut row_cols = Vec::new();
    for (col_name, col_type) in columns {
        let lower = col_name.to_ascii_lowercase();
        if ROW_CLONE_COLUMNS.contains(&lower.as_str()) {
            row_cols.push(json!({ "name": col_name, "type": col_type }));
        }
        let suffix_us = format!("_{}", lang);
        if lower.ends_with(&suffix_us) && lower.len() > suffix_us.len() {
            let prefix = &col_name[..col_name.len() - suffix_us.len()];
            dup_cols.push(json!({
                "name": col_name,
                "type": col_type,
                "prefix": prefix,
                "separator": "_",
                "lang": lang
            }));
            continue;
        }
        if lower.ends_with(&lang) && lower.len() > lang.len() {
            let prefix_lower = &lower[..lower.len() - lang.len()];
            if STANDARD_PREFIXES.contains(&prefix_lower) {
                dup_cols.push(json!({
                    "name": col_name,
                    "type": col_type,
                    "prefix": &col_name[..prefix_lower.len()],
                    "separator": "",
                    "lang": lang
                }));
            }
        }
    }
    if !dup_cols.is_empty() {
        return Ok(Some(json!({
            "table": table_name,
            "mode": "column_duplicate",
            "columns": dup_cols
        })));
    }
    if !row_cols.is_empty() {
        return Ok(Some(json!({
            "table": table_name,
            "mode": "row_clone",
            "columns": row_cols
        })));
    }
    Ok(None)
}

pub fn parse_sql_schema(sql_content: &str) -> Vec<(String, Vec<(String, String)>)> {
    static TBL_RE: OnceLock<Regex> = OnceLock::new();
    static COL_RE: OnceLock<Regex> = OnceLock::new();
    let tbl_re = TBL_RE.get_or_init(|| {
        Regex::new(r"(?is)CREATE\s+TABLE\s+(?:IF\s+NOT\s+EXISTS\s+)?`?([a-zA-Z0-9_$]+)`?\s*\((.*?)\)\s*(?:ENGINE|DEFAULT|;|\n)").unwrap()
    });
    let col_re = COL_RE.get_or_init(|| {
        Regex::new(r"(?m)^\s*`([a-zA-Z0-9_$]+)`\s+([a-zA-Z0-9(),'\s]+)").unwrap()
    });
    let mut tables = Vec::new();
    for caps in tbl_re.captures_iter(sql_content) {
        let tbl_name = caps[1].to_string();
        let body = &caps[2];
        let mut cols = Vec::new();
        for c in col_re.captures_iter(body) {
            cols.push((c[1].to_string(), c[2].trim().to_string()));
        }
        if !cols.is_empty() {
            tables.push((tbl_name, cols));
        }
    }
    tables
}

pub fn scan_language_fields(
    client: Option<&DatabaseClient>,
    database: &str,
    source_lang: &str,
    fallback_sql: Option<&Path>,
) -> Result<Value> {
    let lang = validate_lang_key(source_lang)?;
    let mut detected = Vec::new();

    if let (Some(db), false) = (client, database.trim().is_empty()) {
        let valid_db = validate_db_name(database)?;
        let query = format!(
            "SELECT TABLE_NAME, COLUMN_NAME, COLUMN_TYPE FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = '{}' ORDER BY TABLE_NAME, ORDINAL_POSITION",
            valid_db
        );
        if let Ok(res) = db.execute_query(&valid_db, &query, false, 5000) {
            let mut by_tbl: std::collections::BTreeMap<String, Vec<(String, String)>> =
                std::collections::BTreeMap::new();
            for row in res.rows {
                if row.len() >= 3 {
                    by_tbl
                        .entry(row[0].clone())
                        .or_default()
                        .push((row[1].clone(), row[2].clone()));
                }
            }
            for (tbl, cols) in by_tbl {
                if let Some(info) = detect_table_language_columns(&tbl, &cols, &lang)? {
                    detected.push(info);
                }
            }
            return Ok(json!({ "source": "live", "database": valid_db, "tables": detected }));
        }
    }

    if let Some(sql_path) = fallback_sql {
        if sql_path.exists() {
            let raw = fs::read_to_string(sql_path).unwrap_or_default();
            for (tbl, cols) in parse_sql_schema(&raw) {
                if let Some(info) = detect_table_language_columns(&tbl, &cols, &lang)? {
                    detected.push(info);
                }
            }
            return Ok(json!({ "source": "sql_fallback", "database": database, "tables": detected }));
        }
    }

    Ok(json!({ "source": "empty", "database": database, "tables": detected }))
}

pub fn execute_multi_language(
    client: &DatabaseClient,
    database: &str,
    source_lang: &str,
    target_lang: &str,
    selected_tables: &[String],
) -> Result<Value> {
    let valid_db = validate_db_name(database)?;
    let src = validate_lang_key(source_lang)?;
    let dst = validate_lang_key(target_lang)?;
    if src == dst {
        return Err(MyStackError::Validation(
            "Ngôn ngữ đích phải khác ngôn ngữ gốc.".into(),
        ));
    }
    let scan = scan_language_fields(Some(client), &valid_db, &src, None)?;
    let tables = scan
        .get("tables")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut updated = Vec::new();
    for tbl_val in tables {
        let tbl_name = tbl_val["table"].as_str().unwrap_or("");
        if !selected_tables.is_empty() && !selected_tables.iter().any(|t| t == tbl_name) {
            continue;
        }
        if tbl_val["mode"].as_str() == Some("column_duplicate") {
            if let Some(cols) = tbl_val["columns"].as_array() {
                for col in cols {
                    let prefix = col["prefix"].as_str().unwrap_or("");
                    let sep = col["separator"].as_str().unwrap_or("");
                    let src_col = col["name"].as_str().unwrap_or("");
                    let col_type = col["type"].as_str().unwrap_or("varchar(255)");
                    let dst_col = format!("{}{}{}", prefix, sep, dst);
                    let alter = format!(
                        "ALTER TABLE `{}`.`{}` ADD COLUMN IF NOT EXISTS `{}` {} NULL AFTER `{}`",
                        valid_db, tbl_name, dst_col, col_type, src_col
                    );
                    let _ = client.execute_query(&valid_db, &alter, true, 10);
                }
                updated.push(tbl_name.to_string());
            }
        }
    }
    Ok(json!({ "database": valid_db, "sourceLang": src, "targetLang": dst, "updatedTables": updated }))
}

pub fn sync_config_app_langs(directory: &Path, target_lang: &str, label: &str) -> Result<Value> {
    let lang = validate_lang_key(target_lang)?;
    let app_file = directory.join("config").join("app.php");
    if !app_file.exists() {
        return Ok(json!({ "updated": false, "reason": "Không tìm thấy config/app.php." }));
    }
    let raw = fs::read_to_string(&app_file)?;
    if raw.contains(&format!("'{}' =>", lang)) || raw.contains(&format!("\"{}\" =>", lang)) {
        return Ok(json!({ "updated": false, "reason": "Ngôn ngữ đã tồn tại." }));
    }
    let display = if label.trim().is_empty() {
        lang.to_ascii_uppercase()
    } else {
        label.trim().to_string()
    };
    static LANGS_RE: OnceLock<Regex> = OnceLock::new();
    let re = LANGS_RE.get_or_init(|| Regex::new(r"('langs'\s*=>\s*\[)([\s\S]*?)(\])").unwrap());
    if let Some(caps) = re.captures(&raw) {
        let updated = format!(
            "{}{}\n        '{}' => '{}',\n    {}",
            &caps[1],
            caps[2].trim_end(),
            lang,
            display.replace('\'', ""),
            &caps[3]
        );
        let next = re.replace(&raw, updated.as_str()).into_owned();
        write_text_atomic(&app_file, &next, true)?;
        return Ok(json!({ "updated": true, "lang": lang }));
    }
    Ok(json!({ "updated": false, "reason": "Không tìm thấy mảng 'langs' trong config/app.php." }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_column_duplicate_and_syncs_config() {
        let cols = vec![
            ("id".into(), "int".into()),
            ("namevi".into(), "varchar(255)".into()),
            ("desc_vi".into(), "text".into()),
        ];
        let info = detect_table_language_columns("table_product", &cols, "vi")
            .unwrap()
            .unwrap();
        assert_eq!(info["mode"], "column_duplicate");
        assert_eq!(info["columns"].as_array().unwrap().len(), 2);

        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("config")).unwrap();
        fs::write(
            tmp.path().join("config/app.php"),
            "<?php return ['langs' => ['vi' => 'Tiếng Việt']];",
        )
        .unwrap();
        let r1 = sync_config_app_langs(tmp.path(), "en", "English").unwrap();
        assert_eq!(r1["updated"], true);
        let r2 = sync_config_app_langs(tmp.path(), "en", "English").unwrap();
        assert_eq!(r2["updated"], false);
    }
}
