# SnekBox 2.1.5 · Kế hoạch nâng cấp chức năng hiện có

**Khảo sát ngày 30/12/2026 · Đã duyệt đợt A1–A5**

Đợt A được triển khai trên `main`. Workflow **Build and test SnekBox** chạy thủ công trên GitHub Actions khi cần build Desktop và CLI. Khi phục hồi, hồ sơ `backups/restores/<id>/restore.json` ghi các bước, bản sao SQL và danh sách tệp để đối chiếu. Các liên kết thư mục trong gói được liệt kê để xử lý thủ công. Đa ngôn ngữ dùng máy chủ DB của workspace, theo phương án A5.

## 1. Nên nâng cấp gì trước?

**Đề xuất duyệt đợt A trước.** Hai việc có thể bắt đầu độc lập là giữ đúng bộ lọc khi Deploy và dừng ghi DB khi sao lưu thất bại. Người dùng có thể chọn đúng trên giao diện nhưng ứng dụng vẫn xử lý khác với lựa chọn đó. Nên sửa các luồng này trước khi thêm tiện ích.

| Mã | Thay đổi người dùng sẽ thấy | Ưu tiên | Ngày công |
|---|---|---|---:|
| A1 | “Xem trước” và “Deploy ngay” cùng phạm vi tệp | Cao | 0,5–1 |
| A2 | Import, đổi domain và nạp SQL mẫu dừng khi không sao lưu được | Cao | 1–2 |
| A3 | Chọn đúng DB khi kéo thả, nhân bản và đổi domain | Cao | 1–2 |
| A4 | Biết chính xác mã nguồn và DB nào sẽ được phục hồi, có đường lui nếu lỗi | Cao | 2–3 |
| A5 | Đa ngôn ngữ dùng đúng kết nối và báo riêng kết quả DB, cấu hình | Cao | 1–2 |
| B1 | Dọn ảnh NASANICORE có thể hoàn tác | Tiếp theo | 2–3 |
| B2 | Tạo dự án xong có thể chạy lại riêng bước lỗi | Tiếp theo | 1–2 |
| B3 | Biết dịch vụ và dự án nào thành công khi chạy hàng loạt | Tiếp theo | 1–2 |
| B4 | Chọn tệp khi commit, bảo toàn phần đã stage | Tiếp theo | 1–2 |
| B5 | Terminal nhớ lệnh theo dự án, có chế độ riêng tư | Tiếp theo | 1–2 |
| B6 | Xem kết quả sao lưu theo lịch và quét hàng loạt ngay trên Dashboard | Tiếp theo | 1–2 |
| C1–C4 | Bốn ý tưởng tiết kiệm thao tác hằng ngày ở mục 5 | Tùy chọn | Ước lượng sau khi chọn |

**Ước lượng cho một người** gồm phát triển và kiểm thử từng mục. Đợt A khoảng **5,5–10 ngày công**, đợt B khoảng **7–13 ngày công**. Dự trù thêm 1 ngày kiểm thử liên luồng cho mỗi đợt được duyệt. Đây là dự toán kỹ thuật, chưa có số liệu tần suất sử dụng hay cam kết ngày phát hành. Có thể duyệt riêng từng mã theo phụ thuộc ở mục 6.

## 2. Căn cứ và giới hạn khảo sát

