use snekbox_backup::{create_backup, list_backups, verify_backup};
use snekbox_config::{load_registry, load_settings, save_settings};
use snekbox_database::{backup_filename, validate_sql_file, DatabaseClient};
use snekbox_nasani::{clear_thumbs, inspect_project, validate_project};
use snekbox_services::{is_service_installed, run_health, ServiceManager};
use snekbox_storage::{
    cleanup_apply, cleanup_preview, clear_site_cache, create_site, export_v2_rollback_to_v1,
    inspect_v1_workspace, load_sites, logger::read_log_tail, plan_v1_to_v2,
    run_v1_to_v2_migration, set_site, storage_overview, WorkspacePaths,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;

const CLI_VERSION: &str = "2.0.0";

fn resolve_ws_root(flag_root: Option<&str>) -> PathBuf {
    if let Some(raw) = flag_root {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    for name in ["SNEKBOX_WORKSPACE", "MYSTACK_WORKSPACE"] {
        if let Ok(explicit) = std::env::var(name) {
            if !explicit.trim().is_empty() {
                return PathBuf::from(explicit.trim());
            }
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn hosts_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        let sys_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        PathBuf::from(sys_root)
            .join("System32")
            .join("drivers")
            .join("etc")
            .join("hosts")
    }
    #[cfg(not(target_os = "windows"))]
    {
        PathBuf::from("/etc/hosts")
    }
}

fn fail(json_mode: bool, msg: &str, code: i32) -> ! {
    if json_mode {
        println!("{}", json!({ "ok": false, "error": msg }));
    } else {
        eprintln!("Lỗi: {}", msg);
    }
    std::process::exit(code);
}

fn output(json_mode: bool, data: Value, human: impl FnOnce()) {
    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "ok": true, "data": data })).unwrap_or_default()
        );
    } else {
        human();
    }
}

fn parse_global_flags(raw_args: Vec<String>) -> (Option<String>, bool, bool, bool, Vec<String>) {
    let mut ws_flag: Option<String> = None;
    let mut json_mode = false;
    let mut show_help = false;
    let mut show_version = false;
    let mut rest: Vec<String> = Vec::new();
    let mut i = 0;
    let mut after_cmd = false;
    while i < raw_args.len() {
        let a = &raw_args[i];
        if !after_cmd {
            match a.as_str() {
                "-w" | "--workspace" => {
                    if let Some(val) = raw_args.get(i + 1) {
                        ws_flag = Some(val.clone());
                        i += 2;
                        continue;
                    } else {
                        fail(false, "Thiếu đường dẫn sau cờ --workspace.", 1);
                    }
                }
                "--json" => {
                    json_mode = true;
                    i += 1;
                    continue;
                }
                "-h" | "--help" => {
                    show_help = true;
                    i += 1;
                    continue;
                }
                "-V" | "--version" => {
                    show_version = true;
                    i += 1;
                    continue;
                }
                _ => {
                    if let Some(val) = a.strip_prefix("--workspace=") {
                        ws_flag = Some(val.to_string());
                        i += 1;
                        continue;
                    }
                    after_cmd = true;
                    rest.push(a.clone());
                }
            }
        } else {
            rest.push(a.clone());
        }
        i += 1;
    }
    (ws_flag, json_mode, show_help, show_version, rest)
}

