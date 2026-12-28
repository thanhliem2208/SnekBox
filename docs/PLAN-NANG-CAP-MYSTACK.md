# MyStack · Kế hoạch nâng cấp

**Phase 14 đã chốt.** Hai đề xuất tiếp theo tập trung vào lúc bắt đầu làm việc với một dự án PHP và lúc cần tìm nguyên nhân lỗi trong code.

| Ưu tiên | Tính năng | Điểm mở trong app | Trạng thái |
|---|---|---|---|
| 1 · Phase 14 | Phát hiện xung đột trước khi deploy | Deploy → Xem trước | Đã chốt |
| 2 · Phase 15 | Khởi chạy dự án đúng môi trường PHP | Danh sách dự án → Bắt đầu làm việc | Đề xuất |
| 3 · Phase 16 | Từ lỗi PHP mở đúng file và dòng code | Chi tiết dự án → Logs | Đề xuất |

## Phase 14 · Ngăn ghi đè thay đổi trên hosting

**Tình huống** — Một người sửa trực tiếp file Blade trên host. Người khác deploy giao diện từ bản local cũ. Danh sách file sắp ghi đè hiện có chưa cho biết nội dung nào đã bị sửa sau lần deploy gần nhất.

- [x] **14.1** Lưu dấu kiểm tra nội dung của từng file đã gửi thành công theo dự án, máy chủ, cổng, thư mục đích và môi trường. Dùng nội dung thực gửi, kể cả file được biến đổi khi deploy. Đồng bộ lại mốc sau rollback thành công.
- [x] **14.2** Chỉ kiểm tra các file trong lần deploy này. So sánh bản local sắp gửi, bản hiện có trên host và bản đã gửi gần nhất. Tận dụng file remote đã tải ở bước sao lưu trước khi ghi đè để tránh tải hai lần.
- [x] **14.3** Hiện danh sách cần xử lý ngay trong màn hình xác nhận. Cho xem khác biệt theo dòng với file văn bản, che thông tin nhạy cảm. Cho bỏ qua từng file hoặc xác nhận ghi đè riêng. Không hiển thị nội dung thô của `.env`.
- [x] **14.4** Kiểm tra lại trước khi ghi nếu nội dung thay đổi sau lúc xem trước. Áp dụng cùng quy tắc cho upload từng file và ZIP. Loại file đã bỏ qua khỏi gói gửi và giữ nguyên mốc của file đó.

| Kết quả đối chiếu | Xử lý mặc định |
|---|---|
| Bản sắp gửi giống hệt host | Bỏ qua |
| Host vẫn giống lần deploy trước, local đã sửa | Cho gửi |
| Host đã sửa hoặc đã xóa file từng tồn tại | Giữ nguyên host, yêu cầu người dùng chọn |
| File đã có trên host nhưng chưa có mốc so sánh | Ghi rõ chưa có mốc, yêu cầu xác nhận |
| Không đọc được file hoặc không xác định được trạng thái | Chặn ghi file đó và báo lý do |
| File mới, xác nhận chưa tồn tại trên host và chưa có mốc | Cho gửi |

**Nghiệm thu trên staging** — Sửa một file trên host nhưng giữ nguyên số byte, sửa file khác ở local rồi deploy cả hai. App phải phát hiện đúng file xung đột, gửi được file còn lại và tiếp tục cảnh báo ở lần sau nếu chưa xử lý. Lặp lại với ZIP và thử đổi môi trường để xác nhận không dùng nhầm mốc.

## Phase 15 · Khởi chạy dự án đúng môi trường PHP

**Tình huống** — Chuyển từ dự án đang dùng PHP 8.3 sang dự án cũ cần PHP 8.1. Website dùng đúng phiên bản nhưng Composer trong terminal chạy bằng PHP khác, hoặc một extension bắt buộc chưa được bật.