- Đã đọc mã Desktop, cầu nối JavaScript với Tauri, các thư viện Rust liên quan và bộ kiểm thử trong thư mục làm việc tại commit `f8d918d`, gồm cả thay đổi cục bộ đang có. Phiên bản lấy theo `package.json` và `tauri.conf.json`. Chưa xác nhận bản cài trên máy trùng với mã này.
- Đã chạy `npm test` tại gốc repo, **22/22 bài kiểm thử đạt**. Các bài hiện tại tập trung vào giao diện, chu kỳ cập nhật dữ liệu, nhóm DB và hàm hỗ trợ Dashboard. Hai tình huống dưới đây được thử riêng bằng Node, chạy trình xử lý sự kiện thật với giao diện và API giả lập trong bộ nhớ.
- Các nhận định khác dựa trên đối chiếu mã. Chưa chạy bộ kiểm thử Rust, ứng dụng Tauri, dịch vụ Windows, SQL, phục hồi ZIP hay kết nối hosting thật. Cần xác minh trên môi trường thử sau phê duyệt. Chưa có căn cứ kết luận đã mất dữ liệu.
- Phạm vi là SnekBox Desktop trên Windows và phần Rust dùng chung. Giữ giới hạn VIP và chỉ ghi tệp lên Demo. Phần chọn gốc nguồn, gốc đích và xem trước đường dẫn thuộc kế hoạch Tạo nhanh dự án riêng. B2 tập trung vào các bước sau khi tạo.

| Đã thử riêng | Cách tái hiện | Kết quả quan sát |
|---|---|---|
| A1 · Deploy | Chọn “Giao diện”, loại `*.zip`, lần lượt bấm “Xem trước” và “Deploy ngay”. Lặp lại với “DB”. | Lần đầu API đối chiếu nhận đúng chế độ và bộ lọc. Lần sau trường `options` chứa cấu hình DB, thiếu cả `quickMode` và `excludePatterns`. Dừng tại bước nhận tham số. |
| A3 · Đổi domain | Xem trước với `db_a` và `first.test`, sau đó đổi thành `db_b` và `second.test`, bấm “Thay thế”. | Nút vẫn bật. Hộp xác nhận dùng `db_a` và `first.test`. Dừng trước khi xác nhận ghi. |

Các đường dẫn mã bên dưới tính từ `snekbox/`. `ui/` chỉ `apps/desktop/ui/`, `ipc/` chỉ `apps/desktop/src-tauri/src/ipc/`.

## 3. Đợt A · Giữ đúng lựa chọn và bảo vệ dữ liệu

### A1. Dùng cùng bộ lọc cho hai nút Deploy

**Căn cứ.** Trong `ui/modules/deploy.js` dòng 456, 789 và 857, hàm mở hộp xác nhận nhận tùy chọn ở đối số thứ ba. “Deploy ngay” truyền cấu hình DB vào vị trí đó. Trong `crates/snekbox-deploy/src/deploy.rs`, thiếu chế độ sẽ dùng `full`. Vì vậy danh sách có thể rộng hơn dự kiến ngay cả khi người dùng chọn DB. Vẫn còn bước xác nhận trước khi ghi.

- [ ] Dùng một cấu trúc tham số có tên cho cả hai nút. Chỉ truyền các tùy chọn lọc tệp vào `deployInspectConflicts`. Tách dữ liệu đăng nhập DB khỏi yêu cầu đối chiếu tệp.
- [ ] Hiện chế độ, thư mục đích, số tệp và bộ lọc đang áp dụng tại hộp xác nhận. Chọn DB thì dẫn đến “Xuất SQL” và khóa gửi tệp. Khi thiếu chế độ ở luồng ghi, yêu cầu chọn lại.
- [ ] Giữ kiểm tra xung đột, thời hạn của `previewId`, sao lưu trước ghi đè, đối chiếu lại host và khôi phục tệp đang có. Đổi lựa chọn phải tạo lại danh sách.

**Nghiệm thu.** Với cùng dữ liệu và mốc so sánh, hai nút trả cùng tập đường dẫn cho cả năm chế độ Đổi, Toàn bộ, Giao diện, Upload và DB. Thử thêm bật/tắt vendor, bỏ cache và loại `*.zip`. DB có 0 tệp gửi. Không cho ghi khi quét chưa đủ hoặc môi trường ngoài Demo.

### A2. Đã yêu cầu sao lưu thì phải có bản sao trước khi ghi

