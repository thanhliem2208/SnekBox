# DEVTOOL · Kế hoạch thiết kế lại Dashboard cho Rust + Tauri

**Phạm vi duy nhất** — Dashboard của ứng dụng desktop mới trong [snekbox/apps/desktop](../snekbox/apps/desktop/). Giữ nguyên toàn bộ ứng dụng Electron cũ ở thư mục gốc, bao gồm `ui/`, `main.js`, `preload.js`, `core/`, `services/`, `package.json` và quy trình đóng gói cũ.

**Trạng thái** — Đã triển khai phần giao diện và kiểm thử logic tự động (82/82 test đạt). Chờ nghiệm thu trực quan trên trình duyệt (Chrome remote debugging chưa bật) và nghiệm thu nhị phân Windows Tauri/WebView2 (toolchain `rustup` cục bộ bị thiếu manifest). DEVTOOL là tên dùng trong bản thiết kế. Giữ nguyên tên gói, định danh và cấu hình phát hành SnekBox 2.0 của Tauri.

**Mục tiêu** — Từ Dashboard, người dùng nhận ra dịch vụ đang chạy, sao chép đúng cổng, khởi động lại dịch vụ và đọc log liên quan ngay trên cùng màn hình.

## 1. Điểm tích hợp trong ứng dụng mới

[Cấu hình Tauri](../snekbox/apps/desktop/src-tauri/tauri.conf.json) nạp trực tiếp thư mục `../ui`. Dashboard hiện dùng HTML, CSS và JavaScript thuần. Giao diện mới sẽ nằm trong cửa sổ Tauri hiện có, giữ sidebar, điều hướng, lựa chọn giao diện và các màn chức năng khác. Thiết kế tập trung vào chế độ tối, đồng thời kiểm tra để chế độ sáng vẫn đọc được.