#[tokio::main]
async fn main() {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let (ws_flag, json_mode, show_help, show_version, args) = parse_global_flags(raw_args);

    if show_version {
        println!("snekbox {}", CLI_VERSION);
        return;
    }
    if show_help || args.is_empty() {
        print_usage();
        return;
    }

    let ws_root = resolve_ws_root(ws_flag.as_deref());
    let bundled = ws_root.clone();
    let paths = match WorkspacePaths::open(ws_root.clone(), bundled) {
        Ok(p) => p,
        Err(e) => fail(json_mode, &format!("Lỗi workspace: {}", e), 1),
    };
    let settings = load_settings(&paths.settings_file()).unwrap_or_default();
    let registry = load_registry(&paths.services_bundled, &paths.services_custom, &paths.root, &paths.bin);
    let by_id = registry.by_id_map();

    match args[0].as_str() {
        "doctor" => {
            let info = paths.workspace_info();
            let report = run_health(&paths, &settings, &registry.services, &HashMap::new(), &hosts_path());
            let has_warn = report.results.iter().any(|r| !r.ok);
            output(
                json_mode,
                json!({ "workspace": info, "health": report }),
                || {
                    println!("Workspace: {} (layout: {})", info.root, info.layout);
                    for item in &report.results {
                        let mark = if item.ok { "OK" } else { "WARN" };
                        println!("[{}] {} - {}", mark, item.title, item.detail);
                    }
                },
            );
            if has_warn {
                std::process::exit(2);
            }
        }
        "status" => {
            let info = paths.workspace_info();
            let services_json: Vec<Value> = registry
                .services
                .iter()
                .map(|svc| {
                    let inst = is_service_installed(svc, &settings, &paths.root);
                    json!({
                        "id": svc.id,
                        "name": svc.display_name(),
                        "type": svc.effective_type(),
                        "installed": inst
                    })
                })
                .collect();
            let sites = load_sites(&paths, &settings).unwrap_or_default();
            output(
                json_mode,
                json!({
                    "workspace": info,
                    "services": services_json,
                    "sites": sites
                }),
                || {
                    println!("Workspace: {} (layout: {}, writable: {})", info.root, info.layout, info.writable);
                    println!("Dịch vụ ({}):", registry.services.len());
                    for svc in &registry.services {
                        let inst = if is_service_installed(svc, &settings, &paths.root) {
                            "installed"
                        } else {
                            "missing"
                        };
                        println!("  - {} ({}) [{}]", svc.id, svc.effective_type(), inst);
                    }
                    println!("Dự án ({}):", sites.len());
                    for s in &sites {
                        println!("  - {} -> {} ({})", s.name, s.host, s.php);
                    }
                },
            );
        }
        "service" => match args.get(1).map(|s| s.as_str()) {
            Some("list") | None => {
                let list: Vec<Value> = registry
                    .services
                    .iter()
                    .filter(|s| s.is_runnable_service())
                    .map(|s| {
                        json!({
                            "id": s.id,
                            "name": s.display_name(),
                            "installed": is_service_installed(s, &settings, &paths.root)
                        })
                    })
                    .collect();
                output(json_mode, json!(list), || {
                    for item in &list {
                        let mark = if item["installed"] == true { "installed" } else { "missing" };
                        println!(
                            "{} | {} | {}",
                            item["id"].as_str().unwrap_or(""),
                            item["name"].as_str().unwrap_or(""),
                            mark
                        );
                    }
                });
            }
            Some("start") => {
                let Some(id) = args.get(2) else {
                    fail(json_mode, "Cú pháp: snekbox service start <id>", 1);
                };
                let mut mgr = ServiceManager::new(paths.clone(), by_id.clone());
                match mgr.start(id, &settings).await {
                    Ok(state) => output(
                        json_mode,
                        json!({ "id": id, "state": state.as_str() }),
                        || println!("Đã khởi động '{}' ({}).", id, state.as_str()),
                    ),
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                }
            }
            Some("stop") => {
                let Some(id) = args.get(2) else {
                    fail(json_mode, "Cú pháp: snekbox service stop <id>", 1);
                };
                let mut mgr = ServiceManager::new(paths.clone(), by_id.clone());
                match mgr.stop(id, &settings).await {
                    Ok(state) => output(
                        json_mode,
                        json!({ "id": id, "state": state.as_str() }),
                        || println!("Đã dừng '{}' ({}).", id, state.as_str()),
                    ),
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                }
            }
            Some("restart") => {
                let Some(id) = args.get(2) else {
                    fail(json_mode, "Cú pháp: snekbox service restart <id>", 1);
                };
                let mut mgr = ServiceManager::new(paths.clone(), by_id.clone());
                match mgr.restart(id, &settings).await {
                    Ok(state) => output(
                        json_mode,
                        json!({ "id": id, "state": state.as_str() }),
                        || println!("Đã khởi động lại '{}' ({}).", id, state.as_str()),
                    ),
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                }
            }
            Some("logs") => {
                let Some(id) = args.get(2) else {
                    fail(json_mode, "Cú pháp: snekbox service logs <id> [count]", 1);
                };
                let count = args
                    .get(3)
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(50)
                    .clamp(1, 500);
                let lines = read_log_tail(&paths.service_log_file(id), count);
                output(json_mode, json!({ "id": id, "lines": lines }), || {
                    for line in &lines {
                        println!("{}", line);
                    }
                });
            }
            _ => fail(json_mode, "Cú pháp: snekbox service list|start|stop|restart|logs", 1),
        },
        "php" => match args.get(1).map(|s| s.as_str()) {
            Some("list") | None => {
                let list: Vec<Value> = registry
                    .services
                    .iter()
                    .filter(|s| s.is_php())
                    .map(|s| {
                        json!({
                            "id": s.id,
                            "name": s.display_name(),
                            "installed": is_service_installed(s, &settings, &paths.root),
                            "default": s.id == settings.php_runtime
                        })
                    })
                    .collect();
                output(json_mode, json!(list), || {
                    for item in &list {
                        let def = if item["default"] == true { " *" } else { "" };
                        let inst = if item["installed"] == true { "installed" } else { "missing" };
                        println!(
                            "{}{} | {} | {}",
                            item["id"].as_str().unwrap_or(""),
                            def,
                            item["name"].as_str().unwrap_or(""),
                            inst
                        );
                    }
                });
            }
            Some("use") => {
                let Some(target) = args.get(2) else {
                    fail(json_mode, "Cú pháp: snekbox php use <php_id>", 1);
                };
                let mut next = settings.clone();
                next.php_runtime = target.clone();
                match save_settings(&paths.settings_file(), &next) {
                    Ok(_) => output(
                        json_mode,
                        json!({ "phpRuntime": target }),
                        || println!("Đã đặt PHP mặc định: {}", target),
                    ),
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                }
            }
            _ => fail(json_mode, "Cú pháp: snekbox php list|use <php_id>", 1),
        },
        "site" => match args.get(1).map(|s| s.as_str()) {
            Some("list") | None => match load_sites(&paths, &settings) {
                Ok(list) => output(json_mode, json!(list), || {
                    for s in &list {
                        println!(
                            "{} | {} | {} | {} | {}",
                            s.name,
                            s.host,
                            s.php,
                            s.site_type,
                            if s.enabled { "enabled" } else { "disabled" }
                        );
                    }
                }),
                Err(e) => fail(json_mode, &e.to_string(), 1),
            },
            Some("create") => {
                let Some(name) = args.get(2) else {
                    fail(json_mode, "Cú pháp: snekbox site create <name>", 1);
                };
                match create_site(&paths.www, &json!({ "name": name })) {
                    Ok((n, d)) => output(
                        json_mode,
                        json!({ "name": n, "directory": d.display().to_string() }),
                        || println!("Đã tạo site '{}' tại {}", n, d.display()),
                    ),
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                }
            }
            Some("enable") => {
                let Some(name) = args.get(2) else {
                    fail(json_mode, "Cú pháp: snekbox site enable <name>", 1);
                };
                match set_site(&paths, &settings, &by_id, &json!({ "name": name, "enabled": true })) {
                    Ok(_) => output(
                        json_mode,
                        json!({ "name": name, "enabled": true }),
                        || println!("Đã bật site '{}'.", name),
                    ),
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                }
            }
            Some("disable") => {
                let Some(name) = args.get(2) else {
                    fail(json_mode, "Cú pháp: snekbox site disable <name>", 1);
                };
                match set_site(&paths, &settings, &by_id, &json!({ "name": name, "enabled": false })) {
                    Ok(_) => output(
                        json_mode,
                        json!({ "name": name, "enabled": false }),
                        || println!("Đã tắt site '{}'.", name),
                    ),
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                }
            }
            Some("php") => {
                let (Some(name), Some(php_id)) = (args.get(2), args.get(3)) else {
                    fail(json_mode, "Cú pháp: snekbox site php <name> <php_id>", 1);
                };
                match set_site(&paths, &settings, &by_id, &json!({ "name": name, "php": php_id })) {
                    Ok(_) => output(
                        json_mode,
                        json!({ "name": name, "php": php_id }),
                        || println!("Đã đổi PHP của site '{}' sang '{}'.", name, php_id),
                    ),
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                }
            }
            Some("cache-clear") => {
                let Some(name) = args.get(2) else {
                    fail(json_mode, "Cú pháp: snekbox site cache-clear <name>", 1);
                };
                let sites = match load_sites(&paths, &settings) {
                    Ok(l) => l,
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                };
                let Some(site) = sites.into_iter().find(|s| s.name == *name) else {
                    fail(json_mode, &format!("Không tìm thấy site '{}'.", name), 1);
                };
                match clear_site_cache(&PathBuf::from(&site.directory)) {
                    Ok((dirs, files)) => output(
                        json_mode,
                        json!({ "name": name, "clearedDirs": dirs, "removedFiles": files }),
                        || println!("Đã dọn cache '{}': {} thư mục, {} tệp.", name, dirs, files),
                    ),
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                }
            }
            _ => fail(
                json_mode,
                "Cú pháp: snekbox site list|create|enable|disable|php|cache-clear",
                1,
            ),
        },
        "db" => match args.get(1).map(|s| s.as_str()) {
            Some("list") | None => {
                match DatabaseClient::from_workspace(&paths, &settings).and_then(|c| c.list()) {
                    Ok(dbs) => output(json_mode, json!(dbs), || {
                        for d in &dbs {
                            println!("{}", d);
                        }
                    }),
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                }
            }
            Some("create") => {
                let Some(name) = args.get(2) else {
                    fail(json_mode, "Cú pháp: snekbox db create <db_name>", 1);
                };
                match DatabaseClient::from_workspace(&paths, &settings).and_then(|c| c.create(name)) {
                    Ok(_) => output(
                        json_mode,
                        json!({ "database": name }),
                        || println!("Đã tạo database '{}'.", name),
                    ),
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                }
            }
            Some("backup") => {
                let Some(name) = args.get(2) else {
                    fail(json_mode, "Cú pháp: snekbox db backup <db_name>", 1);
                };
                let fname = match backup_filename(name) {
                    Ok(f) => f,
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                };
                let out = paths.backup_database_dir().join(fname);
                match DatabaseClient::from_workspace(&paths, &settings)
                    .and_then(|c| c.backup(name, &out, |_| {}))
                {
                    Ok((p, bytes)) => output(
                        json_mode,
                        json!({ "database": name, "file": p.display().to_string(), "bytes": bytes }),
                        || println!("Đã sao lưu {} ({} bytes)", p.display(), bytes),
                    ),
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                }
            }
            Some("restore") => {
                let (Some(name), Some(sql_raw)) = (args.get(2), args.get(3)) else {
                    fail(json_mode, "Cú pháp: snekbox db restore <db_name> <sql_file>", 1);
                };
                let sql_file = match validate_sql_file(sql_raw) {
                    Ok(p) => p,
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                };
                match DatabaseClient::from_workspace(&paths, &settings)
                    .and_then(|c| c.restore(name, &sql_file, |_, _| {}))
                {
                    Ok(bytes) => output(
                        json_mode,
                        json!({ "database": name, "file": sql_file.display().to_string(), "bytes": bytes }),
                        || println!("Đã phục hồi '{}' từ {} ({} bytes)", name, sql_file.display(), bytes),
                    ),
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                }
            }
            _ => fail(json_mode, "Cú pháp: snekbox db list|create|backup|restore", 1),
        },
        "backup" => match args.get(1).map(|s| s.as_str()) {
            Some("list") | None => {
                let list = list_backups(&paths);
                output(json_mode, json!(list), || {
                    for b in &list {
                        println!(
                            "{} | {} | {} | {} bytes",
                            b.id, b.project, b.backup_type, b.size_bytes
                        );
                    }
                });
            }
            Some("create") => {
                let Some(site_name) = args.get(2) else {
                    fail(json_mode, "Cú pháp: snekbox backup create <site> [full|source|database]", 1);
                };
                let btype = args.get(3).map(|s| s.as_str()).unwrap_or("full");
                let sites = match load_sites(&paths, &settings) {
                    Ok(l) => l,
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                };
                let Some(site) = sites.into_iter().find(|s| s.name == *site_name) else {
                    fail(json_mode, &format!("Không tìm thấy site '{}'.", site_name), 1);
                };
                let db_client = if btype != "source" && !site.db_name.is_empty() {
                    DatabaseClient::from_workspace(&paths, &settings).ok()
                } else {
                    None
                };
                match create_backup(
                    &paths,
                    &site,
                    db_client.as_ref(),
                    btype,
                    "CLI backup",
                    settings.backup_retention as usize,
                    None,
                    |_| {},
                ) {
                    Ok(entry) => output(json_mode, json!(entry), || {
                        println!(
                            "Đã tạo backup {} ({}, {} bytes)",
                            entry.id, entry.file, entry.size_bytes
                        );
                    }),
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                }
            }
            Some("verify") => {
                let Some(id) = args.get(2) else {
                    fail(json_mode, "Cú pháp: snekbox backup verify <id>", 1);
                };
                match verify_backup(&paths, id) {
                    Ok(res) => output(json_mode, res.clone(), || {
                        println!("{}", serde_json::to_string_pretty(&res).unwrap_or_default());
                    }),
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                }
            }
            _ => fail(json_mode, "Cú pháp: snekbox backup list|create|verify", 1),
        },
        "storage" => match args.get(1).map(|s| s.as_str()) {
            Some("overview") | None => {
                let regions = storage_overview(&paths);
                output(json_mode, json!(regions), || {
                    for r in &regions {
                        println!(
                            "{} | {} | {} bytes | reclaim: {} bytes",
                            r.key, r.path, r.bytes, r.reclaimable_bytes
                        );
                    }
                });
            }
            Some("cleanup-preview") => {
                let tmp_hours = args.get(2).and_then(|s| s.parse::<u64>().ok()).unwrap_or(24);
                let dl_days = args.get(3).and_then(|s| s.parse::<u64>().ok()).unwrap_or(30);
                match cleanup_preview(&paths, tmp_hours, dl_days) {
                    Ok(plan) => output(json_mode, json!(plan), || {
                        println!(
                            "Plan {}: {} mục, có thể thu hồi {} bytes",
                            plan.plan_id,
                            plan.items.len(),
                            plan.total_bytes
                        );
                    }),
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                }
            }
            Some("cleanup-apply") => {
                let Some(plan_id) = args.get(2) else {
                    fail(json_mode, "Cú pháp: snekbox storage cleanup-apply <plan_id>", 1);
                };
                match cleanup_apply(&paths, plan_id) {
                    Ok(res) => output(json_mode, json!(res), || {
                        println!(
                            "Đã xóa {} mục, thu hồi {} bytes",
                            res.removed_count, res.reclaimed_bytes
                        );
                    }),
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                }
            }
            _ => fail(
                json_mode,
                "Cú pháp: snekbox storage overview|cleanup-preview|cleanup-apply",
                1,
            ),
        },
        "migrate" => match args.get(1).map(|s| s.as_str()) {
            Some("inspect") => {
                let src = args.get(2).map(PathBuf::from).unwrap_or_else(|| paths.root.clone());
                match inspect_v1_workspace(&src) {
                    Ok(rep) => output(json_mode, json!(rep), || {
                        println!("{}", serde_json::to_string_pretty(&rep).unwrap_or_default());
                    }),
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                }
            }
            Some("plan") => {
                let (Some(src), Some(dst)) = (args.get(2), args.get(3)) else {
                    fail(json_mode, "Cú pháp: snekbox migrate plan <v1_root> <v2_root>", 1);
                };
                match plan_v1_to_v2(&PathBuf::from(src), &PathBuf::from(dst)) {
                    Ok(rep) => output(json_mode, json!(rep), || {
                        println!("{}", serde_json::to_string_pretty(&rep).unwrap_or_default());
                    }),
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                }
            }
            Some("run") => {
                let (Some(src), Some(dst)) = (args.get(2), args.get(3)) else {
                    fail(json_mode, "Cú pháp: snekbox migrate run <v1_root> <v2_root>", 1);
                };
                match run_v1_to_v2_migration(&PathBuf::from(src), &PathBuf::from(dst)) {
                    Ok(rep) => output(json_mode, json!(rep), || {
                        println!("{}", serde_json::to_string_pretty(&rep).unwrap_or_default());
                    }),
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                }
            }
            Some("rollback") => {
                let (Some(v2_root), Some(out_v1)) = (args.get(2), args.get(3)) else {
                    fail(json_mode, "Cú pháp: snekbox migrate rollback <v2_root> <out_v1_dir>", 1);
                };
                match export_v2_rollback_to_v1(&PathBuf::from(v2_root), &PathBuf::from(out_v1)) {
                    Ok(rep) => output(json_mode, json!(rep), || {
                        println!("{}", serde_json::to_string_pretty(&rep).unwrap_or_default());
                    }),
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                }
            }
            _ => fail(
                json_mode,
                "Cú pháp: snekbox migrate inspect|plan|run|rollback",
                1,
            ),
        },
        "nasani" => match args.get(1).map(|s| s.as_str()) {
            Some("inspect") => {
                let Some(site_name) = args.get(2) else {
                    fail(json_mode, "Cú pháp: snekbox nasani inspect <site>", 1);
                };
                let sites = match load_sites(&paths, &settings) {
                    Ok(l) => l,
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                };
                let Some(site) = sites.into_iter().find(|s| s.name == *site_name) else {
                    fail(json_mode, &format!("Không tìm thấy site '{}'.", site_name), 1);
                };
                match inspect_project(&PathBuf::from(&site.directory)) {
                    Ok(rep) => output(json_mode, rep.clone(), || {
                        println!("{}", serde_json::to_string_pretty(&rep).unwrap_or_default());
                    }),
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                }
            }
            Some("validate") => {
                let Some(site_name) = args.get(2) else {
                    fail(json_mode, "Cú pháp: snekbox nasani validate <site> [db_name]", 1);
                };
                let sites = match load_sites(&paths, &settings) {
                    Ok(l) => l,
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                };
                let Some(site) = sites.into_iter().find(|s| s.name == *site_name) else {
                    fail(json_mode, &format!("Không tìm thấy site '{}'.", site_name), 1);
                };
                let target_db = args
                    .get(3)
                    .map(|s| s.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&site.db_name);
                let client = DatabaseClient::from_workspace(&paths, &settings).ok();
                match validate_project(
                    &PathBuf::from(&site.directory),
                    client.as_ref(),
                    target_db,
                    &site.name,
                ) {
                    Ok(rep) => output(json_mode, rep.clone(), || {
                        println!("{}", serde_json::to_string_pretty(&rep).unwrap_or_default());
                    }),
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                }
            }
            Some("clear-thumbs") => {
                let Some(site_name) = args.get(2) else {
                    fail(json_mode, "Cú pháp: snekbox nasani clear-thumbs <site>", 1);
                };
                let sites = match load_sites(&paths, &settings) {
                    Ok(l) => l,
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                };
                let Some(site) = sites.into_iter().find(|s| s.name == *site_name) else {
                    fail(json_mode, &format!("Không tìm thấy site '{}'.", site_name), 1);
                };
                match clear_thumbs(&PathBuf::from(&site.directory), "") {
                    Ok(res) => output(json_mode, res.clone(), || {
                        println!("{}", serde_json::to_string_pretty(&res).unwrap_or_default());
                    }),
                    Err(e) => fail(json_mode, &e.to_string(), 1),
                }
            }
            _ => fail(
                json_mode,
                "Cú pháp: snekbox nasani inspect|validate|clear-thumbs",
                1,
            ),
        },
        _ => {
            print_usage();
            std::process::exit(1);
        }
    }
}