**Căn cứ.** `ipc/database.rs` trong `restore_database_file` và `replace_domain_execute` chỉ lưu đường dẫn khi backup thành công rồi tiếp tục xử lý cả khi backup lỗi. `ui/modules/nasani.js` gửi `backupFirst: true` khi nạp seed nhưng `ipc/nasani.rs::nasani_seed_run` gọi nhập SQL trực tiếp. Luồng sửa bản ghi NASANICORE đã có cách dừng khi sao lưu lỗi, có thể tham khảo.

1. Kiểm tra kết nối và DB đích. Phân biệt DB không tồn tại với lỗi truy vấn. Hiện tên DB, máy chủ, cổng và tệp SQL hoặc thao tác sắp chạy.
2. Dùng chung bước tạo bản sao trong `crates/snekbox-database/src/client.rs`. Khi cần sao lưu, chỉ cho ghi sau khi xuất thành công, có tệp đọc được và kích thước hợp lệ. Tên tệp không trùng giữa hai lần chạy sát nhau. Khóa thao tác ghi trùng trên cùng kết nối và DB trong ứng dụng.
3. Nếu lỗi, dừng và ghi rõ bước hỏng. Ví dụ “Không tạo được bản sao của shop_dev. Chưa nhập SQL.” Nếu nhập lỗi giữa chừng, ghi “Đã bắt đầu nhập, cần kiểm tra dữ liệu” và cho mở thư mục bản sao.
4. Giữ tùy chọn bỏ sao lưu hiện có ở Import, mặc định bật lại khi mở hộp thoại mới. Đổi domain và nạp seed luôn sao lưu khi thay đổi DB đang có. Lưu cả kết quả lỗi vào lịch sử, chỉ ghi thông tin cần để tra cứu.

**Nghiệm thu.** Giả lập hết dung lượng, thư mục chỉ đọc, mất kết nối và lỗi công cụ xuất. Cả ba luồng phải có 0 lần gọi ghi khi sao lưu bắt buộc thất bại. Với ca thành công, phục hồi thử bản sao vào DB tạm và đối chiếu dữ liệu mẫu trước thay đổi.

### A3. Ràng buộc thao tác với DB đã chọn

| Luồng | Hiện trạng trong mã | Thay đổi và điều kiện đạt |
|---|---|---|
| Thả SQL | Cuối `ui/modules/database.js` lấy `state.databases[0]` nếu có đường dẫn tệp. Hộp xác nhận hiện tên đích đó. | Thả vào vùng chung phải chọn DB. Thả đúng hàng thì điền sẵn và cho đổi. Nếu Desktop không cấp đường dẫn thì mở hộp chọn tệp. Chưa có đích rõ ràng thì khóa Import. |
| Đổi domain | `lastReplacePreview` lưu lựa chọn cũ. `preview_domain_replace` có thể bỏ qua cột truy vấn lỗi và cộng số dòng khớp từng cột. | Đổi DB hoặc một trong hai domain thì xóa kết quả, khóa nút và bỏ phản hồi cũ về muộn. Kiểm tra lại trước khi ghi, yêu cầu duyệt lại nếu phạm vi thay đổi. Báo cột đọc lỗi, chặn khi quét thiếu. Ghi “lượt khớp theo cột” để tránh hiểu là số bản ghi duy nhất. |
| Nhân bản DB | `clone_database` trong `crates/snekbox-database/src/client.rs` có nhánh tạo nếu chưa tồn tại rồi nhập vào đích. Wizard trong `crates/snekbox-projects/src/scaffold.rs` lại tạo DB trước khi gọi clone. | Chức năng “Tên database mới” phải từ chối đích có sẵn. Tách bước tạo đích khỏi bước nhập vào DB vừa do chính tác vụ tạo. Kiểm tra nguồn khác đích ngay từ đầu. Thử cả nhân bản DB, nhân bản dự án và wizard để tránh lỗi tạo hai lần. |

**Nghiệm thu bổ sung.** Hai lượt xem trước trả kết quả ngược thứ tự vẫn giữ đúng lựa chọn mới nhất. DB đích trùng tên và DB nguồn giữ nguyên dữ liệu. Khi chạy thử đổi domain, kiểm tra thêm dữ liệu PHP đã tuần tự hóa, cảnh báo và bỏ qua khi chưa hỗ trợ thay đổi độ dài chuỗi an toàn.

