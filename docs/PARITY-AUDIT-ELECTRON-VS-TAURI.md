# Báo cáo đối chiếu chức năng: Electron (cũ) vs Rust + Tauri (mới)

Ngày đối chiếu: 28/12/2026.

## Tổng quan

- **Hợp đồng IPC (`preload.js` vs `snekbox/apps/desktop/ui/bridge/tauri-api.js` vs `generate_handler!`):** Đủ **100%** tên lệnh (144 lệnh cũ + 9 lệnh v2 Storage/Migration mới). Không thiếu lệnh IPC nào.
- **Tài nguyên (`services/*.json`, `templates/*`):** Khớp **100%** giữa bản gốc và `snekbox/resources/`.
- **Khoảng cách thực tế:** Nhiều module Rust đã có bộ khung nhưng còn **lệch cấu trúc payload JSON** với UI, **bỏ qua tham số**, hoặc **rút gọn logic xử lý** so với Electron cũ.

## Cập nhật trạng thái rà soát (28/12/2026)

Các mục dưới đây đã được đối chiếu và xác nhận **đã hoàn thiện** trong mã nguồn Rust + Tauri hiện tại:
- [x] `config_path_map()` đã bao gồm khóa `'hosts'` (`snekbox/apps/desktop/src-tauri/src/lib.rs`).
- [x] `open_site` mở thư mục dự án bằng `open_path(&site.directory)` (`snekbox/apps/desktop/src-tauri/src/ipc/system.rs`).
- [x] `open_editor` gọi `snekbox_projects::open_in_editor` và hỗ trợ `'antigravity'` (`snekbox/crates/snekbox-projects/src/editor.rs`).
- [x] `JobQueue` đã có `has_running()` (`snekbox/crates/snekbox-storage/src/jobs.rs`).
- [x] `compare_schemas` đã trả `missingInB` (`snekbox/crates/snekbox-database/src/client.rs`).
- [x] `check_remote_database` và `sync_database_to_host` (`direct_mysql`) đã có trong `snekbox/crates/snekbox-deploy/src/deploy.rs`.
- [x] `autoRestartServices` đã nối trong vòng lặp nền `bg_handle` (ghi activity, giới hạn 3 lần/5 phút, cập nhật `startup_notice`).
- [x] `launchAtLogin` đã nối trong `set_settings` và `apply_launch_at_login` (Windows Run registry key `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`).
- [x] Autostart trong `lib.rs` đã ghi activity và cập nhật `startup_notice` khi có dịch vụ khởi động lỗi.
- [x] `export_diagnostics` trong `ipc/system.rs` đọc phiên bản động từ `env!("CARGO_PKG_VERSION")` thay vì hardcode `"2.0.0"`.

Các việc bên ngoài code app còn lại:
- [ ] Triển khai bản cập nhật `portal/api/verify.php` lên hosting để máy chủ xác thực VIP nhận cả tiền tố `MYSTACK-...` và `SNEKBOX-...`.

## Phân chia 5 giai đoạn hoàn thiện (ghi chú đối chiếu gốc)

### Giai đoạn 1 — Chống mất dữ liệu & sửa lỗi lõi (Core UI-Crash)
- **Sites / System / Services / Terminal / Git:**
  - `config_path_map()` thiếu khóa `'hosts'`.
  - `open_site` đang mở URL trình duyệt thay vì mở thư mục Explorer.
  - `open_editor` thiếu `'antigravity'`.
  - `open_terminal` gọi `cmd.exe` trần thay vì `snekbox_terminal::open_external_terminal` (thiếu `PATH` PHP/Composer/Node/DB và `PHPRC`).
  - `prepare_terminal` thiếu shim `composer.cmd`/`composer.ps1`, thiếu `bin/` MySQL/MariaDB và các biến `SNEKBOX_*`.
  - `create_site` bỏ qua chế độ `existingPath`, `zipPath`, `parentPath`, không đăng ký site và không sinh lại certs/vhosts.
  - `set_site`/`remove_site` chưa kiểm tra PHP binary, chưa rollback khi lỗi vhosts, chưa tự restart/start Apache.
  - `sync_hosts` chưa sinh lại certs/vhosts trước khi đồng bộ.
  - `logs`/`clear_logs` chưa hỗ trợ `'php'` → `php-error.log` và fallback `apache-error.log`/`mysql-error.log`/`mariadb-error.log`.
  - `install` chưa chặn khi dịch vụ đang chạy, gộp nhầm `format == "file"` thành `"phar"`, chưa render placeholder `{{mysqlVersion}}`, bỏ qua lỗi `apply_post_install` (`warning`).
  - `git_gitignore` coi `Some("")` là preset rỗng thay vì fallback về `site_type`; `git_clone` thiếu `emit_status` và activity log.
