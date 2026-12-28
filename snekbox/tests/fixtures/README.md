# Dữ liệu mẫu kiểm thử (Fixtures)

## Bộ test tự động (`crates/*/tests/release_matrix.rs`)

Các bài kiểm thử tích hợp tự tạo thư mục tạm độc lập bằng `tempfile::tempdir()` để không ảnh hưởng workspace thật:

- `FS01`: Workspace có dấu tiếng Việt và khoảng trắng.
- `FS02`: Đường dẫn trùng/lồng nhau, traversal `..`, chặn dọn tệp ngoài `tmp/`, và chặn Zip Slip.
- `FS03`: Backup ZIP bị chỉnh sửa (SHA-256 mismatch).
- `MIG01`: Chuyển đổi v1 → v2 đầy đủ, kiểm tra giữ nguyên nguồn và tạo journal.
- `MIG02`: Chặn chuyển đổi khi thiếu `.initialized` hoặc thư mục đích không trống.
- `MIG03`: Tách `sites.json`, nhập SQLite hai lần không trùng, xuất quay lui về v1 (gồm `db-history.json` và `deploy-history.json`).
- `REL02`: Mô phỏng nâng cấp `core/`, xác minh `snekbox.json` `workspaceId` và 7 vùng dữ liệu còn lại không bị ghi đè.
- `DB01`: Chặn init đè datadir có dữ liệu nhưng thiếu marker `instance.json`.
- `DB02`: Lọc `CREATE/DROP/USE DATABASE` khi test-restore.
- `WEB01`: Dual PHP VirtualHost và bảo toàn block hosts ngoài SnekBox.
- `JOB01`: Dedupe job nền và chặn hủy job không cho phép.
- `DEP01`: 6 trạng thái xung đột, cô lập baseline, biến đổi `.env`, lọc `DEFINER`.
- `DEP02`: Mật khẩu `enc:` từ Electron `safeStorage` yêu cầu nhập lại, bảo toàn bản cũ trên đĩa và không rò vào `.env`.
- `NAS01`: Đọc `type-photo.php`, sửa namespace `NASANICORE`, khóa dọn upload khi thiếu DB coverage.
- `SEC01`: Ẩn mật khẩu, URL credentials, API key và khóa VIP.

## Script tái lập Fixture v1 (`scripts/create-v1-fixtures.ps1`)

Tạo 4 bộ fixture cô lập (`v1-minimal`, `v1-full`, `v1-broken`, `v1-junction`) kèm `manifest.json`:

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\create-v1-fixtures.ps1 -Force
```

Hoặc chỉ định thư mục tạm riêng:

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\create-v1-fixtures.ps1 -OutDir "$env:TEMP\snekbox-v1-fixtures" -Force
```