### A4. Phục hồi có xem trước và báo kết quả từng phần

**Căn cứ.** `crates/snekbox-backup/src/backup.rs::restore_backup` đã xác minh ZIP, sau đó chép mã nguồn trước bước DB. Nếu thiếu DB client, nhánh SQL có thể bị bỏ qua. Lỗi tạo bản sao DB và đăng ký site mới cũng có thể không được phản ánh. `ui/modules/backup.js` dùng thông báo thành công chung.

- [ ] Đọc thông tin gói, đối chiếu tệp thực và hiển thị hai dòng riêng cho mã nguồn và DB. Xác định theo nội dung thật vì gói `full` của dự án chưa liên kết DB có thể chỉ có mã nguồn.
- [ ] Trước khi ghi, xác minh đường dẫn tuyệt đối, DB, dung lượng, quyền ghi và kết nối cần thiết. Đích mới trùng thư mục hoặc DB thì yêu cầu đổi tên. Nếu đường dẫn trong bản sao khác site hiện tại, yêu cầu xác nhận rõ đích.
- [ ] Khi ghi đè, lưu bản sao DB theo A2 và bản sao các tệp sắp thay thế, kèm danh sách tệp sẽ tạo mới. Giữ hành vi chép đè, giữ tệp riêng ở đích và không tự xóa tệp ngoài danh sách. Báo riêng các liên kết thư mục không tái tạo được.
- [ ] Hiển thị kết quả giải nén, chép tệp, nhập DB và đăng ký site. Khi lỗi giữa chừng, giữ bản sao và hướng dẫn hoàn tác theo phần. Chỉ thử lại bước phù hợp sau khi đối chiếu trạng thái hiện tại. Không tự nhập lại SQL.

**Nghiệm thu.** Thử gói chỉ mã nguồn, chỉ DB và đủ hai phần ở cả hai chế độ đích. Khi gói cần SQL mà DB ngừng hoạt động, thư mục đích chưa bị thay đổi. Nếu đăng ký site thất bại sau import thì thấy rõ phần đã xong và đường dẫn khôi phục. ZIP hỏng bị chặn từ đầu.

### A5. Đa ngôn ngữ dùng đúng kết nối từ quét đến ghi

**Căn cứ.** `ui/modules/multilang.js` cho nhập host, cổng, tài khoản và gửi `conn`. Ba lệnh liệt kê, quét và thực thi trong `ipc/nasani.rs` lại tạo client từ workspace. Giao diện cũng chưa kiểm tra kết quả `multilangSyncConfig` trước khi báo hoàn tất.

**Đề xuất cho đợt A** là chỉ dùng kết nối workspace, hiện rõ máy chủ, cổng thực tế và tên DB ở cả bước quét lẫn xác nhận. Ẩn các ô chỉnh kết nối chưa có hiệu lực. Nếu cần nhiều kết nối, duyệt riêng C4.

1. Đổi DB hoặc ngôn ngữ nguồn thì bỏ danh sách bảng cũ. Kết quả đọc từ SQL mẫu chỉ dùng tham khảo. Chỉ bật thực thi sau khi quét DB thật thành công.
2. Hiện số bảng sẽ thêm cột, nhân bản dòng hoặc bỏ qua, kèm dự án sẽ cập nhật `config/app.php`. Kiểm tra lại tập bảng đã chọn và tạo bản sao theo A2 trước khi ghi.
3. Tách kết quả DB và đồng bộ cấu hình. Dùng `tablesProcessed`, `columnsCreated`, `rowsUpdated` và chi tiết từng bảng. Nếu DB xong nhưng cấu hình lỗi, cho thử lại riêng cấu hình.