- **Database:**
  - `DatabaseConnectionOptions` thiếu `host` (phục vụ kết nối tùy chỉnh Multilang).
  - `compare_schemas` trả `columnDiffs` (`onlyInA`/`onlyInB`/`typeChanged`) thay vì `diffs` (`missingInB`/`missingInA`/`typeDiffs`).
  - `preview_domain_replace`/`replace_domain` chặn `new_domain` rỗng, chưa escape `%`/`_` trong `LIKE`, thiếu `updatedColumns`.
  - `export_database` thiếu `--databases`; `restore_database_file` thiếu `append_db_history`; thiếu `append_activity`.
- **Backup, Backup Scheduler & JobQueue:**
  - `BackupSchedule` lệch hoàn toàn schema với UI (`time` theo giờ hàng ngày thay vì v2 `items[]` theo `intervalHours` từng dự án) gây lỗi deserialize khi lưu và bảng trống khi tải.
  - `restore_backup` kiểm tra `"clone"` thay vì `"new"` (chọn phục hồi thành dự án mới có nguy cơ ghi đè dự án gốc), thiếu `backupBeforeOverwrite`, thiếu sanitize SQL khi tạo DB mới, thiếu khôi phục `junctions`, chưa dùng `manifest.db_file`.
  - `test_restore_backup` thiếu báo cáo đầy đủ (`sha256Ok`, `sampleFiles`, `dbChecked`, `sampleTables`, `cleanedUp`, `errors`, `warnings`, `durationMs`).
  - `create_backup` thiếu kiểm tra dung lượng trống 200 MB, thiếu `junctions`/`dbName`/`dbFile`/`exists`/`fullPath`, chưa tôn trọng cờ `deduped` của `JobQueue`.
  - `JobQueue` thiếu `has_running()`, thiếu timestamp dòng log.
- **Scaffold & Projects:**
  - `render_env` không ánh xạ khóa camelCase (`randomKey`, `sitePath`, `appUrl`, `dbHost`, `dbPort`, `dbDatabase`) sang `UPPER_SNAKE_CASE`.
  - `list_sources` chỉ quét 1 cấp dưới `www/`; `copy_folder` thiếu `caches/`/`compiled/`/`mklink /J` cho chế độ `turbo`; ZIP thiếu unwrap thư mục gốc đơn; thiếu rollback khi lỗi.
  - `clone_project` thiếu cập nhật `.env`, kế thừa `group`, `https`/`phpOverride`, thiếu `dbName`/`sourceName`/`relativePath`.
  - `rename_project` thiếu kiểm tra trùng tên, thiếu cập nhật `APP_URL`, làm rơi `docrootOverride`/`archived`/`deployProfileId`.
  - `run_composer_command` thiếu `PHPRC` và bỏ mất `stderr`.
  - `project_bulk_action` chưa sinh lại certs/vhosts và chưa ghi activity.

### Giai đoạn 2 — PHP Env, PHP Logs, Editor Goto-Line, Workspace Launch
- `project_php_env_inspect` & `project_php_env_enable_ext`: probe thật qua `php.exe`, đọc `composer.lock`/`require-dev`/`config.platform`, gọi `satisfies_semver` đầy đủ, read-only `composer check-platform-reqs` (guard NASANI), trả `currentRuntime`/`issues`/`compatibleRuntimes`/`sharedIniImpact`/`cliCheck`, restart Apache khi bật extension.
- `project_logs_read`: đọc log Laravel theo ngày và `logs/services/`, phát hiện rotation theo `headLen`/inode, phân tích multi-line/stack trace/Blade mapping, gom nhóm `projectGroups`/`unattributedGroups`/`ignoredOtherSites`/`nextCursors`.
- `project_logs_open_location` & `editor.rs`: tìm editor trong `%LOCALAPPDATA%`/`%ProgramFiles%`/JetBrains, trả `{ opened, editor, family, executable, filePath, line, supportsGotoLine, args, copyText }`.
- `project_workspace_start`: trả `steps[]`, `envReport`, `remediation`, `uiActions` (mở terminal tích hợp), thêm bước `env_check`/`site_enable`/`service_apache`, tôn trọng `site.admin_path` và lưu prefs.

