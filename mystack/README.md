# MyStack 2.0 (Rust + Tauri 2)

Phiên bản nâng cấp toàn diện của MyStack theo `../docs/PLAN-RUST-TAURI.md`, đặt tách biệt trong thư mục `mystack/` để giữ nguyên bản Electron gốc.

## Phạm vi đã triển khai (G0–G5 + CLI)

- **12 crate lõi trong Cargo Workspace**:
  - `mystack-core`: DTO camelCase, `IpcResponse`, template engine, kiểm tra hợp lệ, chuẩn hóa tên site tiếng Việt, ẩn bí mật trong log.
  - `mystack-config`: `Settings` (giữ trường JSON lạ), kiểm tra VIP offline/online, registry manifest + tự phát hiện PHP.
  - `mystack-storage`: Layout v2 gồm 8 thư mục (`core`, `bin`, `config`, `data`, `www`, `backups`, `storage`, `user`), `mystack.json`, đọc v1 chỉ đọc, khóa workspace đơn tiến trình, `JobQueue` hỗ trợ hủy/dedupe/khôi phục khi crash, SQLite (`rusqlite` bundled), kiểm kê v1 và dọn dẹp theo kế hoạch.
  - `mystack-services`: quản lý tiến trình dịch vụ (Apache, MariaDB/MySQL, PHP, ...), guard chống init đè datadir, VirtualHost HTTP/HTTPS, đồng bộ `hosts` qua UAC, SSL OpenSSL CA/SAN, PHP extensions, `phpMyAdmin`, health check, telemetry gốc bằng `sysinfo`, cài ZIP/PHAR chống Zip Slip.
  - `mystack-database`: quản lý DB, query an toàn/ghi, clone, export/import streaming, so sánh schema, tìm & thay domain, lịch sử thao tác.
  - `mystack-git`: status, diff, branch, checkout, commit, pull, push, log, clone, `.gitignore` presets.
  - `mystack-terminal`: môi trường PATH/PHPRC theo site, terminal ngoài và `TerminalHub` tích hợp (`powershell`/`cmd`) + lưu lệnh nhanh.
  - `mystack-projects`: `.env`, presets, clone/rename, Composer (chặn chạy cho NASANI), scaffold wizard, kiểm tra môi trường PHP/semver, workspace prefs/launch session, đọc log theo cursor chống xoay file, mở editor tại đúng dòng.
  - `mystack-backup`: backup ZIP + SHA-256 + xác minh trước retention, kiểm thử phục hồi DB tạm (loại `CREATE/DROP/USE DATABASE`), restore & `BackupScheduler`.
  - `mystack-deploy`: profiles (phát hiện & giữ nguyên mật khẩu `enc:` từ Electron, gắn cờ `requiresPasswordReentry`/`requiresDbPasswordReentry`, không ghi `enc:` vào `.env`), client FTP/SFTP hợp nhất (`RemoteClient`), đối chiếu 3 chiều & diff (ẩn `.env`), backup trước ghi đè, rollback, sync DB (lọc `DEFINER`), kiểm tra URL sau deploy.
  - `mystack-nasani`: kiểm tra tương thích/quét dự án, sửa namespace `NASANICORE`, dọn thumbs/ảnh thừa (khóa khi DB chưa kiểm đủ), báo cáo/so sánh/export, đa ngôn ngữ (`column_duplicate`/`row_clone`) & đồng bộ `config/app.php`.
  - `mystack-assistant`: cấu hình/mask API key, agent OpenAI/Gemini hỗ trợ hủy, planner lệnh cục bộ tiếng Việt, export/preview/apply profile, kiểm tra cập nhật semver.
- **Tauri 2 Desktop App (`apps/desktop/src-tauri/`)**:
  - Đã đăng ký đủ **179 lệnh IPC** (170 hàm gốc + 9 hàm v2 gồm `migration_run` và `migration_rollback_export`) và **13 sự kiện** với System Tray, single-instance, `startMinimized`, `closeToTray`, `JobQueue` và `BackupScheduler` nền.
- **Layout v2 UI & Kiểm thử phát hành**:
  - `apps/desktop/ui/bridge/v2-storage-migration.js` & `v2-storage-migration.css`: banner cảnh báo workspace trên Dashboard, tab `Cài đặt → Lưu trữ & v2` (thống kê 8 vùng dữ liệu, xem trước/dọn dẹp theo `planId`, kiểm kê/lập kế hoạch/chạy chuyển đổi v1 → v2, xuất quay lui v2 → v1) và mục **Chuyển dữ liệu giao diện (`localStorage`)** cho site ghim & lịch sử trợ lý AI (chỉ chuyển lịch sử chat khi người dùng chọn).
  - `crates/*/tests/release_matrix.rs`: bộ test tích hợp ma trận `FS01–FS03`, `MIG01–MIG03`, `REL02`, `DB01–DB02`, `WEB01`, `JOB01`, `DEP01–DEP02`, `NAS01`, `SEC01`.
  - `tests/contracts/IPC-CONTRACTS.md`, `tests/fixtures/README.md` & `scripts/create-v1-fixtures.ps1`.
- **CLI đầy đủ (`apps/cli/`)**:
  - Cờ toàn cục: `-w/--workspace <path>`, `--json`, `-h/--help`, `-V/--version`.
  - `mystack doctor | status`
  - `mystack service list | start <id> | stop <id> | restart <id> | logs <id> [count]`
  - `mystack php list | use <php_id>`
  - `mystack site list | create <name> | enable <name> | disable <name> | php <name> <php_id> | cache-clear <name>`
  - `mystack db list | create <name> | backup <name> | restore <name> <sql_file>`
  - `mystack backup list | create <site> [full|source|database] | verify <id>`
  - `mystack storage overview | cleanup-preview [tmp_hours] [dl_days] | cleanup-apply <plan_id>`
  - `mystack migrate inspect [v1_root] | plan <v1_root> <v2_root> | run <v1_root> <v2_root> | rollback <v2_root> <out_v1_dir>`
  - `mystack nasani inspect <site> | validate <site> [db_name] | clear-thumbs <site>`
- **UI Bridge & script**:
  - `apps/desktop/ui/bridge/tauri-api.js`: 0 stub còn lại, 100% khớp `preload.js` + 9 API v2.
  - `scripts/sync-ui.ps1`, `scripts/benchmark-ram.ps1`.

## Lệnh build (khi máy đã cài Rust + MSVC Build Tools)

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\sync-ui.ps1
cargo test --workspace
cargo build --release -p mystack-desktop
cargo build --release -p mystack-cli
```
