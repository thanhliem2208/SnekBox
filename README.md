# SnekBox 2.0

Ứng dụng quản lý môi trường phát triển web local trên Windows, sử dụng Rust và Tauri 2. Mã nguồn ứng dụng hiện tại nằm trong `mystack/`; bản Electron 1.x đã được gỡ khỏi dự án.

## Chạy ứng dụng desktop

Yêu cầu Rust/Cargo, Visual Studio Build Tools với bộ công cụ C++ và Windows SDK, cùng Microsoft Edge WebView2 Runtime.

```powershell
npm start
```

## Build desktop và CLI

```powershell
npm run build
```

File thực thi được tạo trong `mystack/target/release/`.

## Xem trước giao diện

Chỉ cần Node.js >= 20, không cần cài dependency hay Rust:

```powershell
npm run preview
```

Mở `http://localhost:4173`. Bản preview dùng dữ liệu mẫu, không điều khiển dịch vụ thật. Xem [hướng dẫn preview](docs/UI-PREVIEW.md).

## Phát triển dashboard

```powershell
npm --prefix mystack/apps/desktop/dashboard ci
npm run build:dashboard
```

Các file dashboard đã build được lưu trong `mystack/apps/desktop/ui/assets/` và được Tauri sử dụng trực tiếp. Chỉnh giao diện tại `mystack/apps/desktop/ui/`; CSS desktop nằm trong `style.css`, responsive nằm trong `media.css`.

## Kiểm thử

```powershell
npm test
npm run test:rust
```

## Cấu trúc dự án

- `mystack/apps/desktop/src-tauri/`: ứng dụng desktop, IPC và cấu hình Tauri.
- `mystack/apps/desktop/ui/`: giao diện ứng dụng và lớp preview.
- `mystack/apps/desktop/dashboard/`: mã nguồn React và công cụ build dashboard.
- `mystack/apps/cli/`: ứng dụng CLI.
- `mystack/crates/`: các thư viện Rust quản lý dịch vụ, dự án, database, backup, deploy và công cụ phát triển.
- `mystack/resources/`: manifest dịch vụ và template cấu hình đi kèm app mới.
- `portal/`: cổng quản lý bản quyền và cập nhật.
- `scripts/`: công cụ preview, kiểm thử giao diện và cập nhật icon.
- `docs/`: hướng dẫn, kế hoạch và báo cáo kiểm tra; tài liệu Electron cũ được giữ để tham khảo lịch sử chuyển đổi.

Các thư mục dữ liệu cục bộ như `data/`, `www/`, `bin/`, `runtime/` và `logs/` không được đưa lên Git.

Xem [chi tiết kiến trúc Rust/Tauri](mystack/README.md).