**Nghiệm thu.** Dùng hai máy chủ thử có DB trùng tên nhưng khác cổng. Chỉ kết nối hiển thị được phép thay đổi. Thử cả `column_duplicate` và `row_clone`. Khóa ghi tệp cấu hình để xác nhận không báo thành công toàn bộ và không nhân đôi dữ liệu khi thử lại.

## 4. Đợt B · Giảm thao tác lặp và giúp người dùng xử lý lỗi

### B1. Dọn ảnh NASANICORE có thể hoàn tác

Ứng dụng đã kiểm tra `act`, namespace, `photo.com`, đường dẫn và ảnh thiếu. Khi quét DB chưa đủ, tính năng dọn ảnh đã bị khóa. Tuy nhiên, `ipc/nasani.rs::nasani_clean_uploads` lấy trạng thái khóa từ giao diện và `clean_unused_uploads` trong `crates/snekbox-nasani/src/nasani.rs` xóa tệp trực tiếp. Báo cáo cũ có thể không còn đúng sau một lần nhập liệu.

- [ ] Hiện phạm vi đã quét theo bảng và cột. Gọi ảnh chưa tìm thấy tham chiếu là “Cần kiểm tra”. Đối chiếu thêm ảnh trong thư viện, nội dung trình soạn thảo và trường tùy chỉnh khi có cấu hình tương ứng.
- [ ] Gửi mã lần quét và tệp được chọn. Rust đối chiếu lại dự án, DB, đường dẫn, thời điểm sửa tệp và tham chiếu trước khi di chuyển. Giữ khóa nếu thiếu dữ liệu, kể cả khi truy vấn vượt giới hạn hiện tại 50.000 dòng.
- [ ] Chuyển vào vùng lưu tạm ngoài thư mục web, lưu đường dẫn gốc theo phiên, cho phục hồi từng ảnh hoặc cả phiên. Hiện riêng dung lượng đang giữ và dung lượng thực sự đã giải phóng. Chỉ xóa vĩnh viễn khi người dùng chọn dọn vùng tạm.

**Nghiệm thu.** Ảnh vừa được gắn vào sản phẩm sau lần quét, ảnh chỉ xuất hiện trong nội dung và ảnh của dự án khác đều được giữ. Khôi phục đúng thư mục ngày tháng, không ghi đè tệp mới cùng tên. Nếu chuyển tệp giữa hai ổ đĩa, phải kiểm tra bản sao trước khi gỡ bản gốc.

### B2. Tạo dự án xong, chỉ làm lại phần chưa đạt

`ipc/projects.rs::scaffold_create` đã nêu bước lỗi sau khi tạo thư mục. `ui/modules/scaffold.js` còn báo hoàn tất Composer ngay khi lời gọi trả về, kể cả phản hồi `ok: false`. Màn hình mở workspace trong `ui/modules/projects.js` đã có danh sách bước và nút thử lại để tái sử dụng.

**Luồng đề xuất.** Kết thúc wizard bằng bảng kết quả gồm mã nguồn, DB, đăng ký site, chứng chỉ, vhost, hosts, Composer và URL. Mỗi dòng ghi rõ đã xong, đã bỏ qua theo lựa chọn, đang chạy hoặc lỗi. Với bước lỗi, hiện lý do và thao tác tiếp theo. Chỉ mở web tự động khi các bước cần cho URL đó đã sẵn sàng.

**Nghiệm thu.** Giả lập tạo DB thành công rồi ghi vhost lỗi. Sau khi thử lại, DB và thư mục giữ nguyên, không nhập SQL lần hai. Từ chối cập nhật hosts không làm mất dự án. Composer bị chặn theo loại dự án phải hiển thị đúng lý do.

### B3. Báo kết quả theo từng dịch vụ và dự án

`ipc/services.rs` và `crates/snekbox-services/src/manager.rs` bỏ qua kết quả một số bước dừng. `ipc/projects.rs::project_bulk_action` trả kết quả từng site nhưng giao diện dùng một thông báo chung, còn lỗi tạo chứng chỉ hoặc ghi vhost có thể bị bỏ qua.

