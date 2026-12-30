# SnekBox 2.0 · Hợp đồng IPC Tauri (179 lệnh + 13 sự kiện)

Tài liệu đối chiếu giữa `window.api` (trong `apps/desktop/ui/bridge/tauri-api.js`) và `tauri::generate_handler![]` (trong `apps/desktop/src-tauri/src/lib.rs`).

## Quy ước phản hồi

- Thành công: `{ "ok": true, "data": <T> }`
- Thất bại: `{ "ok": false, "error": "<Thông báo tiếng Việt>" }`

## Nhóm lệnh (179 lệnh)

- **State & Settings (`ipc::state`)**: `state`, `health`, `reload_registry`, `set_settings`, `reset_module`, `quit`.
- **Services (`ipc::services`)**: `start`, `stop`, `restart`, `start_all`, `stop_all`, `logs`, `logs_since`, `clear_logs`, `install`.
- **Sites & Hosts/SSL (`ipc::sites`)**: `sites`, `create_site`, `set_site`, `remove_site`, `clear_site_cache`, `sync_hosts`, `trust_ca`.
- **Telemetry & Jobs (`ipc::telemetry`)**: `telemetry_system`, `telemetry_services`, `telemetry_storage`, `telemetry_ports`, `activity_list`, `activity_clear`, `jobs_list`, `jobs_logs`, `jobs_cancel`, `jobs_clear`.
- **System & PHP (`ipc::system`)**: `php_extensions_list`, `php_extensions_set`, `config_read`, `config_write`, `node_versions`, `open_url`, `open_path`, `open_external_path`, `open_config`, `open_site`, `open_editor`, `open_terminal`, `pick_zip`, `pick_folder`, `pick_sql`, `export_diagnostics`.
- **Storage & Migration v2 (`ipc::storage`)**: `workspace_info`, `storage_overview`, `cleanup_preview`, `cleanup_apply`, `migration_inspect`, `migration_plan`, `migration_status`, `migration_run`, `migration_rollback_export`.
- **Projects & Scaffold (`ipc::projects`)**: `scaffold_info`, `scaffold_env_template`, `scaffold_preview`, `scaffold_create`, `presets_list`, `presets_save`, `presets_remove`, `project_detail`, `project_env_read`, `project_env_write`, `project_clone`, `project_rename`, `project_composer`, `project_mark_opened`, `project_bulk_action`, `project_php_env_inspect`, `project_php_env_enable_ext`, `project_workspace_prefs_get`, `project_workspace_prefs_set`, `project_workspace_start`, `project_workspace_reset`, `project_logs_snapshot`, `project_logs_read`, `project_logs_open_location`.
- **Database (`ipc::database`)**: `databases`, `databases_detailed`, `database_exists`, `create_database`, `recreate_database`, `drop_database`, `clone_database`, `export_database`, `query_database`, `compare_databases`, `replace_domain_preview`, `replace_domain_execute`, `backup_database`, `restore_database`, `restore_database_file`, `database_history`.
- **Backup (`ipc::backup`)**: `backup_list`, `backup_create`, `backup_verify`, `backup_test_restore`, `backup_restore_preview`, `backup_restore`, `backup_delete`, `backup_schedule_get`, `backup_schedule_set`, `backup_schedule_run_now`.
- **Deploy (`ipc::deploy`)**: `deploy_profiles_list`, `deploy_profiles_save`, `deploy_profiles_remove`, `deploy_meta`, `deploy_preview`, `deploy_precheck`, `deploy_compare`, `deploy_compare_live`, `deploy_inspect_conflicts`, `deploy_conflict_diff`, `deploy_history`, `deploy_backups_clear`, `deploy_rollback_preview`, `deploy_rollback`, `deploy_reconcile`, `deploy_verify_url`, `deploy_sessions`, `deploy_abort`, `deploy_test`, `deploy_check_remote_db`, `deploy_remote_list`, `deploy_remote_scan_domains`, `deploy_remote_mkdir`, `deploy_remote_mkfile`, `deploy_remote_delete`, `deploy_run`, `deploy_sync_db`.
- **NASANI & Multilang (`ipc::nasani`)**: `nasani_inspect`, `nasani_clear_thumbs`, `nasani_switch_domain`, `nasani_configs_list`, `nasani_configs_read`, `nasani_configs_write`, `nasani_validate`, `nasani_batch_prepare`, `nasani_batch_start`, `nasani_batch_stop`, `nasani_batch_status`, `nasani_reports_list`, `nasani_reports_get`, `nasani_reports_compare`, `nasani_fix_preview`, `nasani_fix_preview_records`, `nasani_fix_apply`, `nasani_fix_apply_records`, `nasani_clean_uploads`, `nasani_export_report`, `nasani_seed_run`, `multilang_databases`, `multilang_scan`, `multilang_preview`, `multilang_execute`, `multilang_sync_config`.
- **DevTools (`ipc::devtools`)**: `term_create`, `term_write`, `term_close`, `term_commands_get`, `term_commands_save`, `git_status`, `git_diff`, `git_branches`, `git_checkout`, `git_commit`, `git_pull`, `git_push`, `git_log`, `git_clone`, `git_gitignore`, `assistant_config_get`, `assistant_config_set`, `assistant_config_test`, `assistant_chat`, `assistant_abort`, `export_profile`, `preview_profile`, `apply_profile`, `check_update`.

