# SnekBox 2.0 · Kế hoạch thiết kế lại giao diện sáng và tối

**Trạng thái · 28/12/2026** — Đã tinh chỉnh màu và thành phần dùng chung cho hai theme, bố cục Dashboard/Dự án/Cài đặt, trạng thái `hidden`, đồng bộ theme và responsive. Web preview đã qua kiểm tra 13 màn ở cả hai theme, 15 kích thước cửa sổ và kiểm tra tương phản chữ tự động. Xem [kết quả triển khai và giới hạn kiểm thử](UI-REDESIGN-RESULTS.md). Chưa nghiệm thu ứng dụng Windows/WebView2 hoặc toàn bộ tình huống tác vụ thật trong P2/P3.

**Ưu tiên đầu tiên là đọc được trước khi bấm.** Người dùng phải nhận ra trang đang mở, dịch vụ nào đang chạy, nút nào sẽ dừng dịch vụ và giá trị nào đang được chọn. Sửa các cặp màu dùng chung trước khi thay đổi bố cục. Giữ nền xanh đen, chữ sáng và sắc tím của chế độ tối làm chuẩn đối chiếu.

## 1. Kết quả khảo sát

Đã mở 13 mục điều hướng ở cả hai chế độ trong Chrome tại 1280 × 820, đúng kích thước cửa sổ mặc định. Đã xem thêm chi tiết dự án, bước đầu của Tạo nhanh, trợ lý AI, thông báo lỗi mẫu và Dashboard sáng ở 390 × 844. Đây là dữ liệu mô phỏng. Chưa kiểm tra ứng dụng Windows, mọi tab con hoặc trạng thái phát sinh từ tác vụ thật.

### Những vị trí cần sửa trước

Các tỷ lệ dưới đây tính từ màu CSS trình duyệt áp dụng, có ghép lớp nền bán trong suốt và làm tròn đến hai chữ số. Với tiêu đề, khoảng giá trị tính theo hai đầu dải màu chữ. Không lấy màu chữ trong suốt của hiệu ứng cắt nền làm kết quả đo.

| Vị trí ở chế độ sáng | Chữ trên nền | Tương phản xấp xỉ | Hậu quả |
|---|---|---:|---|
| Tiêu đề chung của 13 trang | `#FFFFFF → #CBD5E1` trên `#F4F6FA` | 1,08–1,37:1 | Gần như mất tên trang |
| Trạng thái trên thanh trên cùng | `#475569` trên `#1D222C` | 2,10:1 | Khó biết dịch vụ nào đang chạy |
| Tìm nhanh | `#475569` trên `#242932` | 1,93:1 | Khó nhận ra điểm vào tìm kiếm |
| Dừng tất cả | `#0F172A` trên `#242933` | 1,22:1 | Khó phân biệt thao tác ảnh hưởng cả hệ thống |
| Làm việc, ô chọn Theme, bộ lọc PHP | `#0F172A` trên `#252A34` | 1,24:1 | Không đọc rõ nhãn và giá trị đã chọn |
| Số lượng dự án | `#CBD5E1` trên `#FFFFFF` | 1,48:1 | Số đếm trông như bị vô hiệu hóa |
| Nhãn Chạy trên thẻ dịch vụ | `#16A34A` trên `#E3F4E9` | 2,89:1 | Chữ xanh chìm vào nền xanh nhạt |
| Thông báo lỗi mẫu | `#FECACA` trên `#F2E1E5` | 1,15:1 | Có thể bỏ sót lỗi sau thao tác |
| Tạo nhanh, nội dung `.env` | `#475569` trên `#0A0D13` | 2,57:1 | Khó đối chiếu cấu hình trước khi tạo |
| Tiêu đề Trợ lý AI | `#0F172A` trên `#111724` | 1,00:1 | Chữ gần như cùng độ sáng với nền |

**Những gì nên giữ** — Tên dự án trên thẻ trắng đang đạt khoảng 17,85:1. Cùng vị trí ở chế độ tối đạt 16,36:1. Nút “Làm việc” trên thẻ tối đạt khoảng 16,96:1. Giữ những cặp này. Riêng đường dẫn `www/` trong Tạo nhanh dùng màu nền tím trong suốt làm màu chữ nên bị mờ ở cả hai chế độ.