- [ ] Với Bật tất cả, Dừng tất cả và Khởi động lại, kiểm tra trạng thái thực sau thao tác. Tách dịch vụ đã dừng, chưa cài, do ứng dụng khác quản lý và còn chạy sau thời gian chờ.
- [ ] Với thao tác nhiều site, hiện số thành công, lỗi, bỏ qua và danh sách mở rộng. Tách lỗi ghi cấu hình chung khỏi lỗi riêng từng site. Cho mở đúng log, phần cài đặt cổng hoặc thử lại nhóm lỗi.
- [ ] Thống nhất cảnh báo Dashboard với cổng HTTP, HTTPS và DB đã cấu hình. Đối chiếu tiến trình sở hữu cổng trước khi gợi ý xử lý.

**Nghiệm thu.** Một dịch vụ chưa dừng thì không báo “Đã dừng tất cả”. Thử ba site với một site lỗi, hai site còn lại giữ kết quả. Cổng HTTPS tùy chỉnh do tiến trình khác chiếm phải chỉ đúng cổng và PID khi có dữ liệu, không tự dừng tiến trình đó.

### B4. Commit đúng tệp người dùng chọn

Trong `ui/modules/git.js`, bấm tên tệp chỉ mở diff, còn nút Commit gửi danh sách rỗng. `crates/snekbox-git/src/lib.rs::commit_changes` hiểu danh sách rỗng là thêm toàn bộ. Truyền danh sách vào bước thêm tệp vẫn có thể đưa cả nội dung đã stage trước đó vào commit.

**Luồng đề xuất.** Tách thao tác xem diff và đánh dấu tệp. Hiện “Commit 3 tệp”, kèm nhánh hiện tại và danh sách thay đổi đã stage. Giữ “Commit tất cả” thành lựa chọn rõ ràng. Phân biệt danh sách trống với yêu cầu chọn tất cả ngay trong lệnh Rust. Nếu tệp chỉ được stage một phần thì yêu cầu người dùng chọn phạm vi rõ ràng hoặc dừng để xử lý trong Git.

**Nghiệm thu.** Trong repo tạm, chọn A khi B đã stage và C chưa theo dõi. Commit chỉ chứa A, B vẫn ở trạng thái đã stage, C giữ nguyên. Thử thêm đổi tên, xóa tệp, đường dẫn tiếng Việt và hủy hộp xác nhận.

### B5. Giữ lịch sử Terminal theo dự án

`ui/modules/terminal.js` gửi `global` và `history` khi lưu. Kiểu `TerminalCommandsStore` trong `crates/snekbox-terminal/src/lib.rs` còn yêu cầu `bySite`. Khi giải mã thất bại, hàm lưu dùng bộ mặc định nên có nguy cơ làm mất tùy chỉnh.

1. Ưu tiên sửa việc lưu. Đọc tương thích tệp cũ, giữ các trường không được gửi, báo lỗi nếu dữ liệu sai và giữ nguyên bản đang có.
2. Hiển thị lệnh chung và lệnh theo dự án của tab đang hoạt động. Phím lên/xuống lấy đúng lịch sử theo tab. Cho ghim lệnh thường dùng và xóa lịch sử theo dự án.
3. Thêm chế độ không lưu lịch sử của SnekBox. Bỏ qua lệnh có thông tin đăng nhập nhận diện được. Không tự chạy lệnh khi mở lại tab.

**Nghiệm thu.** Đóng và mở lại ứng dụng vẫn còn lệnh đã lưu. Chạy lệnh ở A không ghi đè lệnh nhanh của B. Tệp cũ thiếu `bySite` vẫn đọc được. Lệnh nhập trong chế độ riêng tư không xuất hiện trong tệp lịch sử SnekBox.

### B6. Theo dõi lịch sao lưu và quét hàng loạt

