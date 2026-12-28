# Kết quả tinh chỉnh giao diện SnekBox

Ngày kiểm tra: 28/12/2026. Phạm vi mã nguồn: `snekbox/apps/desktop/ui/`.

Đã triển khai thành công lên [preview riêng tư hiện có](https://snekbox-ui-preview-2208.kh-ng-gian-l-2505.chatgpt.site) bằng Sites, giữ quyền truy cập chỉ chủ sở hữu. Mã nguồn bản triển khai: `cd8bb49bdf8fb26c600020a8bad74bca07b3fe86`.

Đã chuẩn hóa cặp màu nền/chữ cho tiêu đề, nút phụ, nút chính, ô nhập, bộ lọc, số đếm, trạng thái và thông báo. Hộp thoại và trợ lý AI theo theme; vùng mã, diff, terminal và `.env` giữ nền tối với màu chữ riêng. Giảm bóng đổ của panel, chuẩn hóa cỡ chữ và thêm focus bàn phím.

Dashboard tách nút chạy/dừng hệ thống khỏi nút tạo dự án, ưu tiên dự án gần đây và giảm độ nổi của lối tắt. Dự án có nút xóa bộ lọc khi tìm không khớp; thao tác bật/tắt nằm trong menu của dòng. Cài đặt xem trước theme ngay, có nút hoàn nguyên và tự hoàn nguyên khi rời trang mà chưa lưu. Nút đổi nhanh cập nhật lựa chọn trong form mà không xóa các giá trị đang nhập. Lựa chọn Theo hệ thống được giữ riêng với theme đang hiển thị và phản hồi khi hệ điều hành đổi màu.

Quy tắc `hidden` được áp dụng chung để sửa trạng thái rỗng, thanh chọn hàng loạt, các tab Dashboard và từng bước wizard. Responsive nằm trong `media.css`, bao gồm phần Lưu trữ v2. Điện thoại có menu đóng/mở, giữ tìm nhanh và đổi theme; banner preview và nút AI nằm trong luồng trang để không che nội dung. Cửa sổ trò chuyện AI vẫn mở nổi, đóng bằng Escape và trả focus về nút gọi.

## Kết quả kiểm tra web preview

| Hạng mục | Kết quả |
|---|---|
| 13 mục điều hướng, hai theme | Mở được, không có lỗi JavaScript trong lượt kiểm tra |
| Phần tử có `hidden` | Không còn phần tử bị CSS làm hiện ngoài ý muốn |
| Dự án | Lọc không khớp, xóa bộ lọc, chọn/bỏ chọn dòng hoạt động đúng |
| Dashboard | Ba tab chỉ hiện hành động tương ứng |
| Tạo nhanh | Đi qua bước 1 → 2 → 3 → 4 → 3 → 2 → 1; chỉ một bước hiện tại |
| Theme | Xem trước, hoàn nguyên, đổi nhanh, lưu, tải lại và phản hồi thay đổi theme hệ điều hành hoạt động đúng |
| Bàn phím | Ctrl+K mở tìm nhanh; Escape đóng tìm nhanh, AI và menu điện thoại; AI trả focus về launcher |
| Menu thao tác dự án | Mở bằng nút, điều hướng bằng phím mũi tên, Escape trả focus và bấm ngoài đóng menu |
| Responsive | Không tràn ngang toàn trang tại 15 kích thước, trên cả 13 màn |
| Tương phản chữ | axe-core không báo lỗi `color-contrast` trên 26 lượt màn/theme ở 1280 × 820 |
| Bộ test đầy đủ | 74/74 đạt, gồm hai test hồi quy theme mới |

Các kích thước đã kiểm tra: 1440 × 900, 1280 × 820, 1199 × 820, 1121 × 820, 1120 × 820, 992 × 820, 991 × 820, 960 × 640, 769 × 820, 768 × 820, 641 × 820, 640 × 820, 576 × 844, 575 × 844 và 390 × 844. Bảng có thể cuộn ngang trong vùng riêng.

## Đo lại các cặp chữ chính

Tỷ lệ tính từ màu trình duyệt áp dụng sau khi chuyển theme ổn định, có ghép nền alpha. Đây là các cặp màu đặc; không dùng kết quả này để khẳng định mọi điểm của gradient đều đạt.

| Vị trí | Sáng | Tối |
|---|---:|---:|
| Tiêu đề trang | 16,50:1 | 17,97:1 |
| Trạng thái thanh trên | 7,58:1 | 6,99:1 |
| Tìm nhanh | 17,06:1 | 16,96:1 |
| Chạy/dừng tất cả | 17,06:1 | 16,96:1 |
| Làm việc trên Dashboard | 17,06:1 | 16,96:1 |
| Số lượng dự án | 17,06:1 | 16,83:1 |
| Bộ lọc PHP / ô chọn theme | 17,06:1 | 16,96:1 |
| Trạng thái đang chạy | 6,76:1 | 6,27:1 |
| Thông báo lỗi | 5,91:1 | 8,19:1 |

Ảnh và dữ liệu đo cục bộ nằm trong `.preview-site/` (đã được Git bỏ qua): `before-light.png`, `before-dark.png`, `redesign-{light,dark}-{dashboard,sites,settings,services,databases}.png`, `redesign-mobile.png`, `redesign-checks.json`, `redesign-contrast.json` và `redesign-ratios.json`.

## Còn cần nghiệm thu

Chưa kiểm tra build Tauri trên Windows/WebView2, tác vụ dịch vụ/database/deploy thật, toàn bộ trạng thái trống/lỗi/đang xử lý, mọi tab con, focus của tất cả menu/hộp thoại, chế độ gọn và sidebar thu nhỏ trên từng màn, zoom 125%/150% thực tế hoặc tương phản phi văn bản của mọi điều khiển. Kiểm tra axe-core không thay thế việc duyệt hình ảnh và thao tác thủ công. Ba màn Dashboard/Dự án/Cài đặt vẫn cần người dùng duyệt hướng trình bày theo P1 của kế hoạch.
