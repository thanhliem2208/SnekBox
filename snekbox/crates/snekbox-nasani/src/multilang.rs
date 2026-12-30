use snekbox_core::{sanitize_secret_text, SnekBoxError, Result};
use snekbox_database::{escape_sql_string, validate_db_name, DatabaseClient};
use snekbox_storage::write_text_atomic;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::BTreeMap;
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
const SCAN_LIMIT: usize = 50_000;

#[derive(Debug, Clone)]
struct ColumnMeta {
    name: String,
    col_type: String,
    nullable: bool,
    extra: String,
    col_key: String,
}

pub fn validate_lang_key(key: &str) -> Result<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^[a-z0-9_]{1,20}$").unwrap());
    if !re.is_match(key) {
        return Err(SnekBoxError::Validation(
            "Mã ngôn ngữ chỉ chứa chữ thường a-z, số 0-9 và gạch dưới (_), tối đa 20 ký tự.".into(),
        ));
    }
    Ok(key.to_string())
}

fn validate_ident(name: &str) -> Result<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^[a-zA-Z0-9_$]{1,64}$").unwrap());
    if !re.is_match(name) {
        return Err(SnekBoxError::Validation(format!(
            "Tên bảng/cột SQL không hợp lệ: '{}'.",
            name
        )));
    }
    Ok(name.to_string())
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
        return Err(SnekBoxError::Validation("Cổng database không hợp lệ.".into()));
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

fn detect_table_language_columns_detailed(
    table_name: &str,
    columns: &[ColumnMeta],
    source_lang: &str,
) -> Result<Option<Value>> {
    let lang = validate_lang_key(source_lang)?;
    let mut dup_cols = Vec::new();
    let mut row_cols = Vec::new();
    let all_col_names: Vec<String> = columns.iter().map(|c| c.name.clone()).collect();
    for col in columns {
        let lower = col.name.to_ascii_lowercase();
        if ROW_CLONE_COLUMNS.contains(&lower.as_str()) {
            row_cols.push(json!({
                "name": col.name,
                "type": col.col_type,
                "nullable": col.nullable,
                "extra": col.extra,
                "columnKey": col.col_key
            }));
        }
        let suffix_us = format!("_{}", lang);
        if lower.ends_with(&suffix_us) && lower.len() > suffix_us.len() {
            let prefix = &col.name[..col.name.len() - suffix_us.len()];
            dup_cols.push(json!({
                "name": col.name,
                "type": col.col_type,
                "prefix": prefix,
                "separator": "_",
                "lang": lang,
                "nullable": col.nullable,
                "extra": col.extra,
                "columnKey": col.col_key
            }));
            continue;
        }
        if lower.ends_with(&lang) && lower.len() > lang.len() {
            let prefix_lower = &lower[..lower.len() - lang.len()];
            if STANDARD_PREFIXES.contains(&prefix_lower) {
                dup_cols.push(json!({
                    "name": col.name,
                    "type": col.col_type,
                    "prefix": &col.name[..prefix_lower.len()],
                    "separator": "",
                    "lang": lang,
                    "nullable": col.nullable,
                    "extra": col.extra,
                    "columnKey": col.col_key
                }));
            }
        }
    }
    if !dup_cols.is_empty() {
        return Ok(Some(json!({
            "table": table_name,
            "mode": "column_duplicate",
            "columns": dup_cols,
            "allColumnNames": all_col_names,
            "autoIncrementColumns": columns.iter().filter(|c| c.extra.to_ascii_lowercase().contains("auto_increment")).map(|c| c.name.clone()).collect::<Vec<_>>()
        })));
    }
    if !row_cols.is_empty() {
        return Ok(Some(json!({
            "table": table_name,
            "mode": "row_clone",
            "columns": row_cols,
            "allColumnNames": all_col_names,
            "autoIncrementColumns": columns.iter().filter(|c| c.extra.to_ascii_lowercase().contains("auto_increment")).map(|c| c.name.clone()).collect::<Vec<_>>()
        })));
    }
    Ok(None)
}

pub fn detect_table_language_columns(
    table_name: &str,
    columns: &[(String, String)],
    source_lang: &str,
) -> Result<Option<Value>> {
    let metas: Vec<ColumnMeta> = columns
        .iter()
        .map(|(name, col_type)| ColumnMeta {
            name: name.clone(),
            col_type: col_type.clone(),
            nullable: true,
            extra: String::new(),
            col_key: String::new(),
        })
        .collect();
    detect_table_language_columns_detailed(table_name, &metas, source_lang)
}