`logs_since` nhận `id`, `cursor` từ lượt trước và `count` từ 1 đến 800, mặc định 100. Phản hồi có `lines`, `cursor`, `skipped` và `reset`. Khi `skipped` là `true`, giữ phần mới nhất trong giới hạn đọc. Khi `reset` là `true`, giao diện thay lịch sử của nguồn đó bằng phần cuối tệp hiện tại.

`benchmark_view_ready` nhận `milliseconds` và `startup` để ghi thời gian sẵn sàng của màn hình. Lệnh chỉ ghi bộ đếm khi tiến trình được mở với `SNEKBOX_BENCHMARK_DIR`.

## 13 sự kiện Tauri

`status`, `progress`, `database-progress`, `deploy-progress`, `assistant-progress`, `scaffold-progress`, `backup-progress`, `backup-schedule-update`, `jobs-update`, `nasani-batch-progress`, `terminal-output`, `terminal-exit`, `notice`, `window-visibility`.

`jobs_list`, `jobs_clear` và `jobs-update` trả danh sách tóm tắt theo cùng cấu trúc `JobSummary`. Khi người dùng yêu cầu hủy, `cancelRequestedAt` được đặt trước khi tác vụ hoàn tất. Lấy nội dung log bằng `jobs_logs` với ID tác vụ.

### Xác nhận thao tác dữ liệu

| Luồng | Hợp đồng |
|---|---|
| Thay domain | `replace_domain_preview` trả kết nối, cột khớp, số lượt khớp theo cột và số giá trị có dạng PHP serialize bị bỏ qua. `replace_domain_execute` nhận nguyên kết quả qua `preview`, đối chiếu lại và bắt buộc sao lưu. |
| Nhập SQL và seed | `restore_database_file` mặc định `backupFirst = true`. `nasani_seed_run` luôn sao lưu DB đã có. Gửi `endpoint` để đối chiếu máy chủ trên màn hình xác nhận. Khi chuẩn bị bản dump, bỏ các dòng lệnh riêng dùng để tạo, xóa, sửa hoặc chuyển database. `safetyBackup` chứa vị trí bản sao khi thao tác hoàn tất. |
| Phục hồi dự án | `backup_restore_preview` nhận `id`, `targetMode`, `targetName`. `backup_restore` nhận thêm `preview`. `data.status = partial` có nghĩa thao tác đã bắt đầu và có bước lỗi. Xem `steps`, `failedStage`, `recoveryDirectory` và `safetyBackup`. |
| Đa ngôn ngữ | Quét sử dụng kết nối workspace. Gửi `endpoint`, `database`, `sourceLang`, `targetLang`, `selectedTables` và `site` vào `multilang_preview`. `multilang_execute` nhận thêm `preview`, đối chiếu lại trước khi ghi. `multilang_sync_config` là lệnh riêng cho `endpoint`, `database`, `site`, `targetLang` và `config` đã xác nhận. |


## Deploy tệp qua FTP/SFTP

- `deploy_preview` nhận `projectDir`, `ftpConfig` nếu đã chọn đích và `options`. Kết quả có `fileCount`, `totalBytes` và `files[].relPath`.
- `deploy_inspect_conflicts` trả `previewId`, `expiresAt`, `target`, `hasBaseline`, `writeAllowed`, `scannedCount`, `totalCount`, `summary` và `items`. Mỗi mục có `relPath`, `status`, `reason`, `requiresDecision`, `canDiff`, `localSize`, `remoteExists` và `remoteSize`.
- `deploy_run` nhận `projectDir`, `ftpConfig` và `conflictDecisions: { previewId, overwriteFiles, skipFiles }`. Backend ràng buộc preview với dự án và đích đã xem. Preview hết hạn sau 10 phút và chỉ dùng một lần. Chỉ môi trường Demo được ghi tệp.
- `deploy-progress` gửi `previewId`, `jobId`, `deployId`, `file`, `index`, `total` và `percent`. Lệnh `deploy_abort` nhận `previewId` từ phiên đang xử lý.
- Kết quả lệnh chạy và lịch sử dùng `status` với các giá trị `success`, `no_changes`, `partial`, `failed`, `cancelled` và `needs_review`. Lỗi theo tệp có `relPath`, `stage` và `message`.
- `deploy_profiles_list` và `deploy_profiles_save` trả cấu hình và cờ yêu cầu nhập lại mật khẩu. Các lệnh kết nối nhận `ftpConfig.id` để tìm mật khẩu đã lưu khi tài khoản, host, giao thức và cổng khớp hồ sơ. Có thể nhập mật khẩu theo phiên qua trường `password`.
- `deploy_rollback_preview` nhận `deployId` và `ftpConfig`, trả `target`, `projectDir`, `previewId`, `filesToRestore`, `retainedFiles` và vị trí sao lưu. Khi thiếu cấu hình host, trả thông tin lưu cục bộ. `deploy_rollback` dùng payload như `deploy_run` và chạy danh sách khôi phục đã xem.
- `deploy_reconcile` nhận `deployId` và `ftpConfig`, trả kết quả đối chiếu trong `items` và danh sách thử lại trong `retryFiles`. Dùng `projectDir` và `previewId` của báo cáo với `deploy_run` để thử lại phần đã chọn. `deploy_sync_db` xuất SQL cục bộ theo `options.localDbName`.
