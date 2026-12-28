use serde_json::{json, Value};

pub fn tool_catalog() -> Vec<Value> {
    vec![
        json!({ "name": "get_status", "description": "Xem trạng thái dịch vụ và sức khỏe", "readOnly": true, "requiresConfirmation": false }),
        json!({ "name": "diagnose_issues", "description": "Chẩn đoán lỗi dịch vụ, cổng, hosts, PHP và DB", "readOnly": true, "requiresConfirmation": false }),
        json!({ "name": "start_all", "description": "Khởi động tất cả dịch vụ đã cài", "readOnly": false, "requiresConfirmation": false }),
        json!({ "name": "stop_all", "description": "Dừng tất cả dịch vụ đang chạy", "readOnly": false, "requiresConfirmation": false }),
        json!({ "name": "start_service", "description": "Khởi động một dịch vụ", "readOnly": false, "requiresConfirmation": false }),
        json!({ "name": "stop_service", "description": "Dừng một dịch vụ", "readOnly": false, "requiresConfirmation": false }),
        json!({ "name": "restart_service", "description": "Khởi động lại một dịch vụ", "readOnly": false, "requiresConfirmation": false }),
        json!({ "name": "get_logs", "description": "Xem dòng log gần nhất của dịch vụ", "readOnly": true, "requiresConfirmation": false }),
        json!({ "name": "clear_logs", "description": "Xóa file log của dịch vụ", "readOnly": false, "requiresConfirmation": true }),
        json!({ "name": "list_php_versions", "description": "Liệt kê các phiên bản PHP đã đăng ký", "readOnly": true, "requiresConfirmation": false }),
        json!({ "name": "list_sites", "description": "Liệt kê danh sách dự án cục bộ", "readOnly": true, "requiresConfirmation": false }),
        json!({ "name": "create_site", "description": "Tạo một site mới ở trạng thái tắt", "readOnly": false, "requiresConfirmation": false }),
        json!({ "name": "toggle_site", "description": "Bật hoặc tắt một site", "readOnly": false, "requiresConfirmation": false }),
        json!({ "name": "set_site_php", "description": "Đổi phiên bản PHP cho một site", "readOnly": false, "requiresConfirmation": false }),
        json!({ "name": "sync_hosts", "description": "Đồng bộ file hosts Windows qua UAC", "readOnly": false, "requiresConfirmation": true }),
        json!({ "name": "trust_ca", "description": "Cài đặt chứng chỉ CA cục bộ", "readOnly": false, "requiresConfirmation": true }),
        json!({ "name": "list_databases", "description": "Liệt kê các database hiện có", "readOnly": true, "requiresConfirmation": false }),
        json!({ "name": "create_database", "description": "Tạo một database mới", "readOnly": false, "requiresConfirmation": true }),
        json!({ "name": "backup_database", "description": "Sao lưu một database ra file SQL", "readOnly": false, "requiresConfirmation": false }),
        json!({ "name": "list_backups", "description": "Liệt kê các bản backup dự án", "readOnly": true, "requiresConfirmation": false }),
        json!({ "name": "storage_overview", "description": "Xem dung lượng 8 vùng dữ liệu workspace v2", "readOnly": true, "requiresConfirmation": false }),
    ]
}

pub fn requires_confirmation(tool_name: &str) -> bool {
    tool_catalog()
        .into_iter()
        .find(|t| t["name"].as_str() == Some(tool_name))
        .and_then(|t| t["requiresConfirmation"].as_bool())
        .unwrap_or(false)
}

fn detect_service_id(lower: &str) -> Option<&'static str> {
    for id in ["apache", "mariadb", "mysql", "mailpit", "redis", "nginx"] {
        if lower.contains(id) {
            return Some(id);
        }
    }
    None
}

fn last_token(input: &str) -> String {
    input
        .split_whitespace()
        .last()
        .unwrap_or("")
        .trim_matches(['"', '\'', '.', ',', ';'])
        .to_string()
}