fn find_matching_paren(input: &str, open_idx: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    if bytes.get(open_idx) != Some(&b'(') {
        return None;
    }
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escape = false;
    for (offset, ch) in input[open_idx..].char_indices() {
        if escape {
            escape = false;
            continue;
        }
        if let Some(q) = quote {
            if ch == '\\' && q != '`' {
                escape = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' | '`' => quote = Some(ch),
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(open_idx + offset);
                }
            }
            _ => {}
        }
    }
    None
}

fn split_top_level_commas(body: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escape = false;
    let mut start = 0usize;
    for (idx, ch) in body.char_indices() {
        if escape {
            escape = false;
            continue;
        }
        if let Some(q) = quote {
            if ch == '\\' && q != '`' {
                escape = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' | '`' => quote = Some(ch),
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&body[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    if start < body.len() {
        parts.push(&body[start..]);
    }
    parts
}

pub fn parse_sql_schema(sql_content: &str) -> Vec<(String, Vec<(String, String)>)> {
    static TBL_HEAD_RE: OnceLock<Regex> = OnceLock::new();
    static COL_DEF_RE: OnceLock<Regex> = OnceLock::new();
    let head_re = TBL_HEAD_RE.get_or_init(|| {
        Regex::new(r"(?is)CREATE\s+TABLE\s+(?:IF\s+NOT\s+EXISTS\s+)?(?:`[a-zA-Z0-9_$]+`\.)?`?([a-zA-Z0-9_$]+)`?\s*\(").unwrap()
    });
    let col_re = COL_DEF_RE.get_or_init(|| {
        Regex::new(r"(?is)^`?([a-zA-Z0-9_$]+)`?\s+([a-zA-Z]+(?:\s*\([^)]*\))?(?:\s+unsigned|\s+zerofill|\s+binary)*)").unwrap()
    });

    let mut tables = Vec::new();
    let mut cursor = 0usize;
    while cursor < sql_content.len() {
        let Some(caps) = head_re.captures(&sql_content[cursor..]) else {
            break;
        };
        let m = caps.get(0).unwrap();
        let tbl_name = caps[1].to_string();
        let open_paren = cursor + m.end() - 1;
        let Some(close_paren) = find_matching_paren(sql_content, open_paren) else {
            cursor += m.end();
            continue;
        };
        let body = &sql_content[open_paren + 1..close_paren];
        let mut cols = Vec::new();
        for raw_part in split_top_level_commas(body) {
            let trimmed = raw_part.trim();
            if trimmed.is_empty() {
                continue;
            }
            let upper = trimmed.to_ascii_uppercase();
            if upper.starts_with("PRIMARY ")
                || upper.starts_with("KEY ")
                || upper.starts_with("KEY(")
                || upper.starts_with("INDEX ")
                || upper.starts_with("INDEX(")
                || upper.starts_with("UNIQUE ")
                || upper.starts_with("FULLTEXT ")
                || upper.starts_with("SPATIAL ")
                || upper.starts_with("CONSTRAINT ")
                || upper.starts_with("FOREIGN ")
                || upper.starts_with("CHECK ")
                || upper.starts_with("CHECK(")
            {
                continue;
            }
            if let Some(cc) = col_re.captures(trimmed) {
                cols.push((cc[1].to_string(), cc[2].trim().to_string()));
            }
        }
        if !cols.is_empty() {
            tables.push((tbl_name, cols));
        }
        cursor = close_paren + 1;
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
    let mut warning = String::new();

    if let (Some(db), false) = (client, database.trim().is_empty()) {
        let valid_db = validate_db_name(database)?;
        let query = format!(
            "SELECT TABLE_NAME, COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, EXTRA, COLUMN_KEY FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = '{}' ORDER BY TABLE_NAME, ORDINAL_POSITION",
            valid_db
        );
        match db.execute_query(&valid_db, &query, false, SCAN_LIMIT) {
            Ok(res) => {
                if res.truncated {
                    warning = "Số lượng cột vượt giới hạn 50.000 dòng, kết quả có thể chưa đầy đủ.".into();
                }
                let mut by_tbl: BTreeMap<String, Vec<ColumnMeta>> = BTreeMap::new();
                for row in res.rows {
                    if row.len() >= 3 {
                        let nullable = row
                            .get(3)
                            .map(|s| s.eq_ignore_ascii_case("YES"))
                            .unwrap_or(true);
                        let extra = row.get(4).cloned().unwrap_or_default();
                        let col_key = row.get(5).cloned().unwrap_or_default();
                        by_tbl.entry(row[0].clone()).or_default().push(ColumnMeta {
                            name: row[1].clone(),
                            col_type: row[2].clone(),
                            nullable,
                            extra,
                            col_key,
                        });
                    }
                }
                for (tbl, cols) in by_tbl {
                    if let Some(info) = detect_table_language_columns_detailed(&tbl, &cols, &lang)? {
                        detected.push(info);
                    }
                }
                return Ok(json!({
                    "source": "database",
                    "database": valid_db,
                    "sourceLang": lang,
                    "warning": warning,
                    "fallbackFile": "",
                    "tables": detected
                }));
            }
            Err(e) => {
                warning = format!(
                    "Không đọc được schema trực tiếp từ DB: {}",
                    sanitize_secret_text(&e.to_string())
                );
            }
        }
    }

    if let Some(sql_path) = fallback_sql {
        if sql_path.exists() {
            let raw = fs::read_to_string(sql_path).unwrap_or_default();
            for (tbl, cols) in parse_sql_schema(&raw) {
                let metas: Vec<ColumnMeta> = cols
                    .into_iter()
                    .map(|(name, col_type)| ColumnMeta {
                        name,
                        col_type,
                        nullable: true,
                        extra: String::new(),
                        col_key: String::new(),
                    })
                    .collect();
                if let Some(info) = detect_table_language_columns_detailed(&tbl, &metas, &lang)? {
                    detected.push(info);
                }
            }
            return Ok(json!({
                "source": "sql_fallback",
                "database": database,
                "sourceLang": lang,
                "warning": if warning.is_empty() { "Đang dùng file SQL mẫu do chưa kết nối trực tiếp được database.".into() } else { warning },
                "fallbackFile": sql_path.display().to_string(),
                "tables": detected
            }));
        }
    }

    Ok(json!({
        "source": "empty",
        "database": database,
        "sourceLang": lang,
        "warning": warning,
        "fallbackFile": "",
        "tables": detected
    }))
}

pub fn preview_multi_language(
    client: &DatabaseClient, database: &str, source_lang: &str, target_lang: &str, selected: &[String],
) -> Result<Value> {
    let database = validate_db_name(database)?;
    let source = validate_lang_key(source_lang)?;
    let target = validate_lang_key(target_lang)?;
    if source == target || selected.is_empty() {
        return Err(SnekBoxError::Validation("Chọn ngôn ngữ đích khác nguồn và ít nhất một bảng.".into()));
    }
    let scan = scan_language_fields(Some(client), &database, &source, None)?;
    if scan["source"] != "database" || scan["warning"].as_str().is_some_and(|warning| !warning.is_empty()) {
        return Err(SnekBoxError::Service(scan["warning"].as_str().filter(|warning| !warning.is_empty())
            .unwrap_or("Không đọc được cấu trúc database.").into()));
    }
    let schema: Vec<_> = scan["tables"].as_array().into_iter().flatten()
        .filter(|item| selected.iter().any(|name| item["table"].as_str() == Some(name.as_str())))
        .collect();
    if schema.len() != selected.len() {
        return Err(SnekBoxError::Conflict("Danh sách bảng đã thay đổi. Hãy quét lại.".into()));
    }
    let mut details = Vec::new();
    for table in &schema {
        let name = validate_ident(table["table"].as_str().unwrap_or_default())?;
        let columns = table["columns"].as_array().ok_or_else(|| SnekBoxError::Validation("Thiếu cột ngôn ngữ.".into()))?;
        let (adds, rows) = if table["mode"] == "row_clone" {
            let column = validate_ident(columns.first().and_then(|col| col["name"].as_str()).unwrap_or_default())?;
            let sql = format!(
                "SELECT COUNT(CASE WHEN `{column}` = '{source}' THEN 1 END), COUNT(CASE WHEN `{column}` = '{target}' THEN 1 END) FROM `{name}`"
            );
            let counts = client.execute_query(&database, &sql, false, 1)?;
            let row = counts.rows.first().filter(|row| row.len() == 2)
                .ok_or_else(|| SnekBoxError::Service(format!("Không đọc được số dòng từ {name}.")))?;
            let source_rows: u64 = row[0].parse().map_err(|_| SnekBoxError::Service(format!("Số dòng nguồn của {name} không hợp lệ.")))?;
            let target_rows: u64 = row[1].parse().map_err(|_| SnekBoxError::Service(format!("Số dòng đích của {name} không hợp lệ.")))?;
            details.push(json!({ "table": name, "columns": 0, "rows": if target_rows == 0 { source_rows } else { 0 }, "existingRows": target_rows }));
            continue;
        } else {
            let existing = table["allColumnNames"].as_array().unwrap();
            let adds = columns.iter().map(|column| format!(
                "{}{}{}", column["prefix"].as_str().unwrap_or_default(), column["separator"].as_str().unwrap_or_default(), target
            )).filter(|column| !existing.iter().any(|item| item.as_str().is_some_and(|name| name.eq_ignore_ascii_case(column)))).count();
            (adds, 0)
        };
        details.push(json!({ "table": name, "columns": adds, "rows": rows }));
    }
    Ok(json!({
        "database": database, "endpoint": client.endpoint(), "sourceLang": source, "targetLang": target,
        "schema": schema, "details": details
    }))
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
        return Err(SnekBoxError::Validation(
            "Ngôn ngữ đích phải khác ngôn ngữ gốc.".into(),
        ));
    }
    if selected_tables.is_empty() {
        return Err(SnekBoxError::Validation(
            "Vui lòng chọn ít nhất 1 bảng cần xử lý.".into(),
        ));
    }

    let scan = scan_language_fields(Some(client), &valid_db, &src, None)?;
    if scan["source"].as_str() != Some("database") {
        let warn = scan["warning"].as_str().unwrap_or("Không kết nối được database.");
        return Err(SnekBoxError::Service(warn.to_string()));
    }
    let tables = scan
        .get("tables")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let mut updated_tables = Vec::new();
    let mut columns_created = 0usize;
    let mut rows_updated = 0usize;
    let mut tables_processed = 0usize;
    let mut details = Vec::new();
    let mut logs = Vec::new();

    for tbl_val in tables {
        let tbl_name = tbl_val["table"].as_str().unwrap_or("");
        if !selected_tables.iter().any(|t| t == tbl_name) {
            continue;
        }
        let valid_tbl = validate_ident(tbl_name)?;
        let mode = tbl_val["mode"].as_str().unwrap_or("column_duplicate");
        tables_processed += 1;

        if mode == "column_duplicate" {
            let mut tbl_created = 0usize;
            if let Some(cols) = tbl_val["columns"].as_array() {
                for col in cols {
                    let prefix = col["prefix"].as_str().unwrap_or("");
                    let sep = col["separator"].as_str().unwrap_or("");
                    let src_col = validate_ident(col["name"].as_str().unwrap_or(""))?;
                    let col_type = col["type"].as_str().unwrap_or("varchar(255)");
                    let dst_col = validate_ident(&format!("{}{}{}", prefix, sep, dst))?;

                    let exists_sql = format!(
                        "SELECT COUNT(*) FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = '{}' AND TABLE_NAME = '{}' AND COLUMN_NAME = '{}'",
                        escape_sql_string(&valid_db),
                        escape_sql_string(&valid_tbl),
                        escape_sql_string(&dst_col)
                    );
                    let already_exists = client
                        .execute_query(&valid_db, &exists_sql, false, 1)?
                        .rows
                        .first()
                        .and_then(|r| r.first())
                        .and_then(|v| v.parse::<u64>().ok())
                        .unwrap_or(0)
                        > 0;

                    if already_exists {
                        logs.push(format!("[BỎ QUA] {}.{} đã tồn tại.", valid_tbl, dst_col));
                        continue;
                    }

                    let alter = format!(
                        "ALTER TABLE `{}`.`{}` ADD COLUMN `{}` {} NULL AFTER `{}`",
                        valid_db, valid_tbl, dst_col, col_type, src_col
                    );
                    client
                        .execute_query(&valid_db, &alter, true, 10)
                        .map_err(|e| {
                            SnekBoxError::Service(format!(
                                "Lỗi thêm cột {}.{}: {}",
                                valid_tbl,
                                dst_col,
                                sanitize_secret_text(&e.to_string())
                            ))
                        })?;
                    columns_created += 1;
                    tbl_created += 1;
                    logs.push(format!("[OK] Đã thêm cột `{}` ({}) vào `{}`.", dst_col, col_type, valid_tbl));
                }
            }
            if tbl_created > 0 {
                updated_tables.push(valid_tbl.clone());
            }
            details.push(json!({
                "table": valid_tbl,
                "mode": mode,
                "columnsCreated": tbl_created,
                "rowsUpdated": 0
            }));
        } else if mode == "row_clone" {
            let Some(lang_col_raw) = tbl_val["columns"]
                .as_array()
                .and_then(|a| a.first())
                .and_then(|c| c.get("name"))
                .and_then(|v| v.as_str())
            else {
                continue;
            };
            let lang_col = validate_ident(lang_col_raw)?;
            let count_dst_sql = format!(
                "SELECT COUNT(*) FROM `{}`.`{}` WHERE `{}` = '{}'",
                valid_db,
                valid_tbl,
                lang_col,
                escape_sql_string(&dst)
            );
            let dst_count = client
                .execute_query(&valid_db, &count_dst_sql, false, 1)?
                .rows
                .first()
                .and_then(|r| r.first())
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0);
            if dst_count > 0 {
                logs.push(format!(
                    "[BỎ QUA] `{}` đã có {} dòng cho ngôn ngữ '{}'.",
                    valid_tbl, dst_count, dst
                ));
                details.push(json!({
                    "table": valid_tbl,
                    "mode": mode,
                    "columnsCreated": 0,
                    "rowsUpdated": 0
                }));
                continue;
            }

            let auto_cols: Vec<String> = tbl_val["autoIncrementColumns"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            let all_cols: Vec<String> = tbl_val["allColumnNames"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(|s| s.to_string()))
                        .filter(|name| !auto_cols.contains(name))
                        .collect()
                })
                .unwrap_or_default();
            if all_cols.is_empty() {
                logs.push(format!("[BỎ QUA] `{}` không có cột hợp lệ để nhân bản dòng.", valid_tbl));
                continue;
            }
            let mut insert_cols = Vec::new();
            let mut select_exprs = Vec::new();
            for col_name in &all_cols {
                let vc = validate_ident(col_name)?;
                insert_cols.push(format!("`{}`", vc));
                if vc == lang_col {
                    select_exprs.push(format!("'{}'", escape_sql_string(&dst)));
                } else {
                    select_exprs.push(format!("`{}`", vc));
                }
            }
            let insert_sql = format!(
                "INSERT INTO `{}`.`{}` ({}) SELECT {} FROM `{}`.`{}` WHERE `{}` = '{}'",
                valid_db,
                valid_tbl,
                insert_cols.join(", "),
                select_exprs.join(", "),
                valid_db,
                valid_tbl,
                lang_col,
                escape_sql_string(&src)
            );
            client
                .execute_query(&valid_db, &insert_sql, true, 10)
                .map_err(|e| {
                    SnekBoxError::Service(format!(
                        "Lỗi nhân bản dòng trong bảng {}: {}",
                        valid_tbl,
                        sanitize_secret_text(&e.to_string())
                    ))
                })?;
            let inserted = client
                .execute_query(&valid_db, &count_dst_sql, false, 1)?
                .rows
                .first()
                .and_then(|r| r.first())
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(0);
            rows_updated += inserted;
            if inserted > 0 {
                updated_tables.push(valid_tbl.clone());
            }
            logs.push(format!(
                "[OK] Đã nhân bản {} dòng '{}' -> '{}' trong bảng `{}`.",
                inserted, src, dst, valid_tbl
            ));
            details.push(json!({
                "table": valid_tbl,
                "mode": mode,
                "columnsCreated": 0,
                "rowsUpdated": inserted
            }));
        }
    }

    Ok(json!({
        "database": valid_db,
        "sourceLang": src,
        "targetLang": dst,
        "columnsCreated": columns_created,
        "rowsUpdated": rows_updated,
        "tablesProcessed": tables_processed,
        "updatedTables": updated_tables,
        "details": details,
        "logs": logs
    }))
}

fn default_lang_label(lang: &str) -> String {
    match lang.to_ascii_lowercase().as_str() {
        "vi" => "Tiếng Việt".into(),
        "en" => "English".into(),
        "cn" | "zh" => "中文".into(),
        "ja" | "jp" => "日本語".into(),
        "ko" | "kr" => "한국어".into(),
        "fr" => "Français".into(),
        "de" => "Deutsch".into(),
        "es" => "Español".into(),
        "th" => "ไทย".into(),
        other => other.to_ascii_uppercase(),
    }
}

fn strip_php_comments(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    let mut quote: Option<char> = None;
    while let Some(ch) = chars.next() {
        if let Some(q) = quote {
            out.push(ch);
            if ch == '\\' {
                if let Some(n) = chars.next() {
                    out.push(n);
                }
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => {
                quote = Some(ch);
                out.push(ch);
            }
            '/' if chars.peek() == Some(&'/') => {
                chars.next();
                for c in chars.by_ref() {
                    if c == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                while let Some(c) = chars.next() {
                    if c == '\n' {
                        out.push('\n');
                    } else if c == '*' && chars.peek() == Some(&'/') {
                        chars.next();
                        break;
                    }
                }
            }
            '#' => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            _ => out.push(ch),
        }
    }
    out
}

fn find_langs_array_bounds(raw: &str) -> Option<(usize, usize)> {
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    let mut quote: Option<char> = None;
    while i < raw.len() {
        let ch = raw[i..].chars().next()?;
        let clen = ch.len_utf8();
        if let Some(q) = quote {
            if ch == '\\' {
                i += clen;
                if i < raw.len() {
                    let nlen = raw[i..].chars().next()?.len_utf8();
                    i += nlen;
                }
                continue;
            }
            if ch == q {
                quote = None;
            }
            i += clen;
            continue;
        }
        if ch == '/' && bytes.get(i + 1) == Some(&b'/') {
            while i < raw.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if ch == '#' {
            while i < raw.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if ch == '/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < raw.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(raw.len());
            continue;
        }
        if ch == '\'' || ch == '"' {
            let rest = &raw[i..];
            static LANG_KEY_START: OnceLock<Regex> = OnceLock::new();
            let re = LANG_KEY_START
                .get_or_init(|| Regex::new(r#"^['"]langs['"]\s*=>\s*\["#).unwrap());
            if let Some(m) = re.find(rest) {
                let open_idx = i + m.end() - 1;
                let mut depth = 0usize;
                let mut j = open_idx;
                let mut inner_quote: Option<char> = None;
                while j < raw.len() {
                    let cj = raw[j..].chars().next()?;
                    let cjlen = cj.len_utf8();
                    if let Some(iq) = inner_quote {
                        if cj == '\\' {
                            j += cjlen;
                            if j < raw.len() {
                                j += raw[j..].chars().next()?.len_utf8();
                            }
                            continue;
                        }
                        if cj == iq {
                            inner_quote = None;
                        }
                        j += cjlen;
                        continue;
                    }
                    if cj == '\'' || cj == '"' {
                        inner_quote = Some(cj);
                    } else if cj == '[' {
                        depth += 1;
                    } else if cj == ']' {
                        depth -= 1;
                        if depth == 0 {
                            return Some((open_idx + 1, j));
                        }
                    }
                    j += cjlen;
                }
                return None;
            }
            quote = Some(ch);
        }
        i += clen;
    }
    None
}

pub fn sync_config_app_langs(directory: &Path, target_lang: &str, label: &str) -> Result<Value> {
    let lang = validate_lang_key(target_lang)?;
    let display = if label.trim().is_empty() {
        default_lang_label(&lang)
    } else {
        label.trim().to_string()
    };
    let app_file = directory.join("config").join("app.php");
    if !app_file.exists() {
        return Ok(json!({
            "updated": false,
            "alreadyExists": false,
            "lang": lang,
            "label": display,
            "path": app_file.display().to_string(),
            "reason": "Không tìm thấy config/app.php."
        }));
    }
    let raw = fs::read_to_string(&app_file)?;
    let eol = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let Some((inner_start, inner_end)) = find_langs_array_bounds(&raw) else {
        return Ok(json!({
            "updated": false,
            "alreadyExists": false,
            "lang": lang,
            "label": display,
            "path": app_file.display().to_string(),
            "reason": "Không tìm thấy mảng 'langs' trong config/app.php."
        }));
    };
    let inner = &raw[inner_start..inner_end];
    let inner_clean = strip_php_comments(inner);
    let exists_re = Regex::new(&format!(r#"['"]{}['"]\s*=>"#, regex::escape(&lang))).unwrap();
    if exists_re.is_match(&inner_clean) {
        return Ok(json!({
            "updated": false,
            "alreadyExists": true,
            "lang": lang,
            "label": display,
            "path": app_file.display().to_string(),
            "reason": "Ngôn ngữ đã tồn tại."
        }));
    }
    let trimmed_end = inner.trim_end();
    let escaped_label = display.replace('\\', "\\\\").replace('\'', "\\'");
    let needs_comma = !trimmed_end.is_empty() && !trimmed_end.ends_with(',');
    let prefix_body = if needs_comma {
        format!("{},", trimmed_end)
    } else {
        trimmed_end.to_string()
    };
    let new_inner = format!(
        "{}{}        '{}' => '{}',{}    ",
        prefix_body, eol, lang, escaped_label, eol
    );
    let next = format!("{}{}{}", &raw[..inner_start], new_inner, &raw[inner_end..]);
    write_text_atomic(&app_file, &next, true)?;
    Ok(json!({
        "updated": true,
        "alreadyExists": false,
        "lang": lang,
        "label": display,
        "path": app_file.display().to_string()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires an isolated MySQL or MariaDB instance"]
    fn multilang_checks_both_modes_on_live_database() {
        use snekbox_database::DatabaseConnectionOptions;

        let port = std::env::var("SNEKBOX_TEST_DB_PORT").unwrap().parse().unwrap();
        let client = DatabaseClient::new(DatabaseConnectionOptions {
            client_exe: std::env::var("SNEKBOX_TEST_DB_CLIENT").unwrap().into(),
            dump_exe: std::env::var("SNEKBOX_TEST_DB_DUMP").unwrap().into(),
            host: "127.0.0.1".into(),
            port,
            user: "root".into(),
            password: String::new(),
        }).unwrap();
        let db = format!("sb_{}", uuid::Uuid::new_v4().simple());
        client.create(&db).unwrap();
        let run = || {
            for sql in [
                "CREATE TABLE news (id INT PRIMARY KEY, namevi VARCHAR(64))",
                "INSERT INTO news VALUES (1, 'Title')",
                "CREATE TABLE labels (id INT PRIMARY KEY AUTO_INCREMENT, lang VARCHAR(10), name VARCHAR(64))",
                "INSERT INTO labels (lang, name) VALUES ('vi', 'Label')",
            ] {
                client.execute_query(&db, sql, true, 10).unwrap();
            }
            let tables = vec!["news".into(), "labels".into()];
            let plan = preview_multi_language(&client, &db, "vi", "en", &tables).unwrap();
            assert_eq!(plan["endpoint"], format!("127.0.0.1:{port}"));
            assert!(plan["details"].as_array().unwrap().iter().any(|item| item["columns"] == 1));
            assert!(plan["details"].as_array().unwrap().iter().any(|item| item["rows"] == 1));
            let result = execute_multi_language(&client, &db, "vi", "en", &tables).unwrap();
            assert_eq!(result["columnsCreated"], 1);
            assert_eq!(result["rowsUpdated"], 1);
            let next = preview_multi_language(&client, &db, "vi", "en", &tables).unwrap();
            assert!(next["details"].as_array().unwrap().iter().all(|item| item["columns"] == 0 && item["rows"] == 0));
        };
        let result = std::panic::catch_unwind(run);
        client.drop(&db, &db).unwrap();
        result.unwrap();
    }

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
        assert_eq!(r2["alreadyExists"], true);
    }

    #[test]
    fn parses_sql_schema_with_nested_parens() {
        let sql = "CREATE TABLE `table_product` (`id` int(11) NOT NULL AUTO_INCREMENT, `namevi` varchar(255) DEFAULT NULL, `price` decimal(10,2) DEFAULT 0.00, PRIMARY KEY (`id`));";
        let parsed = parse_sql_schema(sql);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].0, "table_product");
        assert_eq!(parsed[0].1.len(), 3);
    }
}