- [x] **15.1 · Nhận diện yêu cầu.** Đọc yêu cầu PHP và extension từ `composer.json` và các gói đã khóa trong `composer.lock`. Đối chiếu với PHP gán cho site, PHP CLI trong terminal và cấu hình thực tế của từng bản PHP đã cài. Dùng Composer để kiểm tra điều kiện phiên bản. Nếu thiếu thông tin, ghi rõ phần chưa xác định.
- [x] **15.2 · Chỉ ra cách xử lý.** Hiện gói gây lỗi, phiên bản yêu cầu và các bản PHP cục bộ phù hợp. Cho đổi PHP riêng của site. Nếu cần sửa `php.ini` dùng chung, liệt kê dự án bị ảnh hưởng và chờ xác nhận. Không tự chạy `composer update` hoặc đổi PHP toàn máy.
- [x] **15.3 · Bắt đầu làm việc.** Cho chọn một lần các thao tác cần mở cùng dự án như editor, terminal và URL local. Khi bấm nút, bật các dịch vụ cần thiết đang tắt, đợi chúng sẵn sàng rồi mở các mục đã chọn. Terminal và Composer phải dùng PHP của site.
- [x] **15.4 · Thử lại bước lỗi.** Nếu dịch vụ không khởi động được hoặc thiếu extension, hiện nguyên nhân và nút xử lý tương ứng. Sau khi sửa, tiếp tục từ bước lỗi, không mở trùng editor hay terminal.

**Nghiệm thu** — Chạy hai dự án yêu cầu hai bản PHP khác nhau. Kiểm tra phiên bản PHP qua web và CLI của từng dự án, chạy Composer kiểm tra yêu cầu nền tảng. Thử thiếu một extension và cổng Apache đang bận. Sau khi xử lý, dự án còn lại vẫn dùng đúng phiên bản ban đầu.

## Phase 16 · Từ lỗi PHP mở đúng file và dòng code

**Tình huống** — Một thao tác trong trang quản trị gây lỗi 500. Log Apache có lỗi của nhiều website, còn stack trace dài dẫn qua nhiều file thư viện. Cần tìm nhanh dòng code của dự án vừa gây lỗi.

- [x] **16.1 · Chỉ xem lỗi vừa phát sinh.** Trong tab Logs, thêm nút “Theo dõi từ bây giờ”. Ghi nhớ vị trí đọc, gom các dòng thuộc cùng một lỗi PHP và tiếp tục khi file log bị thay mới. Không xóa lịch sử log.
- [x] **16.2 · Lọc đúng dự án.** Đối chiếu đường dẫn nguồn hoặc log riêng của site. Tách các lỗi chưa xác định được dự án. Gom lỗi lặp theo loại, thông báo và vị trí, hiện số lần cùng thời điểm gần nhất.
- [x] **16.3 · Mở dòng gây lỗi.** Hiện thông báo và dòng đầu tiên thuộc mã dự án bên ngoài thư viện. Cho mở toàn bộ stack trace. Chỉ dẫn về Blade gốc khi có đủ dữ liệu ánh xạ, nếu không thì ghi rõ file biên dịch và dòng thực tế.
- [x] **16.4 · Kết nối editor.** Bấm vào vị trí để mở đúng file và dòng trong editor đã cấu hình. Chỉ mở file đã xác minh thuộc dự án. Nếu editor không hỗ trợ nhảy dòng, cho sao chép đường dẫn kèm số dòng.

**Nghiệm thu** — Tạo lỗi ở hai site dùng chung Apache, lặp lại lỗi của site A ba lần. Màn hình site A phải hiện một nhóm có ba lần xảy ra và mở đúng dòng trong editor. Thử thêm đường dẫn có dấu, khoảng trắng, file đã xóa và lỗi chỉ có stack trace trong thư viện.

## Điều kiện hoàn thành

Bổ sung kiểm thử tự động cho từng phase, chạy `npm test` và thử luồng thực tế trên Electron. Phase 14 cần kiểm tra cả FTP, FTPS và SFTP trên staging. Phase 15 và 16 dùng hai dự án local có cấu hình PHP khác nhau.
