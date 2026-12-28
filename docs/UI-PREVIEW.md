# Xem trước giao diện SnekBox

Bản preview dùng trực tiếp HTML/CSS/JS trong `mystack/apps/desktop/ui`. Không cần Rust, Visual Studio Build Tools, Electron hay `npm install`.

## Link xem trực tiếp

[Mở SnekBox UI Preview](https://snekbox-ui-preview-2208.kh-ng-gian-l-2505.chatgpt.site)

Link được triển khai bằng Sites và giới hạn cho tài khoản chủ sở hữu. Đăng nhập đúng tài khoản ChatGPT để xem.

Bản cập nhật 28/12/2026 đã đồng bộ giao diện sáng/tối, bố cục các màn chính, theme theo hệ thống và menu điện thoại. Xem [kết quả kiểm tra](UI-REDESIGN-RESULTS.md).

Site ID: `appgprj_6b31e363b2188191b208acad0161cfd1`. Mã nguồn đóng gói và cấu hình hosting nằm trong `.preview-site/host/` (được Git bỏ qua). Bản triển khai chỉ chứa thư mục UI và dữ liệu mẫu.

## Xem trên GitHub Codespaces

1. Đưa thay đổi lên repository GitHub.
2. Mở repository, chọn **Code → Codespaces → Create codespace on main** (hoặc nhánh chứa thay đổi).
3. Chờ môi trường mở xong. Cấu hình `.devcontainer/devcontainer.json` tự chạy preview và chuyển tiếp cổng **4173**.
4. Trong tab **Ports**, chọn **Open in Browser** ở cổng **4173** nếu trình duyệt chưa tự mở.

Nếu server chưa chạy, mở terminal trong Codespaces và chạy:

```sh
npm run preview
```

Chỉnh giao diện trong `style.css`, responsive trong `media.css`, cấu trúc trong `index.html` và các module JavaScript. Tải lại trang để xem thay đổi. Dừng Codespace sau khi dùng để tiết kiệm hạn mức.

## Chạy nhẹ trên máy có Node.js

```sh
npm run preview
```

Mở `http://localhost:4173`. Có thể đổi cổng qua biến môi trường `PORT`.

## Phạm vi bản preview

- Dashboard, dịch vụ, dự án, chi tiết dự án, database, backup, Git, nhật ký và các form dùng dữ liệu mẫu.
- Có thể chuyển màn hình, đổi sáng/tối, thu gọn sidebar, mở wizard tạo dự án và mô phỏng bật/tắt dịch vụ.
- Terminal và trợ lý chỉ trả phản hồi mẫu. Những thao tác chưa mô phỏng sẽ hiển thị thông báo cần ứng dụng desktop.
- Dữ liệu mẫu được tạo lại khi tải lại trang; lựa chọn giao diện được lưu riêng trong trình duyệt. Nút **Đặt lại bản xem trước** xóa lựa chọn này.
- Lớp preview chỉ hoạt động trên HTTP/HTTPS khi không có Tauri. Khi chạy ứng dụng desktop, API Rust vẫn được sử dụng.
- Bản preview không kết nối database, hosting hay dịch vụ thật và không nhận thông tin đăng nhập thật.

## Đồng bộ bản được host

Bản được host là ảnh chụp mã nguồn tại thời điểm triển khai. Sau khi sửa giao diện trong repository, cần đóng gói và triển khai lại để cập nhật link. Codespaces luôn phục vụ các file đang chỉnh trong Codespace đó.