`ipc/backup.rs::backup_schedule_run_now` trả cả `completed` và `failed`. Nút “Chạy” trong `ui/modules/backup.js` chủ yếu báo đã xếp lịch. `ipc/nasani.rs::nasani_batch_start` có thể bỏ qua site lỗi, trong khi tiến độ vẫn tăng và trạng thái cuối có thể là `completed`.

- [ ] Dùng tab Tác vụ và Cảnh báo hiện có trong `ui/modules/dashboard.js`. Hiện số thành công, thất bại, đang chạy trùng, đã hủy và chưa chạy. Cho mở báo cáo đúng dự án. Phân biệt mã tác vụ với mã bản sao.
- [ ] Với NASANICORE, lưu trạng thái khi bắt đầu, sau mỗi site và khi kết thúc. Báo riêng lỗi quét và lỗi lưu báo cáo. Khi người dùng đổi tab rồi quay lại, khôi phục tiến độ gần nhất.
- [ ] Với backup, phân biệt “ZIP hợp lệ”, “Đã thử phục hồi DB” và “Chưa thử SQL”. Cảnh báo khi lịch đã quá hạn hoặc lần gần nhất lỗi. Cho chạy lại riêng dự án lỗi khi người dùng chọn.

**Nghiệm thu.** Chạy ba dự án, một lỗi, báo đúng 2/3 thành công. Nếu dừng sau dự án đầu, hiện rõ các mục chưa chạy. Bấm hai lần liên tiếp không tạo hai bản sao cùng tác vụ. Khi SQL chưa được thử, không gắn nhãn đã kiểm tra đủ.

## 5. Bốn ý tưởng có thể duyệt riêng

| Mã | Tình huống và ý tưởng | Bản đầu tiên được coi là đạt khi |
|---|---|---|
| C1 · Kiểm tra trước khi bàn giao | Từ Chi tiết dự án, gom kết quả môi trường PHP, URL, lỗi PHP gần đây, kiểm tra NASANICORE nếu phù hợp, Git và lần sao lưu cuối. Tận dụng báo cáo đang có. | Một lần bấm cho biết mục đạt, lỗi, chưa kiểm tra và thời điểm đo. Mở được đúng màn hình xử lý. Xuất Markdown đã lọc thông tin riêng tư, không tự sửa hay deploy. |
| C2 · So sánh cấu hình trước khi lưu | Trình sửa `type-*.php` đã có bản `.bak`. Bổ sung so sánh thay đổi, kiểm tra cú pháp bằng PHP của site, nhắc nếu tệp đã bị sửa ngoài ứng dụng. | Lỗi cú pháp chỉ rõ dòng và giữ nguyên bản cũ. Khi không có PHP thì thông báo chưa kiểm tra. Có thể xem và phục hồi bản trước. |
| C3 · Từ lỗi trong log đến hướng xử lý | Từ nhóm lỗi trong Chi tiết dự án, mở đoạn log liên quan và soạn câu hỏi cho Trợ lý. Hiện chế độ cục bộ hoặc nhà cung cấp đang chọn, cho sửa nội dung trước khi gửi. | Người dùng xem được phần ngữ cảnh đã lọc, bỏ các dòng không cần và hủy gửi. Không tự đính kèm toàn bộ log hoặc `.env`. Vẫn mở được file và dòng lỗi khi dùng ngoại tuyến. |
| C4 · Nhiều kết nối cho Đa ngôn ngữ | Nếu thường dùng song song SnekBox và Laragon, cho chọn kết nối theo phiên, thử kết nối và ghim đúng máy chủ cho cả ba bước ở A5. | Hai DB trùng tên ở hai cổng được phân biệt. Khi kết nối đã chọn lỗi, thao tác dừng. Không tự chuyển về DB workspace hoặc lưu mật khẩu vào lịch sử. |

Nếu dùng SnekBox chủ yếu để làm nhiều website NASANICORE, nên ưu tiên **B1, B2 và C1** sau đợt A. Nếu chủ yếu sửa mã và đưa lên Demo nhiều lần trong ngày, ưu tiên **B4, B5 và C3**.

## 6. Trình tự triển khai và kiểm thử sau khi duyệt

