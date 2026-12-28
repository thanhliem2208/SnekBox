# Dùng workspace và key VIP từ phiên bản cũ

SnekBox nhận workspace MyStack trực tiếp, không cần cấp lại key VIP hoặc di chuyển dữ liệu website.

## Workspace

- Desktop và CLI nhận cả `SNEKBOX_WORKSPACE` và `MYSTACK_WORKSPACE`. Biến mới được ưu tiên nếu có giá trị; CLI ưu tiên tham số `--workspace` trước hai biến này.
- File nhận diện `mystack.json` được đọc khi chưa có `snekbox.json`. Workspace ID và các đường dẫn tùy chỉnh được giữ nguyên, không tạo workspace mới đè lên dữ liệu cũ.
- Database nội bộ `mystack.db` được dùng tại chỗ cùng các file WAL/SHM hiện có. Không đổi tên hoặc copy database đang có giao dịch. Workspace mới dùng `snekbox.db`.
- Nếu hai file nhận diện tồn tại nhưng nội dung khác nhau, hoặc có cả hai database cũ và mới, ứng dụng dừng mở workspace để người dùng đối chiếu. Không tự chọn một bản hoặc gộp dữ liệu.
- Workspace v1 giữ cả khóa cũ và mới để tránh phiên MyStack và SnekBox cùng ghi dữ liệu. Workspace v2 giữ nguyên khóa `workspace.lock`.
- Công cụ xuất workspace v2 về v1 cũng nhận workspace có tên cũ.

Ví dụ mở workspace hiện có bằng CLI:

```powershell
snekbox --workspace "D:\WorkspaceCu" status
```

Không đổi tên file database thủ công khi app hoặc dịch vụ đang chạy. Bản cập nhật này cung cấp khả năng tương thích tại chỗ; không tự chuyển bố cục v1 thành v2 và không đổi tên thư mục website của người dùng.

## Key VIP

- Key offline `MYSTACK-...` được kiểm tra bằng thông tin ký của phiên bản cũ. Key mới vẫn dùng `SNEKBOX-...` và thông tin ký hiện tại.
- Không thay tiền tố key, không tự sinh key thay thế và không sửa hash trong cache bản quyền.
- Key online cũ được gửi nguyên vẹn tới máy chủ xác thực. Cần triển khai bản cập nhật `portal/api/verify.php` lên hosting để máy chủ nhận cả hai tiền tố.
- Máy chủ vẫn kiểm tra chữ ký, thu hồi và hạn dùng. Các bản ghi cùng ID/chữ ký ở hai tiền tố đều được đối chiếu để giữ hiệu lực thu hồi và hạn dùng sớm nhất.
- Cache online hiện có tiếp tục được kiểm tra bằng key gốc và hạn sử dụng cũ.

## Dữ liệu giao diện

Trong cùng vùng lưu trữ trình duyệt, site ghim và lịch sử trợ lý mang tiền tố cũ được sao chép sang tiền tố SnekBox nếu chưa có giá trị mới. Giá trị cũ vẫn được giữ để có thể quay lại. Khi vùng lưu trữ WebView thay đổi theo định danh ứng dụng, dùng chức năng xuất/nhập dữ liệu giao diện trong Cài đặt để chuyển dữ liệu giữa hai bản.

Tên MyStack chỉ còn được dùng trong các nhánh tương thích và kiểm thử liên quan.