| Khu vực | Tệp tham chiếu trong ứng dụng mới | Hướng thiết kế |
|---|---|---|
| Khung Dashboard | [index.html](../snekbox/apps/desktop/ui/index.html#L202), [dashboard.js](../snekbox/apps/desktop/ui/modules/dashboard.js) | Mở rộng thanh dịch vụ thành thẻ hoặc danh sách. Đưa chỉ số từng tiến trình lên thẻ. Giữ lối vào dự án gần đây, cảnh báo và tác vụ |
| Tìm kiếm và điều hướng | [app.js](../snekbox/apps/desktop/ui/app.js), [store.js](../snekbox/apps/desktop/ui/components/store.js) | Dùng lại bảng lệnh Ctrl+K và trạng thái chung. Tránh tạo thêm thanh tìm kiếm, nút toàn cục hoặc phím tắt trùng |
| Dịch vụ và tài nguyên | [services.js](../snekbox/apps/desktop/ui/modules/services.js), [telemetry.rs](../snekbox/apps/desktop/src-tauri/src/ipc/telemetry.rs) | Dùng chung trạng thái với màn Dịch vụ. Đối chiếu PID, RAM, thời gian CPU và uptime |
| Nhật ký | [logs.js](../snekbox/apps/desktop/ui/modules/logs.js), [services.rs](../snekbox/apps/desktop/src-tauri/src/ipc/services.rs) | Đọc phần cuối log theo dịch vụ. Cho phép mở màn Nhật ký đầy đủ để tra cứu thêm |
| Giao tiếp với Rust | [tauri-api.js](../snekbox/apps/desktop/ui/bridge/tauri-api.js) | Dùng các lệnh và sự kiện sẵn có qua `window.api`. Giữ nguyên hợp đồng IPC và quyền Tauri |
| Kiểu dáng | [style.css](../snekbox/apps/desktop/ui/style.css), [media.css](../snekbox/apps/desktop/ui/media.css) | Giới hạn kiểu dáng trong Dashboard, tách responsive vào media.css và kiểm tra các thành phần dùng chung |

**Phương án frontend** — Để giữ bộ công cụ React, Tailwind CSS, Lucide và Framer Motion theo yêu cầu thiết kế, chỉ gắn React vào vùng nội dung Dashboard. Biên dịch tài nguyên cục bộ trong dự án Tauri, giới hạn CSS của Tailwind trong vùng này và tránh để JavaScript cũ cùng cập nhật một phần tử với React. Tận dụng bảng lệnh và lớp giao tiếp Rust hiện có. Không thêm phụ thuộc vào dự án Electron hay tạo bản HTML độc lập.

## 2. Bố cục đề xuất

Lấy cửa sổ **1280 × 820** làm mốc. Chia màn hình theo chiều dọc, dành khoảng hai phần ba vùng làm việc cho dịch vụ và phần còn lại cho log. Tính chiều rộng khả dụng sau khi trừ sidebar và lề. Với dữ liệu minh họa, ưu tiên nhìn đủ sáu thẻ và ít nhất năm dòng log. Khi thiếu chỗ, chuyển sang danh sách gọn.

| Vùng | Bên trái | Ở giữa | Bên phải |
|---|---|---|---|
| Toolbar cố định | Biểu tượng terminal cách điệu, DEVTOOL, **Số đang chạy / tổng** | Khoảng trống linh hoạt | Search or run a command · Ctrl+K · **Start All** |
| Tiêu đề khu vực | **Local Services** | | Lọc trạng thái · Chuyển thẻ/danh sách |
| Hàng 1 | Nginx | PHP | MySQL |
| Hàng 2 | Redis | Node.js · Vite | Mailpit |
| Thanh Live Logs | Biểu tượng terminal, **Live Logs**, chấm kết nối | All · Nginx · MySQL · Errors | Auto-scroll · Clear · Thu gọn |
| Vùng log toàn chiều ngang | Thời gian | Dịch vụ và mức độ | Nội dung sự kiện, chiếm phần rộng nhất |

**Thẻ dịch vụ** có ba hàng. Giữ các công tắc và nút tác vụ thẳng cột để người dùng có thể thao tác theo trí nhớ.

1. Biểu tượng đơn sắc, tên và phiên bản nằm bên trái. Trạng thái có chấm và chữ ngay dưới tên. Công tắc ở góc phải.
2. CPU và RAM dùng số đơn cách, căn cùng đường cơ sở. Nếu đủ chỗ, thêm biểu đồ CPU nhỏ màu xám để nhìn xu hướng. Dịch vụ dừng hiển thị dấu gạch ngang.
3. Chip `localhost:port` ở trái, nút Restart và menu `⋯` ở phải. Đường phân cách mảnh tách hàng thao tác khỏi chỉ số.

Ở chế độ danh sách, mỗi dịch vụ chiếm một hàng theo thứ tự tên, trạng thái, cổng, CPU, RAM và thao tác. Chuyển chế độ giữ nguyên thứ tự, bộ lọc và dịch vụ đang xem log.

## 3. Hệ thống thị giác

| Thành phần | Quy ước |
|---|---|
| Bề mặt | Nền ứng dụng `#09090B`, thẻ `#111113`, hover hoặc chọn `#18181B`, lòng terminal `#050507`. Tránh đen tuyệt đối |
| Chiều sâu | Viền trắng 6%, ánh sáng cạnh trên phía trong màu trắng 5% trên thẻ và nút active. Không dùng viền sáng dày |
| Kính mờ | Toolbar và bảng lệnh dùng nền `#111113` ở 75%, làm mờ hậu cảnh mức vừa. Quầng sáng trung tính 6% tập trung giữa mép trên |
| Màu chức năng | Emerald `#10B981` cho trạng thái chạy, tín hiệu trực tiếp và điều khiển chính đang bật. Amber `#F59E0B` cho chuyển trạng thái và cảnh báo. Rose `#F43F5E` cho lỗi và chấm dừng tĩnh, giảm độ nổi khi dừng chủ động |
| Chữ | Inter hoặc Geist, tiêu đề hơi sít chữ. Tiêu đề khu vực 20–24 px, tên dịch vụ 15–16 px, nhãn 12–14 px. Ưu tiên cỡ chữ co giãn bằng `clamp()` |
| Số liệu | Font mono và chữ số cùng độ rộng cho cổng, IP, uptime, CPU, RAM, thời gian log. Chừa đủ chỗ để đổi từ 9,9% sang 10,0% mà không đẩy nút |
| Khoảng cách | Theo nhịp 4 px. Lề ngoài 20–32 px, khoảng cách thẻ 12–16 px, đệm trong 16–20 px. Bo thẻ 12–14 px, nút 8 px, trạng thái dạng viên thuốc |
| Biểu tượng | Lucide cho thao tác. Logo dịch vụ đơn sắc, cùng trọng lượng thị giác. Luôn kèm nhãn chữ cho trạng thái |

## 4. Dữ liệu thực từ Rust và mẫu đối chiếu bố cục

Bố cục sáu thẻ ở mục 2 minh họa một trường hợp sử dụng. Khi mở app, lấy danh sách từ `window.api.state()`, đối chiếu [khai báo dịch vụ](../snekbox/resources/services/) và cấu hình đang dùng. Số lượng thẻ, phiên bản, cổng và tổng dịch vụ thay đổi theo máy. Không gán cố định 4/6 hoặc tạo tiến trình giả để lấp chỗ trống.

| Thẻ minh họa | Cách hiển thị trong Tauri |
|---|---|
| Nginx | Lấy cổng theo cấu hình thực tế. [Khai báo hiện tại](../snekbox/resources/services/nginx.json) dùng 8088 |
| PHP 8.3 | [PHP 8.3](../snekbox/resources/services/php83.json) là runtime. Hiển thị phiên bản và trạng thái cài đặt. Chỉ hiện cổng, log và nút điều khiển nếu có tiến trình riêng được Rust quản lý |
| MySQL 8.0 | Theo máy chủ đã chọn trong Cài đặt, có thể là MySQL hoặc MariaDB. Hiển thị đúng tên, phiên bản và cổng |
| Redis | Dùng cổng cấu hình, mặc định 6379. Cho sao chép địa chỉ và điều khiển khi đã cài |
| Node.js · Vite | [Node.js](../snekbox/resources/services/nodejs.json) là runtime. Chỉ hiển thị Vite và cổng dự án nếu có dữ liệu tiến trình tương ứng |
| Mailpit | Phân biệt cổng web 8025 với cổng SMTP. Chỉ mở trình duyệt cho địa chỉ web đang hoạt động |

- **Đếm dịch vụ** — Phân biệt dịch vụ có thể chạy, runtime và mục chưa cài. Đếm theo nhóm dịch vụ đã cài thuộc phạm vi chạy của Rust, gồm máy chủ database đã chọn. Vẫn hiển thị tiến trình khác đang hoạt động để người dùng biết phạm vi khi dừng tất cả.
- **Tài nguyên** — Đọc `telemetryServices()` theo ID và PID. Quy đổi RAM từ byte sang MB. Tính CPU từ chênh lệch thời gian CPU giữa hai lần đo cùng PID, thống nhất cách quy đổi theo số lõi. Hiện dấu gạch ngang khi chưa đủ mẫu hoặc PID thay đổi.
- **Trạng thái rỗng** — Khi chưa có dịch vụ, dẫn tới màn Dịch vụ để cài đặt. Nếu IPC lỗi, hiển thị nguyên nhân và nút thử lại. Không suy diễn lỗi kết nối thành trạng thái Stopped.

## 5. Đặc tả tương tác trong Tauri

| Thao tác | Phản hồi và điều kiện |
|---|---|
| Bật, dừng hoặc restart | Gọi `start`, `stop` hoặc `restart` theo ID. Hiện trạng thái chờ và khóa lệnh xung đột khi Rust báo bận. Đồng bộ lại bằng `onStatus` và `state()` sau cả thành công lẫn thất bại |
| Start All / Stop All | Giữ quy tắc hiện tại của ứng dụng mới. Khi có dịch vụ đang chạy, hiển thị Stop All. Khi tất cả đã dừng, hiển thị Start All. Dùng `startAll()` và `stopAll()` theo phạm vi Rust, độc lập với bộ lọc. Bảng lệnh vẫn cho phép chọn cả hai thao tác |
| Restart | Chỉ bật cho dịch vụ đang chạy. Mở log tương ứng, báo Restarting màu amber và kiểm tra lại PID, uptime sau khi hoàn tất. Hiện lỗi thực tế nếu khởi động thất bại |
| Chọn thẻ | Lọc log đúng nguồn. Với runtime, mở thông tin phiên bản. Nút sao chép, công tắc và menu không kích hoạt thao tác chọn thẻ |
| Cổng | Hiện biểu tượng sao chép khi hover hoặc focus. Báo Copied sau khi thành công. Nếu clipboard bị chặn, cho chọn địa chỉ thủ công. Chỉ mở trình duyệt cho cổng web |
| Menu ⋯ | Hiển thị các hành động được hỗ trợ như mở cấu hình hiện có, xem log hoặc tới màn Dịch vụ. Dùng luồng lưu cấu hình của ứng dụng |
| Tìm kiếm | Dùng bảng lệnh Ctrl+K hiện có, bổ sung tìm theo dịch vụ và cổng. Phím lên/xuống để chọn, Enter thực thi, Esc đóng và trả focus |
| Lọc trạng thái | Lọc danh sách đang xem. Giữ nguyên tổng trên toolbar. Khi không có kết quả, cho phép bỏ lọc |

### Live Logs

- Mặc định mở **All** và bật Auto-scroll. Giữ **Errors** và tạo tab theo nguồn thực tế. Với Nginx và MySQL, bộ tab mẫu là **All · Nginx · MySQL · Errors**. Chọn dịch vụ khác sẽ mở tab tương ứng.
- Dùng `logs(id, count)` để đọc tối đa 500 dòng gần nhất mỗi lần theo giới hạn hiện tại của Rust. Cập nhật định kỳ có giới hạn, tránh chồng yêu cầu và lặp dòng. Loại bỏ kết quả đến muộn nếu người dùng đã đổi nguồn.
- Giữ thời gian, nguồn, mức độ và nội dung gốc nếu có. Phân biệt INFO, WARN và ERROR bằng cả chữ lẫn màu. Khi restart, làm mới log ngay sau khi nhận trạng thái mới. Không tạo thông điệp thành công giả.
- Khi người dùng cuộn lên, tạm ngừng tự cuộn và báo số dòng mới. Khi thu gọn, giữ bộ lọc và vị trí đọc. Tạm dừng đọc định kỳ khi ẩn Dashboard hoặc thu xuống khay, cập nhật lại khi mở.
- **Clear** chỉ dọn các dòng đang hiển thị trong phiên Dashboard. Giữ mốc đã đọc để lần cập nhật sau không đưa lại dòng cũ. Không gọi `clearLogs` vì lệnh này tác động lên tệp log thực.

## 6. Chuyển động và kích thước cửa sổ

| Tình huống | Hành vi đề xuất |
|---|---|
| Di chuyển chuột trên thẻ | Ánh sáng mảnh chạy theo con trỏ ở viền. Chỉ chấm Running phát nhịp nhẹ |
| Nhấn nút hoặc công tắc | Framer Motion thu về 97% khi nhấn, trả về kích thước gốc khi thả |
| Chuyển tab log | Chỉ báo dùng chung `layoutId`, chuyển động lò xo ngắn. Giữ thanh tab đứng yên |
| Thu và mở log | Trượt dọc 180–240 ms, giữ thanh tiêu đề và tránh làm mất vị trí đang đọc |
| Giảm chuyển động | Tắt nhịp sáng và hiệu ứng bám chuột, chuyển trạng thái tức thì. Giữ viền focus rõ khi dùng bàn phím |
| 1280 × 820 mặc định và cửa sổ lớn hơn | Ưu tiên ba cột khi vùng nội dung đủ rộng. Log chiếm toàn chiều ngang vùng nội dung và cuộn độc lập |
| 1024 × 768 | Hai cột hoặc danh sách gọn. Ẩn biểu đồ phụ trước khi thu hẹp vùng số liệu |
| 960 × 640 tối thiểu | Ưu tiên danh sách gọn, giữ cổng, trạng thái và điều khiển trong tầm nhìn. Cho phép thu gọn log. Kiểm tra cả khi sidebar mở và thu gọn |

## 7. Checklist triển khai và nghiệm thu sau khi chốt thiết kế

- [x] **Khoanh vùng** — Chỉ triển khai trong `snekbox/apps/desktop/` (và `scripts/preview-ui.js` thêm MIME `.woff2`). Không sửa mã nguồn Electron cũ (`ui/`, `main.js`, `preload.js`, `core/`, `services/`).
- [x] **Bố cục** — Dựng Dashboard trong cửa sổ Tauri với React portal cho cụm trái (`DEVTOOL`, bộ đếm `running/total`) và một nút toàn cục duy nhất (`Chạy tất cả` / `Dừng tất cả`) ở bên phải cạnh `Tìm nhanh · Ctrl K`.
- [x] **Dữ liệu** — Đã tách và kiểm thử `helpers.js` (8/8 test): phân biệt dịch vụ chạy được, runtime (`PHP`, `Node.js`), chưa cài, DB theo `databaseServer` (và tiến trình ngoài phạm vi đang chạy), cổng chính/phụ (`Mailpit SMTP :1025`), khóa cấu hình Rust (`httpd.conf`, `my.ini`, `php.ini`), tính CPU delta theo PID và hiển thị lỗi IPC kèm nút `Thử lại`.
- [ ] **Tương tác** — Đã triển khai đầy đủ khóa bận, đồng bộ `state()` sau cả thành công/thất bại, menu `⋯` (Xem log, Mở màn Nhật ký, Sửa cấu hình, Mở trình duyệt, Thông tin phiên bản, Quản lý dịch vụ, `Esc` trả focus), sao chép cổng kèm fallback modal, chuyển Thẻ/Danh sách và lọc trạng thái. Chưa kiểm thử trực tiếp trên workspace dịch vụ thật.
- [x] **Nhật ký** — Đã triển khai đọc tối đa 500 dòng qua `logs(id, 500)`, loại kết quả đến muộn bằng `epochRef`, tách 3 cột (thời gian thật hoặc `—`, nguồn + mức `INFO`/`WARN`/`ERROR`, nội dung), tab động, `Auto-scroll` kèm badge `+N`, thu/mở giữ vị trí đọc và nút `Clear` chỉ dọn dòng trên giao diện (không gọi `clearLogs`).
- [x] **Vòng đời** — Đã tạm dừng polling khi `document.hidden` hoặc rời màn Dashboard, cập nhật lại ngay qua `visibilitychange` / `devtool-dashboard-show`, chặn chồng yêu cầu (`inFlightRef`) và dọn timer/listener khi unmount.
- [ ] **Nghiệm thu** — Chưa kiểm tra trực quan qua Chrome (lỗi thiếu `DevToolsActivePort` do chưa bật `chrome://inspect/#remote-debugging`) và chưa chạy bản build Tauri/WebView2 trên Windows ở 960 × 640, 1024 × 768, 1280 × 820, 1440 × 900, DPI 100%/125%/150% do toolchain `stable-x86_64-pc-windows-msvc` trên máy thiếu manifest.