### Nguyên nhân trong mã nguồn

| Điểm kiểm tra | Phát hiện | Cách xử lý |
|---|---|---|
| [Biến màu](../snekbox/apps/desktop/ui/style.css#L38) và [bản ghi đè sáng](../snekbox/apps/desktop/ui/style.css#L2384) | Một số thẻ đổi được nền, các thành phần con vẫn dùng giá trị màu trực tiếp. | Gán màu theo vai trò ngay trong từng thành phần. Gom giá trị sáng và tối về đầu stylesheet. |
| [Thanh trên cùng](../snekbox/apps/desktop/ui/style.css#L375), [tiêu đề, nút và ô nhập](../snekbox/apps/desktop/ui/style.css#L555) | Nền tối cố định kết hợp chữ đổi theo theme. Tiêu đề luôn dùng dải trắng và chữ trong suốt. | Chuyển nền và chữ cùng nhau. Dùng màu chữ đặc cho tiêu đề sáng, giữ hiệu ứng tối nếu vẫn rõ. |
| [Thông báo](../snekbox/apps/desktop/ui/style.css#L482), [trạng thái](../snekbox/apps/desktop/ui/style.css#L1109), [Tạo nhanh](../snekbox/apps/desktop/ui/style.css#L1672) | Màu chấm trạng thái, nền nhạt và chữ bị dùng lẫn mục đích. | Tách màu chữ, nền và biểu tượng theo từng trạng thái. Không dùng `--accent-soft` cho chữ. |
| [Hộp thoại](../snekbox/apps/desktop/ui/style.css#L1467), [trợ lý](../snekbox/apps/desktop/ui/style.css#L2080), [Terminal](../snekbox/apps/desktop/ui/style.css#L5047) | Một số lớp phủ và vùng mã có nền đen riêng nhưng lại kế thừa chữ của theme sáng. | Hộp thoại theo theme. Chỉ vùng hiển thị mã dùng bộ màu riêng có đủ nền, chữ, dấu nhắc và vùng chọn. |
| [Thiết lập theme](../snekbox/apps/desktop/ui/components/store.js#L154), [nút đổi nhanh](../snekbox/apps/desktop/ui/app.js#L223), [Cài đặt](../snekbox/apps/desktop/ui/modules/settings.js#L78) | Chế độ hệ thống được đọc khi áp dụng theme. Nút đổi nhanh và ô chọn trong trang Cài đặt có đường cập nhật riêng. | Đồng bộ lựa chọn đã lưu, màu thực tế và giá trị trên form. Nghe thay đổi của hệ điều hành khi chọn “Theo hệ thống”. |

### Lỗi bố cục và trạng thái đi kèm

- **Dự án** hiển thị vừa đủ bốn dòng mẫu nhưng vẫn báo “Không có dự án phù hợp” và “Đã chọn 0 dự án”. Kiểm tra [logic lọc](../snekbox/apps/desktop/ui/modules/projects.js#L103) cùng `.bk-empty` và `.bulk-bar` đang đặt `display: flex`.
- **Tạo nhanh** đang ở bước 1 nhưng vẫn hiện các bước sau. Dashboard hiện cả “Dọn” và “Xóa” trong tab Cảnh báo. Đối chiếu [logic chuyển bước](../snekbox/apps/desktop/ui/modules/scaffold.js#L21) và [logic đổi tab](../snekbox/apps/desktop/ui/modules/dashboard.js#L47) với CSS của `.scaffold-section` và `.button`. Bảo đảm thuộc tính `hidden` có hiệu lực trên các thành phần này, kể cả khi đổi breakpoint.
- **Trên điện thoại**, menu chiếm khoảng 294 px đầu màn hình 390 × 844. Nhãn preview che một phần thương hiệu, nút trợ lý đè lên vùng chỉ số và [nhóm nút phía phải](../snekbox/apps/desktop/ui/media.css#L100) bị ẩn cùng nút đổi theme.

## 2. Hướng thiết kế đề xuất

SnekBox là công cụ làm việc hằng ngày. Ưu tiên nhìn nhanh trạng thái hệ thống và quay lại dự án gần nhất. Giữ vị trí các nhóm chức năng quen thuộc, giảm bóng đổ và hạn chế dùng màu nhấn cho các nút phụ. Dùng cùng bố cục ở cả hai chế độ để khi chuyển theme người dùng vẫn nhìn đúng vị trí vừa thao tác.

### Bảng màu làm cơ sở triển khai

Các cặp đề xuất dưới đây dùng màu đặc, theo thứ tự **chữ / nền**. Tỷ lệ là tính toán cho cặp màu đó, cần đo lại trên giao diện sau khi tích hợp.

| Vai trò | Sáng | Tỷ lệ | Tối | Tỷ lệ |
|---|---|---:|---|---:|
| Tiêu đề trên nền trang | `#0F172A / #F4F6FA` | 16,50:1 | `#F1F5F9 / #090B10` | 17,97:1 |
| Nội dung thẻ, giá trị ô nhập | `#0F172A / #FFFFFF` | 17,85:1 | `#F1F5F9 / #121722` | 16,36:1 |
| Chữ phụ trên thẻ | `#475569 / #FFFFFF` | 7,58:1 | `#94A3B8 / #121722` | 6,99:1 |
| Nút phụ, vùng tìm kiếm | `#0F172A / #F8FAFC` | 17,06:1 | `#F1F5F9 / #0E131E` | 16,96:1 |
| Nút chính | `#FFFFFF / #6D28D9` | 7,10:1 | `#120B28 / #B6A6FF → #8B74F9` | 5,40–8,95:1 |
| Đang chạy, thành công | `#166534 / #ECFDF3` | 6,76:1 | `#22C55E / #142F2A` | 6,27:1 |
| Cảnh báo | `#92400E / #FFF7E6` | 6,65:1 | `#FBBF24 / #332714` | 8,73:1 |
| Lỗi, hành động nguy hiểm | `#B91C1C / #FEF2F2` | 5,91:1 | `#FCA5A5 / #361C26` | 8,19:1 |
| Thông tin | `#1D4ED8 / #EFF6FF` | 6,16:1 | `#93C5FD / #162840` | 8,25:1 |

- Giữ các biến nền và chữ hiện có. Bổ sung các cặp như `--control-bg` / `--control-text`, `--primary-bg` / `--on-primary` và `--success-bg` / `--success-text`. Tách màu nhãn khỏi màu chấm và thanh tiến độ.
- Dùng viền trang trí nhẹ. Khi viền là dấu hiệu chính để nhận ra ô nhập, thử `#64748B` trên nền trắng và nền thẻ tối. Vòng focus dùng tím `#6D28D9` ở sáng và `#A78BFA` ở tối, có khoảng hở để không hòa với nút tím.
- Giữ Terminal, đầu ra nhật ký, diff và nội dung `.env` trong vùng đọc mã tối ở cả hai chế độ. Dùng `#CBD5E1` trên `#06090F` cho nội dung, dấu nhắc tím sáng. Thanh công cụ, tiêu đề, nút sao chép và nhãn bên ngoài theo theme. Đây là lựa chọn thiết kế đề xuất để đối chiếu khi duyệt mẫu.

### Chữ, khoảng cách và thao tác

| Thành phần | Quy tắc đề xuất |
|---|---|
| Chữ giao diện | Dùng `--font-ui` hiện có, kiểm tra dấu tiếng Việt với Segoe UI trên Windows. Tiêu đề trang 24–30 px, tiêu đề khối 16–18 px, chữ chính 14–16 px, nhãn phụ 12–14 px. Dùng `clamp()` và chiều cao dòng 1,4–1,55. |
| Dữ liệu kỹ thuật | Dùng `--font-code` cho cổng, đường dẫn, SQL và lệnh. Số liệu dùng chữ số có chiều rộng bằng nhau để tránh nhảy cột khi cập nhật. Tên miền dài vẫn có cách xem và sao chép đầy đủ. |
| Khoảng cách | Dùng các mức 4, 8, 12, 16, 24, 32 px. Phân biệt khoảng cách giữa nhãn và giá trị với khoảng cách giữa hai khối. Chế độ gọn giảm padding, giữ cỡ chữ chính. |
| Bề mặt | Bo góc 8–10 px cho điều khiển, 12–14 px cho thẻ. Ở chế độ sáng thay bóng đen nặng trên `.panel` bằng viền mảnh. Dành bóng rõ hơn cho menu nổi và hộp thoại. |
| Nút và biểu tượng | Một hành động chính trên mỗi vùng tác vụ. Nút phụ trung tính, thao tác nguy hiểm có động từ rõ. Dùng một bộ SVG cùng nét, màu theo `currentColor`, tên truy cập cho nút chỉ có biểu tượng. Đưa nút AI về màu thương hiệu để tránh nhầm với cảnh báo. |
| Phản hồi | Có trạng thái mặc định, rê chuột, nhấn, focus bàn phím, đã chọn, đang xử lý, vô hiệu và lỗi. Luôn thêm chữ hoặc biểu tượng bên cạnh màu. Chừa khoảng trống cho thông báo dài. |

## 3. Bố cục và thứ tự thiết kế từng màn hình

### Ba màn hình duyệt trước

**Dashboard** — Thanh trên cùng hiển thị trạng thái hệ thống, tìm nhanh và đổi theme. Dòng tiêu đề có “Tạo dự án” làm nút chính. Đưa “Dừng tất cả” cạnh dải dịch vụ và tách khỏi nút tạo. Giữ CPU, RAM, ổ đĩa và dự án trên một hàng khi đủ chỗ. Phía dưới ưu tiên danh sách dự án gần đây, bên phải là cảnh báo, tác vụ và hoạt động. Thu gọn các lối tắt trùng với sidebar. Khi không có cảnh báo, chỉ hiện một dòng “Ổn định” cùng thời điểm kiểm tra nếu có dữ liệu.

**Dự án** — Đặt tên miền và trạng thái ở cột đầu, kế đến là PHP, database, HTTPS và thao tác. Tìm kiếm và bộ lọc nằm cùng hàng khi đủ chỗ. Giữ “Làm việc” và “Mở website” dễ thấy, gom thao tác ít dùng vào menu. Thanh thao tác hàng loạt chỉ hiện sau khi chọn ít nhất một dòng. Phân biệt danh sách rỗng với bộ lọc không khớp, trường hợp thứ hai có nút xóa bộ lọc.

**Cài đặt** — Đưa lựa chọn Sáng, Tối và Theo hệ thống lên đầu tab Chung. Xem trước ngay khi chọn, giữ cơ chế lưu hiện có và cho phép hoàn nguyên khi hủy. Đặt nhãn phía trên giá trị, mô tả ngắn gần công tắc. Ô chọn, danh sách xổ xuống, đường dẫn và chỉ báo focus đều phải rõ ở hai theme. Kiểm tra việc đổi nhanh khi form đang mở để không ghi đè lựa chọn mới bằng giá trị cũ.

### Phạm vi còn lại

| Màn hình | Thay đổi ưu tiên | Tình huống cần duyệt |
|---|---|---|
| Dịch vụ | Căn thẳng tên, cổng, trạng thái và thao tác. Phân biệt Chạy, Dừng, Khởi động lại và Cài đặt. | Đang chạy, đã dừng, chưa cài, xung đột cổng và danh sách PHP Extensions |
| Chi tiết dự án và Tạo nhanh | Đặt tên dự án cùng đường dẫn và nút sao chép. Chỉ hiện một bước của wizard, giữ phần xem trước bên cạnh khi đủ chỗ. | Đường dẫn dài, chuyển qua lại bốn bước, thiếu liên kết DB, tệp cấu hình nhiều dòng |
| Database | Tách danh sách, vùng nhập SQL và kết quả. Nhấn mạnh database đích khi phục hồi hoặc xóa. | Không kết nối, không có kết quả, bảng rộng, lỗi truy vấn và hộp xác nhận |
| Terminal, Git, Nhật ký | Giữ vùng mã dễ đọc, đồng bộ nền của bộ lọc và thanh tab. Diff dùng cả dấu cộng/trừ và màu. | Dòng dài, nhiều tab, nhánh dài, lỗi, vùng chọn văn bản và sao chép |
| Deploy và Backup | Nhóm nguồn, đích, bản xem trước và lịch sử. Đặt tiến độ, lỗi và hành động tiếp theo cạnh tác vụ. | Chưa kích hoạt, có quyền, chưa có bản sao, xung đột, đang chạy và thất bại |
| NASANI Tools và Đa ngôn ngữ | Tách bước chọn dữ liệu, kiểm tra và kết quả. Hiển thị tên bảng, ngôn ngữ và phần thay đổi rõ ràng. | Không có dữ liệu, nhiều cảnh báo, chuỗi tiếng Việt dài và đối chiếu trước/sau |
| Công cụ và Trợ lý AI | Dùng chung kiểu thẻ, nút và hộp nhập. Cửa sổ AI theo theme, có thể đóng bằng bàn phím. | Chưa cấu hình, câu trả lời dài, lỗi và vị trí nút nổi khi cuộn |
| Thành phần dùng chung | Rà tìm nhanh Ctrl+K, menu ngữ cảnh, tooltip, danh sách xổ xuống, thông báo tạm, hộp thoại và Lưu trữ v2. | Mở trên nền sáng/tối, đổi theme khi đang mở, focus quay về nút gọi khi đóng |

### Cửa sổ nhỏ và web preview

- Lấy 1280 × 820 làm kích thước thiết kế chính, 960 × 640 làm mốc nhỏ nhất của ứng dụng theo [cấu hình Tauri](../snekbox/apps/desktop/src-tauri/tauri.conf.json#L14). Kiểm tra thêm 1440 × 900 và mức thu phóng 125%, 150%.
- Tại 1199 px giảm khoảng trống ngoài và cho bộ lọc xuống dòng. Tại 991 px thu gọn điều hướng, chia nhóm số liệu thành hai cột và xếp các khối chính theo chiều dọc khi cần. Đối chiếu các mốc 1120 và 960 px hiện có trước khi gộp quy tắc.
- Tại 768 px cho phép cuộn trong vùng bảng, giữ tên và thao tác chính. Cột phụ bị ẩn phải đọc được trong chi tiết. Tại 575 px dùng menu đóng/mở, giữ tìm kiếm và đổi theme trên thanh gọn. Kiểm tra cả hai phía của mốc 640 px hiện tại.
- Ở 390 × 844, nhãn preview nằm trong luồng trang và không che logo. Nút AI không che hàng cuối, vùng nhập hay nút xác nhận. Chỉ bảng và vùng mã cần thiết mới được cuộn ngang.

## 4. Kế hoạch thi công

| Đợt | Công việc | Đầu ra và điều kiện chuyển đợt |
|---|---|---|
| P0.1 · Đọc rõ | Chụp mốc so sánh hai theme. Chuẩn hóa màu tiêu đề, thanh trên, nút, ô nhập, số đếm, trạng thái, thông báo và vùng mã. | Đo lại từng lỗi ở mục 1. Các cặp chữ thường đạt ít nhất 4,5:1 và giữ độ rõ của bản tối. |
| P0.2 · Đúng trạng thái | Xử lý xung đột giữa `hidden` và CSS bố cục. Đồng bộ theme hệ thống, nút đổi nhanh và form. | Không hiện đồng thời trạng thái rỗng và dữ liệu, không hiện nút của bước khác. Đổi theme không làm mất nội dung đang nhập. |
| P1 · Duyệt mẫu | Áp dụng phân cấp chữ, khoảng cách, biểu tượng, nút và bố cục mới cho Dashboard, Dự án, Cài đặt. | So sánh ba cặp ảnh sáng/tối ở 1280 × 820, kiểm tra cửa sổ 960 × 640 và preview điện thoại. Duyệt hướng thiết kế trước khi nhân rộng. |
| P2 · Hoàn thiện | Áp dụng thành phần chung cho các màn hình còn lại theo bảng mục 3. Ưu tiên Dịch vụ, Tạo nhanh và Database. | Mỗi nhóm có bản sáng/tối, trạng thái có dữ liệu, trống, lỗi và đang xử lý khi áp dụng. |
| P3 · Nghiệm thu | Kiểm tra bàn phím, độ tương phản, cửa sổ nhỏ, chế độ gọn và lưu lựa chọn. Cập nhật bản preview riêng tư sau khi thực hiện. | Bàn giao ảnh so sánh, bảng tỷ lệ sau sửa và danh sách những gì còn cần thử trên Windows. |

### Vị trí thay đổi trong dự án

Các đường dẫn dưới đây tính từ `snekbox/apps/desktop/ui/`.

- [style.css](../snekbox/apps/desktop/ui/style.css) chứa bảng màu và kiểu desktop. Tái sử dụng class có sẵn, gắn class cho từng phần tử mới, tránh selector thẻ trần. Không đặt kích thước cố định cho khối nội dung.
- [media.css](../snekbox/apps/desktop/ui/media.css) tập trung quy tắc responsive. Khi xử lý Lưu trữ v2, đưa breakpoint còn nằm trong [v2-storage-migration.css](../snekbox/apps/desktop/ui/bridge/v2-storage-migration.css#L185) về đây và kiểm tra thứ tự nạp stylesheet.
- [index.html](../snekbox/apps/desktop/ui/index.html) và [các module](../snekbox/apps/desktop/ui/modules/) cùng tạo giao diện. Rà cả thành phần sinh bằng JavaScript, giữ liên kết sự kiện, ID, thuộc tính dữ liệu và nhãn trợ năng khi đổi bố cục.
- [store.js](../snekbox/apps/desktop/ui/components/store.js), [app.js](../snekbox/apps/desktop/ui/app.js) và [settings.js](../snekbox/apps/desktop/ui/modules/settings.js) đồng bộ theme. Giữ riêng lựa chọn `system` với giá trị sáng hoặc tối đang hiển thị.
- [preview-api.js](../snekbox/apps/desktop/ui/bridge/preview-api.js) chỉ cần bổ sung tình huống mẫu nếu thiếu khi kiểm thử. Dùng [quy trình preview](UI-PREVIEW.md) để duyệt mà không cần cài Rust trên máy người dùng.

## 5. Tiêu chí nghiệm thu

Áp dụng [WCAG 2.2 về độ tương phản chữ](https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html) và [độ tương phản thành phần giao diện](https://www.w3.org/WAI/WCAG22/Understanding/non-text-contrast.html) cho các mục tương ứng.

- [ ] Chữ thường, nhãn nút, giá trị, placeholder và thông báo đạt ít nhất 4,5:1. Chữ lớn đạt ít nhất 3:1. Mục tiêu nội bộ cho nội dung chính là 7:1 trở lên. So sánh trên tỷ lệ chưa làm tròn.
- [ ] Dấu hiệu cần để nhận ra điều khiển, trạng thái và biểu tượng quan trọng đạt 3:1 với màu liền kề. Chọn vòng focus đạt cùng mức. Phân biệt thành phần bị vô hiệu với thành phần chưa chọn.
- [ ] Đo trên nền cuối cùng sau khi ghép các lớp trong suốt. Kiểm tra điểm kém tương phản nhất của dải màu, chữ gợi ý, trạng thái rê chuột, focus, đã chọn và lỗi. Các nút vô hiệu được đánh giá riêng về khả năng đọc.
- [ ] Đi qua 13 mục menu, chi tiết dự án, bốn bước Tạo nhanh, Ctrl+K, menu nổi và AI ở cả hai theme. Dùng Tab, Shift+Tab, Enter và Escape để xác nhận điều hướng, đóng và khôi phục focus.
- [ ] Trong Dự án, thử có dữ liệu, tìm không khớp, xóa bộ lọc, chọn một dòng và bỏ chọn. Trên Dashboard, đổi ba tab và xác nhận chỉ hành động tương ứng xuất hiện.
- [ ] Thử Sáng → Tối → Theo hệ thống, thay đổi theme hệ điều hành, tải lại và mở lại Cài đặt. Thử cả chế độ gọn và sidebar thu nhỏ. Không mất giá trị form hoặc tự nhảy trang.
- [ ] Kiểm tra các kích thước ở mục 3 với tên dự án dài và tiếng Việt có dấu. Không để lớp nổi che nút, không cuộn ngang toàn trang.
- [ ] Ghi riêng kết quả web preview và ứng dụng Windows. Khi có bản build, đối chiếu trong WebView2 phần chọn dữ liệu, hiển thị font, focus, thanh cuộn và lưu cấu hình thật.