pub fn parse_local_plan(prompt: &str) -> Value {
    let trimmed = prompt.trim();
    let lower = trimmed.to_ascii_lowercase();

    if lower == "/check" || lower.contains("kiểm tra lỗi") || lower.contains("chẩn đoán") {
        return json!({ "type": "tool", "tool": "diagnose_issues", "args": {} });
    }
    if lower == "/status" || lower.contains("trạng thái") {
        return json!({ "type": "tool", "tool": "get_status", "args": {} });
    }
    if lower == "/storage" || lower.contains("dung lượng") || lower.contains("ổ đĩa") {
        return json!({ "type": "tool", "tool": "storage_overview", "args": {} });
    }
    if lower == "/php" || lower.contains("phiên bản php") || lower.contains("danh sách php") {
        return json!({ "type": "tool", "tool": "list_php_versions", "args": {} });
    }
    if lower == "/sites" || lower.contains("danh sách site") || lower.contains("liệt kê site") || lower.contains("dự án") {
        return json!({ "type": "tool", "tool": "list_sites", "args": {} });
    }
    if lower == "/backups" || lower.contains("danh sách backup") || lower.contains("bản sao lưu") {
        return json!({ "type": "tool", "tool": "list_backups", "args": {} });
    }
    if lower == "/dbs" || lower == "/databases" || lower.contains("danh sách database") || lower.contains("danh sách db") {
        return json!({ "type": "tool", "tool": "list_databases", "args": {} });
    }
    if lower == "/hosts" || lower.contains("đồng bộ hosts") || lower.contains("dong bo hosts") {
        return json!({ "type": "tool", "tool": "sync_hosts", "args": {} });
    }
    if lower == "/ssl" || lower.contains("tin cậy ca") || lower.contains("chứng chỉ ca") {
        return json!({ "type": "tool", "tool": "trust_ca", "args": {} });
    }
    if lower.starts_with("/logs") || lower.contains("xem log") {
        let id = detect_service_id(&lower).unwrap_or("apache");
        return json!({ "type": "tool", "tool": "get_logs", "args": { "id": id, "count": 30 } });
    }
    if lower.starts_with("/clear-logs") || lower.contains("xóa log") {
        let id = detect_service_id(&lower).unwrap_or("apache");
        return json!({ "type": "tool", "tool": "clear_logs", "args": { "id": id } });
    }
    if lower.starts_with("khởi động lại ") || lower.starts_with("restart ") {
        if let Some(id) = detect_service_id(&lower) {
            return json!({ "type": "tool", "tool": "restart_service", "args": { "id": id } });
        }
    }
    if lower.starts_with("bật ") || lower.starts_with("chạy ") || lower.starts_with("/start") {
        if let Some(id) = detect_service_id(&lower) {
            return json!({ "type": "tool", "tool": "start_service", "args": { "id": id } });
        }
        return json!({ "type": "tool", "tool": "start_all", "args": {} });
    }
    if lower.starts_with("dừng ") || lower.starts_with("tắt ") || lower.starts_with("/stop") {
        if let Some(id) = detect_service_id(&lower) {
            return json!({ "type": "tool", "tool": "stop_service", "args": { "id": id } });
        }
        return json!({ "type": "tool", "tool": "stop_all", "args": {} });
    }
    if lower.starts_with("tạo site ") || lower.starts_with("create site ") {
        let name = last_token(trimmed).to_ascii_lowercase();
        if !name.is_empty() {
            return json!({ "type": "tool", "tool": "create_site", "args": { "name": name } });
        }
    }
    if lower.starts_with("tạo database ") || lower.starts_with("tạo db ") {
        let name = last_token(trimmed);
        if !name.is_empty() {
            return json!({ "type": "tool", "tool": "create_database", "args": { "name": name } });
        }
    }
    if lower.starts_with("sao lưu db ") || lower.starts_with("backup db ") {
        let name = last_token(trimmed);
        if !name.is_empty() {
            return json!({ "type": "tool", "tool": "backup_database", "args": { "name": name } });
        }
    }

    json!({
        "type": "reply",
        "message": "Lệnh nhanh: /check, /status, /sites, /php, /storage, /dbs, /backups, /logs apache, /start, /stop, /hosts, hoặc nhập tiếng Việt như 'bật apache', 'sao lưu db shop', 'tạo site demo'.",
        "suggestions": ["/check", "/status", "/storage"]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_local_slash_and_vietnamese_commands() {
        assert_eq!(parse_local_plan("/check")["tool"], "diagnose_issues");
        assert_eq!(parse_local_plan("/status")["tool"], "get_status");
        assert_eq!(parse_local_plan("/storage")["tool"], "storage_overview");
        assert_eq!(parse_local_plan("bật apache")["tool"], "start_service");
        assert_eq!(parse_local_plan("bật apache")["args"]["id"], "apache");
        assert_eq!(parse_local_plan("sao lưu db shop")["tool"], "backup_database");
        assert_eq!(parse_local_plan("sao lưu db shop")["args"]["name"], "shop");
        assert!(requires_confirmation("sync_hosts"));
        assert!(!requires_confirmation("get_status"));
        assert!(tool_catalog().len() >= 20);
    }
}