### Giai đoạn 3 — NASANI Tools & Đa ngôn ngữ (Multilang)
- `nasani_inspect`: bổ sung `sizes`, `env`, `coreVersion`, `hasUpload`, `thumbSubfolders`; sửa parser comment `activeLangs` và `is_nasani_project` cho `config/type-*.php`.
- `nasani_clear_thumbs` (`removedFiles`), `nasani_switch_domain`, `nasani_configs_*` (list trả `{ name, path, sizeBytes, modifiedAt }`).
- `nasani_validate`: bỏ `LIMIT 500` gây bypass khóa an toàn `dbCoverage`, không nuốt lỗi SQL, bổ sung check còn thiếu (`.env`, `upload-dir`, `db-conn`, `slug-dup`, `seo-empty`, `type-sync`, `image-svg` trên mọi bảng), trả `checks[]`, `findings[]`, `unusedUploads: [{ path, sizeBytes }]`.
- `nasani_batch_*`: chạy qua `JobQueue`, bỏ qua site không phải NASANI, phát snapshot đầy đủ trên `nasani-batch-progress`.
- `nasani_reports_*` & `nasani_fix_*`: index/retention 300 báo cáo, diff `{ summary: { new, persisting, resolved, unchecked }, ... }`, redaction Markdown, sửa từng bản ghi theo nhóm `changes[]` với backup trước khi ghi và rescan kèm diff.
- `nasani_clean_uploads` (`freedBytes`, đối chiếu khóa backend, canonical path check) và `nasani_seed_run` (tôn trọng `backupFirst`).
- `multilang_*`: hỗ trợ `conn` tùy chỉnh, bổ sung chế độ `row_clone`, không nuốt lỗi SQL, trả `columnsCreated`/`rowsUpdated`/`tablesProcessed`, sửa parser `parse_sql_schema` và `sync_config_app_langs`.

### Giai đoạn 4 — Deploy Hosting (FTP / FTPS / SFTP)
- Hỗ trợ FTPS (Explicit TLS), timeout FTP/SFTP, `OPTS UTF8 ON`, PASV RFC1918 fallback, `CWD` + basename, `spawn_blocking` cho SFTP.
- Nối `incremental`, `quickMode`, `gitOnly`, `selectedFiles`, ZIP Deploy + PHP unzip bridge, `transformEnv` (khớp `autoEnv`/`autoConfigEnv` và `dbConfig` top-level), `includeVendor`, glob `excludePatterns` (string), `clearRemoteCache`, `verifyUrlAfterDeploy`, `concurrency`, `withRetry`.
- Chuẩn hóa payload và logic `deploy_inspect_conflicts`, `deploy_conflict_diff` (LCS + redaction + `.env*` block), `deploy_compare_live`, `deploy_compare` (nạp manifest thật), `deploy_precheck`, `deploy_preview`, `deploy_test` (`pwd`), `deploy_remote_scan_domains`, `deploy_rollback_preview`, `deploy_rollback`, `deploy_history`, `deploy_backups_clear`, `deploy_verify_url`, `deploy_profiles` (`importMode`).
- Thực thi thật `check_remote_database` và `sync_database_to_host` (`direct_mysql` / PHP bridge có token `POST` + `hash_equals` + xóa file tạm `@unlink`).

### Giai đoạn 5 — AI Assistant, Profile & Desktop Shell
- `snekbox-assistant` + `ipc/devtools.rs`: bổ sung 19 tool còn thiếu (đủ 39 tool), Remote LLM function calling / multi-step loop, truyền `history`, `redactSecrets`, hỗ trợ Ollama/LM Studio localhost không API key, đủ 13 slash command UI + bỏ dấu tiếng Việt + ghép lệnh nhiều bước, sửa shape `hasApiKey`/`apiKeyPreview`/`latencyMs` và `uiAction`.
- `profile`: khôi phục cả `sites` và custom service manifests (`approved` theo ID manifest), validate sâu khi import.
- Desktop Shell: `autoRestartServices` + thông báo/activity khi crash, `launchAtLogin` OS startup, kiểm tra `busy || jobQueue.hasRunning()` khi đóng/thoát, `ensure_apache_deps` & hiện notice khi autostart lỗi, đọc version từ package thay vì hardcode `"2.0.0"`.
