# SnekBox 2.2

**Ứng dụng desktop để phát triển web local trên Windows.**

SnekBox đưa dịch vụ web, dự án, cơ sở dữ liệu, terminal và Git vào cùng một giao diện. Bạn có thể bật Apache và MariaDB, thêm một dự án PHP có sẵn, mở website qua tên miền local và xem log ngay trong ứng dụng. SnekBox được xây dựng bằng Rust và Tauri 2, với giao diện tiếng Việt.

[Tải bộ cài Windows](https://github.com/thanhliem2208/SnekBox/releases/latest) · [Báo lỗi hoặc góp ý](https://github.com/thanhliem2208/SnekBox/issues)

## SnekBox làm được gì?

| Tính năng | Bạn có thể |
| --- | --- |
| **Dịch vụ local** | Cài và quản lý Apache, PHP, MariaDB hoặc MySQL. Chọn phiên bản PHP theo dự án, cấu hình cổng và theo dõi trạng thái dịch vụ. |
| **Dự án web** | Tạo dự án mới hoặc thêm thư mục có sẵn, dùng cấu hình theo loại dự án như Laravel và WordPress, thiết lập tên miền local và HTTPS cho Apache. |
| **Cơ sở dữ liệu** | Tạo, nhân bản và so sánh schema, nhập hoặc xuất SQL, mở phpMyAdmin từ ứng dụng. |
| **Terminal, Git và log** | Mở terminal đúng thư mục dự án, xem thay đổi Git, chuyển nhánh, commit, pull, push và đọc log PHP hoặc log dịch vụ. |
| **Sao lưu và khôi phục** | Sao lưu mã nguồn, cơ sở dữ liệu hoặc cả hai, lên lịch sao lưu và kiểm tra bản sao trước khi phục hồi. |
| **Deploy lên hosting thử** | Dùng FTP hoặc SFTP để xem trước danh sách tệp, đối chiếu với host, gửi tệp đã chọn và khôi phục từng tệp có bản sao. Trên nhánh chính, Deploy cần key VIP và chỉ ghi tệp ở môi trường Demo. |
| **Công cụ NASANICORE** | Kiểm tra cấu hình dự án, quản lý file loại dữ liệu và rà soát ảnh trong thư mục upload. |

## Bắt đầu trên Windows

1. Mở [GitHub Releases](https://github.com/thanhliem2208/SnekBox/releases/latest), tải file có tên kết thúc bằng `_x64-setup.exe` trong mục **Assets** và chạy bộ cài.
2. Mở SnekBox, vào **Dịch vụ** để cài và khởi động Apache, PHP và MariaDB hoặc MySQL theo nhu cầu dự án.
3. Vào **Dự án** để chọn thư mục có sẵn hoặc tạo dự án mới. Mở website từ danh sách dự án để kiểm tra.

## Xem thử giao diện

Cần **Node.js 20 trở lên**. Chạy lệnh dưới đây từ thư mục gốc của repo.

```powershell
npm run preview
```

Mở [localhost:4173](http://localhost:4173). Bản xem thử chạy trong trình duyệt với dữ liệu mẫu.

## Chạy từ mã nguồn

Cần **Node.js 20 trở lên**, **Rust và Cargo**, **Visual Studio Build Tools** có công cụ C++ và Windows SDK, cùng **Microsoft Edge WebView2 Runtime**.

```powershell
npm --prefix snekbox/apps/desktop/dashboard ci
npm start
```

Để build Desktop và CLI, chạy `npm run build`. Các file thực thi nằm trong `snekbox/target/release/`. Bộ lệnh kiểm thử gồm cả JavaScript và Rust.

```powershell
npm test
npm run test:rust
```

Ứng dụng Desktop nằm trong [snekbox/apps/desktop/](snekbox/apps/desktop/), CLI nằm trong [snekbox/apps/cli/](snekbox/apps/cli/) và các thư viện Rust nằm trong [snekbox/crates/](snekbox/crates/). Tìm hiểu thêm trong [tài liệu kiến trúc](snekbox/README.md).