| Bước | Việc thực hiện | Điều kiện chuyển bước |
|---|---|---|
| 1 · Chốt phạm vi | Chụp lại trạng thái mã mới nhất, nhất là wizard đang thay đổi. Chuẩn bị hai dự án mẫu, hai máy chủ DB thử, kho Git tạm và hosting giả lập. | Tách hoàn toàn dữ liệu thử khỏi dự án làm việc. Mỗi mục được duyệt có tình huống tái hiện hoặc bài kiểm thử ban đầu. |
| 2 · A1 và A2 | Sửa đường truyền tham số Deploy và chuẩn hóa sao lưu bắt buộc. Có thể tách hai bản sửa. | So sánh danh sách tệp bằng API mô phỏng. Đếm số lần ghi DB khi chủ động làm lỗi sao lưu. |
| 3 · A3, A4, A5 | A3 dùng A2 cho phần đổi domain. A4 và A5 dùng chung bước sao lưu A2. Phần chọn DB và khóa xem trước cũ của A3 có thể tách làm trước. | Qua các ca lỗi trước khi ghi, lỗi sau khi ghi một phần và thử chạy lại. Kiểm tra cả MariaDB và MySQL trên Windows. |
| 4 · B theo mã được chọn | B1, B3, B4, B5, B6 có thể tách riêng. B2 cần đối chiếu bản wizard mới nhất. C4 chỉ triển khai sau khi chốt cách chọn kết nối ở A5. | Có kết quả nghiệm thu cho từng mã. Bản nâng cấp đọc được dữ liệu cũ và không tự thay đổi thiết lập khi khởi động. |
| 5 · Kiểm thử bản phát hành | Chạy `npm test`, `npm run test:rust` và `npm run build` trên GitHub Actions. Dùng artifact Windows để kiểm tra trực tiếp bản Desktop trên workspace tạm. | Lưu kết quả theo từng mã, ghi rõ ca chưa chạy, lỗi còn lại và cách quay lui. Chỉ đề xuất phát hành sau khi các mục được duyệt đạt nghiệm thu. |

**Quy tắc áp dụng chung**

- Thêm kiểm thử JavaScript cho tương tác và tham số gửi đi. Đăng ký tệp kiểm thử mới trong `package.json` vì `npm test` đang liệt kê từng tệp. Thêm kiểm thử Rust cho quyết định ghi dữ liệu, lỗi I/O và tương thích dữ liệu cũ.
- Khi đổi lệnh hoặc dạng kết quả, cập nhật đồng thời `ui/bridge/tauri-api.js`, `ui/bridge/preview-api.js` và `tests/contracts/IPC-CONTRACTS.md`. Kiểm tra các nơi gọi chung, gồm CLI nếu có. Giao diện dùng lại thành phần sẵn có, tách CSS chính và responsive theo quy ước dự án.
- Mỗi mục có thể quay lui độc lập. Giữ bản cấu hình cũ trước khi đổi định dạng lưu. Nếu đã ghi một phần, dừng thao tác tiếp theo, hiển thị phần đã thay đổi và vị trí bản sao. Việc quay lại phiên bản ứng dụng không tự khôi phục dữ liệu đã ghi.

## 7. Phiếu duyệt

| Lựa chọn | Phạm vi | Dự toán gồm kiểm thử liên luồng |
|---|---|---:|
| [ ] Bản sửa nhỏ | A1 + A2 | 2,5–4 ngày công |
| [ ] **Đề xuất** | Toàn bộ A1–A5, gồm cả bản sửa nhỏ | **6,5–11 ngày công** |
| [ ] Đợt B | B1–B6, có thể chọn từng mã | 8–14 ngày công nếu làm đủ |
| [ ] Ý tưởng tùy chọn | C1, C2, C3, C4 theo nhu cầu | Chốt phạm vi và dự toán riêng |

Đợt A1–A5 đã được duyệt. Các mục B và C có thể duyệt riêng theo mã.