fn print_usage() {
    println!("SnekBox {} CLI", CLI_VERSION);
    println!("Cờ toàn cục:");
    println!("  -w, --workspace <path>  Chỉ định thư mục workspace");
    println!("      --json              Xuất kết quả dạng JSON");
    println!("  -h, --help              Hiển thị hướng dẫn");
    println!("  -V, --version           Hiển thị phiên bản");
    println!("Lệnh:");
    println!("  snekbox doctor");
    println!("  snekbox status");
    println!("  snekbox service list | start <id> | stop <id> | restart <id> | logs <id> [count]");
    println!("  snekbox php list | use <php_id>");
    println!("  snekbox site list | create <name> | enable <name> | disable <name> | php <name> <php_id> | cache-clear <name>");
    println!("  snekbox db list | create <name> | backup <name> | restore <name> <sql_file>");
    println!("  snekbox backup list | create <site> [full|source|database] | verify <id>");
    println!("  snekbox storage overview | cleanup-preview [tmp_hours] [dl_days] | cleanup-apply <plan_id>");
    println!("  snekbox migrate inspect [v1_root] | plan <v1_root> <v2_root> | run <v1_root> <v2_root> | rollback <v2_root> <out_v1_dir>");
    println!("  snekbox nasani inspect <site> | validate <site> [db_name] | clear-thumbs <site>");
}
