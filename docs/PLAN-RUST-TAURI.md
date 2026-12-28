# SnekBox · Kế hoạch chuyển từ Electron sang Rust và Tauri

**Trạng thái** — Đề xuất, chưa triển khai. Nền tảng mục tiêu là Windows x64 portable. Kế hoạch này bổ sung cho [các giai đoạn 14–16](PLAN-NANG-CAP-SNEKBOX.md).

**Quyết định đầu tiên** — Làm bản thử nghiệm nhỏ với Dashboard và khay hệ thống. Chỉ chuyển toàn bộ backend khi số đo trên cùng máy cho thấy lợi ích đủ lớn. Giữ bản Electron hoạt động trong suốt quá trình.

**Tra cứu nhanh** — Mục 1–2 chốt cách đo, mục 3 tách mã nguồn và thư mục portable, mục 4 chuyển dữ liệu, mục 5 phân tích chức năng, mục 6–9 chia việc và kiểm thử, phụ lục A–B đối chiếu 170 hàm gọi và 13 sự kiện. Tài liệu chỉ mô tả kế hoạch. Các cây thư mục v2 chưa được tạo trên máy.

## 1. Mục tiêu và tiêu chí quyết định

Ưu tiên giảm RAM khi SnekBox chạy nền cả ngày, sau đó là thời gian mở Dashboard và độ phản hồi khi quản lý dịch vụ. Giữ giao diện HTML, CSS, JavaScript hiện có và cách sử dụng bản portable.

Các ngưỡng sau là đề xuất nghiệm thu. Chưa có kết quả đo thực tế.

| Chỉ số | Điều kiện để tiếp tục |
|---|---|
| RAM khi đóng xuống khay | Giảm ít nhất 30% so với Electron sau 60 giây ổn định |
| RAM khi mở Dashboard | Giảm ít nhất 15% với cùng dữ liệu và chức năng hiển thị |
| Mở ứng dụng và mở lại từ khay | Trung vị từng thao tác không chậm hơn bản cũ quá 10% |
| CPU khi chạy nền | Trung bình không tăng quá 1 điểm phần trăm trong 5 phút |
| Độ ổn định | Sau 30 lần mở và đóng, RAM nền ổn định trong phạm vi 10% so với sau 5 lần đầu, không tích lũy tiến trình hoặc sự kiện |
| Dữ liệu và chức năng | Mọi luồng quan trọng đều qua kiểm thử, có thể quay lại Electron mà không mất dữ liệu |

Nếu chưa đạt, phân tích phần chi phí của giao diện, dịch vụ và tác vụ nền riêng biệt. Thử tối ưu nguyên nhân lớn nhất rồi đo lại trước khi quyết định viết tiếp. Nếu dịch vụ chiếm phần lớn tổng RAM, ghi rõ mức tiết kiệm tính trên cả máy khi đánh giá hiệu quả.

## 2. Đo bản gốc trước khi viết lại

Trong `main.js`, tùy chọn `startMinimized` đã cho phép khởi động không tạo cửa sổ. Khi bật `closeToTray`, đóng cửa sổ có thể giữ ứng dụng chạy nền. Thu nhỏ bằng nút Minimize vẫn giữ cửa sổ. Cần đo riêng từng trạng thái để so sánh công bằng.

- [ ] Ghi lại commit, phiên bản Windows, CPU, RAM, chế độ nguồn, phiên bản Electron và WebView2. Dùng bản phát hành tối ưu của cả hai ứng dụng, tắt công cụ phát triển.
- [ ] Chuẩn bị hai bản sao dữ liệu thử giống nhau, loại bỏ bí mật và vô hiệu hóa lịch chạy thật. Chạy lần lượt, cố định danh sách site, dịch vụ, phiên bản PHP và cơ sở dữ liệu.
- [ ] Đo khởi động trực tiếp vào khay, mở Dashboard, thu nhỏ, đóng xuống khay, mở lại, chạy Apache + PHP + một máy chủ DB, xem log và sao lưu cùng một dự án mẫu.
- [ ] Dùng Performance Monitor hoặc PowerShell lấy mẫu mỗi giây. Cộng bộ nhớ riêng đang nằm trong RAM (`Working Set - Private`) của nhóm tiến trình ứng dụng, gồm cả renderer, GPU và WebView2 thuộc phiên đó. Theo dõi thêm `Private Bytes` để phát hiện tăng bộ nhớ qua thời gian.
- [ ] Ghi riêng Apache, PHP, MySQL hoặc MariaDB và các công cụ con. Báo cáo cả tổng ứng dụng cộng dịch vụ. Đối chiếu PID, thời điểm tạo và cây tiến trình để tránh tính nhầm WebView2 của ứng dụng khác.
- [ ] Mỗi kịch bản chạy 5 lần, xen kẽ hai bản. Sau 60 giây ổn định, lấy trung vị RAM trong 60 giây tiếp theo. Ghi đỉnh RAM khi sao lưu. Đo thời gian từ lúc khởi chạy hoặc nhấp khay tới khi Dashboard có dữ liệu và nhận thao tác.
- [ ] Lưu số đo thô theo từng lần chạy và tổng hợp vào `docs/BENCHMARK-SNEKBOX.md`. Dùng công thức giảm RAM = (bản cũ − bản mới) / bản cũ × 100%.

| Kịch bản | Electron | Rust + Tauri | Chênh lệch |
|---|---:|---:|---:|
| Khởi động vào khay (MiB) | — | — | — |
| Dashboard (MiB) | — | — | — |
| Thu nhỏ (MiB) | — | — | — |
| Đóng xuống khay (MiB) | — | — | — |
| Tổng app và dịch vụ (MiB) | — | — | — |
| Mở lần đầu / mở lại (ms) | — | — | — |
| Sao lưu (giây / MiB đỉnh) | — | — | — |

## 3. Cấu trúc portable v2 với 8 thư mục chính

**Khi cập nhật SnekBox, chỉ thay `SnekBox.exe` và `core/`.** File `snekbox.json` cùng bảy thư mục còn lại thuộc workspace của người dùng. Khi cần nâng cấp định dạng dữ liệu, chạy trình chuyển đổi riêng có sao lưu và kiểm tra kết quả.

| Thư mục | Dùng để làm gì? | Chính sách sao lưu |
|---|---|---|
| `core/` | Tài nguyên phát hành, manifest, mẫu và tập lệnh chuyển đổi nội bộ | Giữ bộ phát hành đúng phiên bản để cài lại |
| `bin/` | Binary của dịch vụ, runtime và công cụ | Lưu danh sách phiên bản, giữ gói không tải lại được |
| `config/` | Thiết lập app, từng site, dịch vụ, hồ sơ và tùy chỉnh | Sao lưu cùng `snekbox.json` |
| `data/` | MySQL, MariaDB, Redis, Mailpit, SQLite nội bộ, SSL và bí mật | Sao lưu theo từng engine, bảo vệ riêng khóa và bí mật |
| `www/` | Source website, .env, Git, upload | Sao lưu cả site liên kết ngoài root |
| `backups/` | Bản phục hồi dự án, DB, deploy, cấu hình và chuyển đổi | Có bản sao trên ổ độc lập |
| `storage/` | Log, file tạm, cache, phiên, cấu hình sinh ra và báo cáo | Giữ báo cáo cần thiết, chỉ dọn từng vùng đủ điều kiện |
| `user/` | Mẫu cá nhân, đoạn mã, SQL, script, file xuất thủ công | Sao lưu như tài liệu người dùng |

**Ví dụ** — Site `shop.test` có source tại `www/shop/` và web root tại `www/shop/public/`. PHP CLI và CGI cùng lấy cấu hình từ `config/php/php-8.3/php.ini`. DB logic `shop_dev` thuộc MariaDB instance `default` tại `data/mariadb/default/data/`. Muốn xuất riêng `shop_dev`, dùng client kết nối instance và ghi dump vào `user/exports/`. Không sao chép một thư mục con của datadir để clone schema.

### 3.1. Những điểm cần xử lý từ bản hiện tại

Mốc khảo sát mã nguồn `0464a24`, SnekBox 1.0.0. Các đường dẫn hiện tại bên dưới lấy từ mã nguồn, không suy luận dữ liệu thực tế của máy người dùng.

- [core/paths.js](../core/paths.js) tách root và bundledRoot nhưng nhiều module vẫn tự ghép đường dẫn dưới `data/`. [main.js](../main.js) vừa khởi tạo, đổi cấu trúc bin cũ, vừa chuẩn bị PHP, đăng ký IPC và quản lý cửa sổ. Bộ đọc v1 của Rust phải chạy độc lập, không gọi quy trình startup có tác dụng ghi này.
- [core/manager.js](../core/manager.js) dùng `data/<id>/.initialized`. Cả manifest, tham số init, file INI và lệnh stop phải cùng chọn một instance. Đổi một mình `paths.data` có thể làm app nhìn nhầm DB trống.
- [core/telemetry.js](../core/telemetry.js) đang tính dung lượng DB theo hai thư mục trong `data/` và coi `runtime/` là cache. Cần đổi cả thống kê lẫn hành động mở thư mục và dọn dẹp.
- [core/backup.js](../core/backup.js), [core/database.js](../core/database.js), deploy, SFTP và hosts có dùng thư mục tạm hệ điều hành. Đổi `data/tmp` chưa bao phủ các luồng này.
- Repo có 15 manifest trong `services/`. Một số là runtime, thư viện hoặc công cụ. UI phải lấy hành động từ loại manifest. Không hiển thị Start/Stop cho mọi gói.
- Có mã và kiểm thử cục bộ cho cả ba nhóm nâng cấp 14–16. Đối chiếu hành vi thực tế trước khi ghi nhận hoàn thành. `test/` đang bị bỏ qua trong [.gitignore](../.gitignore), nên bản clone mới có thể chạy lệnh test mà không thực thi ca nào. Kiểm kê và đưa các test đã lọc dữ liệu riêng vào Git trước khi dùng làm chuẩn.

### 3.2. Cây mã nguồn đích và Cargo Workspace

```text
devtool/
├── Cargo.toml
├── Cargo.lock
├── apps/
│   ├── desktop/
│   │   ├── src-tauri/
│   │   │   ├── Cargo.toml
│   │   │   ├── build.rs
│   │   │   ├── tauri.conf.json
│   │   │   ├── capabilities/
│   │   │   └── src/{main.rs,lib.rs,desktop,ipc}
│   │   └── ui/
│   │       ├── index.html
│   │       ├── app.js
│   │       ├── style.css
│   │       ├── media.css
│   │       └── {bridge,components,modules,assets}/
│   └── cli/
├── crates/
│   ├── snekbox-core/
│   ├── snekbox-config/
│   ├── snekbox-storage/
│   ├── snekbox-services/
│   ├── snekbox-projects/
│   ├── snekbox-database/
│   ├── snekbox-php/
│   ├── snekbox-backup/
│   ├── snekbox-deploy/
│   ├── snekbox-terminal/
│   ├── snekbox-git/
│   ├── snekbox-nasani/
│   └── snekbox-assistant/
├── resources/{services,templates,migrations,assets}/
├── tests/{contracts,fixtures,scenarios}/
├── scripts/
├── portal/
└── docs/
```

- **Giai đoạn đầu** — Khởi tạo Cargo Workspace ở gốc repo với desktop, `snekbox-core`, `snekbox-config` và `snekbox-storage`. Các nghiệp vụ khác bắt đầu dưới dạng module. Chỉ tách crate khi đã có giao diện ổn định và kiểm thử riêng. Mỗi crate có `Cargo.toml`, `src/` và test tương ứng.
- **Lõi Rust** — `snekbox-core` định nghĩa kiểu nghiệp vụ, quyền thao tác, trạng thái job và giao diện truy cập tiến trình, đồng hồ, hệ thống file. `snekbox-config` kiểm tra cấu hình. `snekbox-storage` phân giải đường dẫn, khóa, đọc ghi JSON, SQLite, chuyển đổi và dọn file. Các crate nghiệp vụ dùng giao diện chung, không phụ thuộc cửa sổ Tauri. Adapter Windows, mạng và kho thông tin đăng nhập đặt sau các giao diện này.
- **Desktop** — `main.rs` khởi động, `lib.rs` ghép thành phần, `desktop/` quản lý khay và cửa sổ, `ipc/` kiểm tra nguồn gọi, chuẩn hóa dữ liệu và sự kiện. Ví dụ `window.api.start('apache') → ipc → snekbox-services → bộ chạy tiến trình → status → UI`. Không cho UI truyền lệnh shell tùy ý để điều khiển dịch vụ.
- **CLI sau khi ổn định desktop** — `apps/cli` dùng lại nghiệp vụ cho `snekbox doctor`, `snekbox start`, `snekbox php use 8.3`, `snekbox site create shop` và `snekbox db backup shop_dev`. Khi desktop đang quản lý workspace, CLI gửi yêu cầu qua kênh cục bộ được xác thực hoặc báo bận. Không mở thêm bộ lập lịch hoặc bỏ qua khóa. CLI là gói tùy chọn sau G6.
- **Chuyển tiếp** — Giữ `main.js`, `preload.js`, `core/` JavaScript, `ui/` và `assets/` hiện tại khi còn chạy Electron. G1 dùng chung UI qua bước build. Chỉ chuyển nguồn sang vị trí đích khi đã đổi đường dẫn cho cả hai quy trình build. Không duy trì hai bản UI hoặc manifest chỉnh tay.
- **Đóng gói** — Lõi Rust biên dịch vào `SnekBox.exe`. `core/` trên máy người dùng lấy từ `resources/` của repo. Không chép `core/` JavaScript cũ, `portal/`, công cụ cấp khóa, fixture, dữ liệu dev hay thư mục build vào gói. Gắn tag Electron cuối trước khi gỡ backend cũ.

### 3.3. Cây thư mục trên máy người dùng

```text
D:\SnekBox\
├── SnekBox.exe
├── snekbox.json
├── core/
│   ├── resources/
│   ├── templates/
│   ├── services/
│   └── migrations/
├── bin/
│   ├── apache/apache-2.4/
│   ├── nginx/
│   ├── php/{php-8.2,php-8.3,php-8.4}/
│   ├── mysql/mysql-8.4/
│   ├── mariadb/mariadb-11/
│   ├── redis/
│   ├── nodejs/node-22/
│   └── tools/{composer,phpmyadmin,adminer,mailpit,cloudflared}/
├── config/
│   ├── app/
│   │   ├── settings.json
│   │   ├── scaffold-presets.json
│   │   ├── workspace-prefs.json
│   │   └── terminal-commands.json
│   ├── apache/
│   ├── nginx/
│   ├── php/php-8.3/php.ini
│   ├── mysql/default/my.ini
│   ├── mariadb/default/my.ini
│   ├── redis/
│   ├── sites/<site-id>.json
│   ├── services/
│   └── profiles/{deploy-profiles.json,ai-config.json}
├── data/
│   ├── app/
│   │   ├── snekbox.db
│   │   ├── migrations/
│   │   ├── deploy/{manifests,baselines}/
│   │   └── ui/
│   ├── mysql/default/{instance.json,data/}
│   ├── mariadb/default/{instance.json,data/}
│   ├── redis/
│   ├── mailpit/
│   ├── ssl/{ca,sites}/
│   └── secrets/{credentials,license,phpmyadmin}/
├── www/{shop,blog}/
├── backups/{projects,database,deploy,config,migrations}/
├── storage/
│   ├── logs/{app,services,projects,jobs}/
│   ├── cache/webview/
│   ├── tmp/
│   │   ├── jobs/<job-id>/
│   │   ├── php/<php-id>/uploads/
│   │   ├── phpmyadmin/
│   │   └── database/<engine>/<instance>/
│   ├── runtime/
│   │   ├── locks/
│   │   ├── processes.json
│   │   ├── {apache,nginx,php,phpmyadmin,terminal}/
│   │   ├── mysql/default/
│   │   └── mariadb/default/
│   ├── sessions/php/<php-id>/
│   ├── downloads/
│   └── reports/{nasani,diagnostics,migrations}/
└── user/{templates,snippets,sql,scripts,exports}/
```

Dấu ngoặc nhọn biểu thị các mục ngang cấp. Chỉ tạo vùng cần dùng. `core/migrations/` chứa quy tắc nâng cấp đi kèm phiên bản. `data/app/migrations/` ghi kết quả từng lần chạy. `backups/migrations/` giữ bản sao trước khi nâng cấp.

**Phiên bản và instance** — `bin/mysql/mysql-8.4/` là bộ chạy có thể cài song song. `default` là ID ổn định, không đổi khi đổi binary. Bản đầu vẫn dùng một `databaseServer` và `mysqlPort` đang hoạt động. Kiểm tra tương thích trước khi đổi phiên bản. Giữ ID manifest cũ như `php83` và ánh xạ sang đường dẫn mới qua registry. Cập nhật đồng thời `installDir`, `exe`, `check`, post-install, PATH, client SQL, mẫu cấu hình và lệnh stop.

**Cấu hình gốc và cấu hình hiệu lực** — `core/templates/` giữ mẫu mặc định. `config/<dịch-vụ>/` giữ phần người dùng chỉnh. `storage/runtime/` chứa bản kết hợp đã điền đường dẫn và cổng để dịch vụ nạp. Khi hai site cùng phiên bản PHP cần extension khác nhau, sinh INI riêng theo site và chọn đúng INI cho cả CGI, CLI và Composer. Không sửa INI dùng chung để áp dụng cho một site.

### 3.4. Quy tắc phân giải đường dẫn

1. `ResourceRoot` tìm tài nguyên theo bản đóng gói. `WorkspaceRoot` mặc định là thư mục chứa exe portable thực sự, độc lập với thư mục làm việc hiện tại. Chế độ dev chỉ dùng sandbox chỉ định rõ, không tự lấy dữ liệu từ repo hay `target/debug`.
2. Tìm `snekbox.json` trước khi tạo bất kỳ thư mục dịch vụ nào. Có dấu vết v1 thì mở màn hình kiểm kê. Nếu cả hai layout cùng tồn tại hoặc phiên bản mới hơn ứng dụng, khóa ghi và cho chọn workspace. Nếu ổ ngoài bị tháo, hiển thị mất kết nối, không khởi tạo workspace trắng thay thế.
3. Ghi marker khi tạo mới hoặc khi migration đã kiểm tra xong. Ví dụ đề xuất dưới đây lưu đường dẫn tương đối theo root. Thư mục ngoài phải được đăng ký rõ, xác minh lại khi đổi máy.

```json
{
  "layoutVersion": 2,
  "workspaceId": "8ea8dc7c-c81b-4d76-9331-d8a1dfbc984e",
  "portable": true,
  "paths": {
    "core": "core",
    "bin": "bin",
    "config": "config",
    "data": "data",
    "www": "www",
    "backups": "backups",
    "storage": "storage",
    "user": "user"
  }
}
```

4. `Paths` cung cấp `site_dir(id)`, `document_root(id)`, `db_data(engine, instance)`, `service_config(id)`, `job_tmp(id)`, `backup_dir(kind)`. Dùng kiểu đường dẫn hệ điều hành xuyên suốt. Chỉ chuyển sang chuỗi theo quy tắc của từng định dạng INI, Apache, PHP hoặc đối số tiến trình.
5. Kiểm tra đường dẫn thật của cha đã tồn tại, phân tách theo thành phần, xử lý khác biệt hoa thường, dấu cách, tên thiết bị Windows, junction và symlink. Cấm tám root trùng hoặc lồng nhau. Giữ `core/` cố định cạnh exe. Cho phép đổi `www`, `data`, `backups` sang ổ khác qua trình chuyển dữ liệu. Khi có đường dẫn tuyệt đối, cảnh báo phụ thuộc máy trước khi di chuyển. Kiểm tra lại khi thực thi. Chặn giải nén vượt thư mục đích và không đi theo liên kết khi dọn.
6. Khóa một tiến trình ghi theo workspace thật trước khi phục vụ lệnh. Phiên thứ hai đưa cửa sổ hiện có lên trước. Khóa riêng từng datadir nếu cho phép đổi root. Electron cũ chưa biết khóa mới nên phải đóng hẳn khi chuyển và dùng bản sao riêng khi đối chiếu.
7. Giữ JSON cho cấu hình chỉnh tay. Ghi nối tiếp theo file, dùng file tạm cùng thư mục, kiểm tra đọc lại, flush và thay thế an toàn. Giữ bản tốt gần nhất. JSON hỏng phải báo vị trí và cho phục hồi. Không tự ghi đè bằng mặc định.

### 3.5. Mỗi website có một file cấu hình

Ví dụ `config/sites/shop.json` sau khi chuyển đổi. ID `shop` được cấp một lần và giữ nguyên ngay cả khi đổi tên hiển thị hoặc domain.

```json
{
  "id": "shop",
  "name": "Shop",
  "domain": "shop.test",
  "path": "www/shop",
  "documentRoot": "public",
  "php": "8.3",
  "server": "apache",
  "ssl": true,
  "database": {
    "engine": "mariadb",
    "instance": "default",
    "name": "shop_dev"
  },
  "enabled": true
}
```

- `www/` đầu đường dẫn là khóa logic của `paths.www`. Nếu chọn `D:\WebProjects`, `www/shop` trỏ tới `D:\WebProjects\shop`. `documentRoot` tính từ source. Đường dẫn tuyệt đối ngoài vùng website cần được liên kết riêng. Không suy diễn mật khẩu từ cấu hình site.
- Khi tách `data/sites.json`, lập bảng ID cũ → mới, giữ trường chưa nhận diện, kiểm tra trùng tên file và domain theo Windows. Ánh xạ ghim, lịch, báo cáo, profile và lịch sử theo ID. Site thiếu cấu hình hoặc lỗi cú pháp được đánh dấu riêng. Không tự xóa source.
- Trình đọc chấp nhận ID PHP cũ, tra registry để phân giải `8.3` thành gói đã chọn. Nếu có nhiều bản phù hợp, yêu cầu chọn rõ trước khi bật site. Kiểm thử rename, clone, thay ổ và khôi phục riêng một site.

### 3.6. Phân chia JSON, SQLite và file nghiệp vụ

**Chỉ triển khai SQLite sau khi đạt mốc hiệu năng G1 và thử chuyển dữ liệu thành công trên bản sao.** G1 đọc JSON v1. G2 đo tốc độ nhập, mở app và truy vấn lịch sử trên cùng fixture trước khi bật ghi SQLite. Cây ở mục 3.3 mô tả đích cuối.

| Nguồn chính | Dữ liệu và quy tắc |
|---|---|
| `snekbox.json`, `config/` | Đường dẫn, tùy chọn, profile, cấu hình dịch vụ và từng site. Bảng `projects` chỉ là chỉ mục có thể dựng lại |
| `data/app/snekbox.db` | `activity_logs`, `jobs`, `database_history`, `terminal_history`, `backup_schedules`, `deploy_history`, `deploy_sessions`. Giữ trạng thái và lịch sử, loại bí mật trước khi ghi |
| `backups/projects/registry.json`, archive và báo cáo | `backup_history` và `nasani_reports` là chỉ mục dựng lại từ file. Đối chiếu checksum và báo file thiếu khi quét lại |
| `data/app/deploy/` | Manifest và baseline theo profile, project và đích. Phiên trong SQLite tham chiếu đến file |
| `assistant_history` trong SQLite | Chỉ lưu khi người dùng bật. Hỗ trợ xóa lịch sử, không nhập mặc định |
| `user/` | Nội dung cá nhân. Không áp dụng chính sách xóa cache hoặc retention của backup |

**Chuyển đổi** — Đánh phiên bản schema độc lập với `layoutVersion`. Dùng DB thử riêng, tạo bản sao trước nâng cấp, nhập theo giao dịch có khóa duy nhất cho từng bản ghi nguồn. So số bản ghi, ID, liên kết và thời gian. Chạy lại phải không thêm trùng. Chỉ chuyển sang DB mới sau khi kiểm tra toàn vẹn và phục hồi thử. Nếu lỗi, giữ nguyên nguồn và chặn ghi dữ liệu chưa chuyển. Không duy trì hai nguồn ghi song song.

**Sao lưu và quay lui** — Dùng cơ chế sao lưu nhất quán của SQLite hoặc đóng mọi kết nối trước khi sao chép đầy đủ. Thử mở bản phục hồi và đối chiếu lịch chưa chạy. Khi quay về Electron, xuất dữ liệu mới về các JSON tương ứng, ghép cấu hình từng site theo ID và báo trường không chuyển ngược được. Không dùng SQLite nội bộ để lưu bảng nghiệp vụ MySQL/MariaDB của website.

## 4. Chuyển dữ liệu từ Electron sang layout v2

### 4.1. Bảng ánh xạ bắt buộc

| Nguồn v1 | Đích v2 | Cách chuyển và kiểm tra |
|---|---|---|
| `services/`, `templates/` đi kèm | `core/services/`, `core/templates/` | Build từ repo, so danh sách ID và biến template |
| `services.d/` | `config/services/` | Giữ bản gốc, phân tích biến cũ, liệt kê manifest chưa tương thích và vô hiệu hóa riêng |
| `bin/` | `bin/` | Ánh xạ apache24, mysql84, mariadb11, php83 và thư mục phẳng sang cây 3.3 theo phiên bản thực, giữ tùy chỉnh, kiểm tra lại manifest và exe |
| `www/` | `www/` | Giữ file ẩn, Git, upload, .env, tên Unicode. Liệt kê liên kết riêng, xác minh số file và nội dung |
| Site dùng đường dẫn ngoài | Giữ tham chiếu trong `config/sites/<site-id>.json` | Khi thử phải trỏ tới bản sao độc lập hoặc khóa site, không tự kéo source ngoài vào www |
| `data/settings.json` | `config/app/settings.json` | Giữ trường lạ, tách trường bí mật, đối chiếu theme, editor, port, PHP, TLD và autostart |
| `data/sites.json` | `config/sites/<site-id>.json` | Tách từng site, đối chiếu ID, đường dẫn và số lượng theo mục 3.5 |
| `data/backup-schedule.json` | SQLite `backup_schedules` | Giữ múi giờ và lịch, tạm ngưng chạy khi thử |
| `data/{scaffold-presets,workspace-prefs,terminal-commands}.json` | `config/app/` cùng tên | Kiểm tra tham chiếu project, đường dẫn, command và lịch. Tạm ngưng lịch khi thử |
| `data/{ai-config,deploy-profiles}.json` | `config/profiles/` và `data/secrets/credentials/` | Tách metadata và bí mật, giữ ID, kiểm tra tài khoản thử, cho nhập lại khi cần |
| `data/vip-license.json`, khóa trong settings | `data/secrets/license/` hoặc kho hệ điều hành | Giữ cơ chế xác thực và thời hạn, không coi cache cũ là bằng chứng hợp lệ vĩnh viễn |
| `data/ssl/{ca,sites}/` | `data/ssl/{ca,sites}/` | Đối chiếu chứng chỉ và khóa, không phát hành lại CA khi chỉ đổi ổ |
| `data/phpmyadmin/secret` | `data/secrets/phpmyadmin/secret` | Giữ giá trị, tạo lại cấu hình công cụ với đường dẫn tmp mới |
| `data/mysql/data/` | `data/mysql/default/data/` | Dùng đúng MySQL và phiên bản tương ứng, xem mục 4.2 |
| `data/mariadb/data/` | `data/mariadb/default/data/` | Dùng đúng MariaDB và phiên bản tương ứng, xem mục 4.2 |
| `data/<engine>/.initialized` | `data/<engine>/default/instance.json` | Chỉ ghi trạng thái sẵn sàng sau kiểm tra, giữ marker gốc để đối chiếu |
| `data/<service-id>/` khác | `data/<service-id>/` nếu là trạng thái bền | Phân loại theo manifest và working directory. Kiểm tra riêng Redis, Mailpit, file ngoài cây chuẩn |
| `data/{activity,db-history,deploy-history}.json` | SQLite `activity_logs`, `database_history`, `deploy_history` | Giữ ID, thời gian, thứ tự. Che nội dung nhạy cảm khi hiển thị hoặc xuất |
| `data/jobs.json` | SQLite `jobs` | Giữ lịch sử, tác vụ đang ghi chuyển sang cần kiểm tra |
| `data/deploy-{manifests,baselines,sessions}/` | `data/app/deploy/{manifests,baselines}/` và SQLite `deploy_sessions` | Kiểm tra khóa theo đường dẫn project, profile và remote. Mất đối chiếu thì bắt buộc quét lại |
| `data/deploy-backups/` | `backups/deploy/` | Đối chiếu từng phiên với danh sách file có thể hoàn tác |
| `data/backups/` và `registry.json` bên trong | `backups/projects/` và `backups/projects/registry.json` | Phân loại SQL rời sang `backups/database/` nếu có, cập nhật tham chiếu, kiểm tra ZIP và phục hồi thử |
| `data/sql_samples/` | `user/sql/` | Giữ file SQL người dùng, không xếp vào cache |
| `data/nasani-reports/` | `storage/reports/nasani/` | Mở lại theo scan ID và thử so sánh hai báo cáo |
| `data/downloads/` | `storage/downloads/` | Chỉ coi gói tải lại được là cache. File lạ đưa vào danh sách giữ lại |
| `data/processes.json` | `storage/runtime/processes.json` | Không nhập PID cũ, dựng lại sau khi xác nhận tiến trình |
| `runtime/`, `bin/php/*/php.ini` | `config/<dịch-vụ>/` và `storage/runtime/` | So với mẫu, lưu bản gốc và phần tùy chỉnh trước khi sinh lại. Thông báo phiên PHP có thể hết hạn |
| `data/tmp/`, `runtime/php-tmp/`, `data/phpmyadmin/tmp/`, vùng tạm của Windows | `storage/tmp/` theo tác vụ mới | Kiểm tra tác vụ dở trước. Không quét xóa thư mục TEMP hệ thống |
| `logs/` | `storage/logs/` | Giữ log cũ trong vùng lịch sử riêng, kiểm tra mở file PHP tại dòng lỗi sau khi đổi root |
| `localStorage` của Electron | `data/app/ui/` và SQLite `assistant_history` | Xuất `snekbox:pinned-sites` qua bản Electron hỗ trợ xuất. `snekbox:ai-history` chỉ nhập khi chọn |
| File chưa nhận diện hoặc đường dẫn lưu thủ công ngoài root | Báo cáo kiểm kê | Giữ nguyên tại nguồn, ghi rõ phần chưa sao lưu, không suy đoán quyền xóa |

### 4.2. Quy trình riêng cho database

**Phân biệt ba loại dữ liệu** — `data/<engine>/<instance>/data/` chứa toàn bộ dữ liệu vật lý của từng máy chủ. `user/sql/` và `user/exports/` chứa file do người dùng thao tác. `backups/database/` chứa dump phục hồi do ứng dụng quản lý. Metadata quản lý SnekBox nằm trong `config/` và `data/app/`. Xóa một site không đồng nghĩa được phép xóa schema hoặc datadir.

1. Khi DB cũ còn chạy, ghi engine, phiên bản, port, datadir thực tế, charset, collation, danh sách schema và bảng, view, trigger, routine, event, quyền truy cập cần giữ. Đối chiếu với `settings`, `my.ini`, manifest và đường dẫn thật. Nếu giá trị khác nhau, lấy báo cáo để giải quyết trước khi sao chép.
2. Ngừng ghi từ web, terminal, lịch và tác vụ nền. Tạo dump logic bằng công cụ tương ứng, ghi mã thoát, kích thước và checksum. Kiểm tra khôi phục trên instance cách ly. Không đưa mật khẩu vào đối số hiển thị hoặc log.
3. Dừng DB sạch, đợi process thoát và file được giải phóng. Nếu giữ nguyên bộ máy chủ và cấu hình tương thích, sao chép lạnh toàn bộ datadir cùng thành phần phụ thuộc sang đích mới. Giữ nguyên nguồn. Nếu đổi engine hoặc phiên bản chưa được kiểm chứng, tạo instance trống riêng và nhập dump đã kiểm thử, rà soát tính tương thích trước khi chuyển.
4. `instance.json` lưu engine, instance ID, phiên bản binary, đường dẫn tương đối, thời điểm tạo, trạng thái, mốc kiểm tra gần nhất. Không đổi ID theo tên folder binary. Mỗi lần chạy đối chiếu file này với cấu hình thực tế và quyền ghi.
5. Sinh `storage/runtime/<engine>/<instance>/my.ini` với `datadir` và `tmpdir` đúng. Sửa đồng thời [mysql.json](../services/mysql.json), [mariadb.json](../services/mariadb.json), [mysql.ini.tpl](../templates/mysql.ini.tpl), [my.ini.tpl](../templates/my.ini.tpl), lệnh init, client, dump, health và stop. Kết nối kiểm tra lại engine, port và datadir sau khi chạy.
6. So số schema, bảng và đối tượng đã kiểm kê, đếm bản ghi ở bảng quan trọng, thử đọc dữ liệu tiếng Việt, thêm và hoàn tác trên bảng thử, kiểm tra web, tắt mở lại hai lần. Nếu lệch thì chặn chuyển chính thức.

| Tình trạng phát hiện | Hành vi bắt buộc |
|---|---|
| Workspace mới, chưa có instance, đích trống và người dùng chọn tạo | Khóa, tạo mới một lần, kiểm tra kết nối trước khi đánh dấu sẵn sàng |
| Có dữ liệu nhưng thiếu metadata hoặc init dở | Chặn init, mở hướng dẫn nhận diện và phục hồi |
| Có metadata nhưng datadir trống, sai ổ hoặc không đọc được | Báo mất đường dẫn, giữ nguyên metadata, chặn chạy |
| Binary khác phiên bản đã ghi hoặc sai engine | Hiển thị phiên bản cần cài, yêu cầu quy trình nâng cấp riêng |
| Cổng đang thuộc DB ngoài | Hiển thị xung đột, không gửi lệnh shutdown và không tự kết nối để thao tác dữ liệu |

### 4.3. File tạm, cache và cấu hình chạy

| Vùng | Lúc tạo | Lúc được dọn |
|---|---|---|
| `storage/tmp/jobs/<id>/` | Clone SQL, tải, giải nén, backup, restore thử, deploy, SFTP, scaffold | Cuối tác vụ khi đầu ra đã xác nhận. Sau crash chỉ dọn khi đối chiếu job, khóa và nhu cầu phục hồi |
| `storage/tmp/php/<id>/uploads/` | Trước khi chạy PHP tương ứng | Khi worker đã dừng và không còn upload |
| `storage/sessions/php/<id>/` | Khi chuẩn bị PHP | Theo tuổi phiên PHP, tách khỏi nút dọn tmp chung |
| `storage/tmp/database/<engine>/<instance>/` | Trước khi chạy máy chủ | Chỉ kiểm tra khi DB dừng sạch, không can thiệp file của instance đang chạy |
| `storage/tmp/phpmyadmin/` | Khi chuẩn bị công cụ | Khi không còn phiên đang dùng |
| `storage/downloads/` | Tải gói cài | Khi gói không bị khóa và có thể lấy lại |
| `storage/cache/webview/` | Nếu cấu hình được cache WebView riêng | Chỉ dọn cache đã tách biệt. Không xóa profile chứa dữ liệu người dùng |
| `storage/runtime/` còn lại | Render cấu hình, shim terminal, ghi khóa | Tạo lại từng phần sau khi xác nhận không còn chủ sở hữu và đã giữ tùy chỉnh |
| `storage/logs/` | Khi có sự kiện | Xoay từng file theo kích thước, tuổi và giới hạn người dùng, giữ log migration khi còn lỗi |

- Đề xuất màn hình **Cài đặt → Quản lý lưu trữ** hiển thị đường dẫn thật, dung lượng, dung lượng có thể thu hồi, lý do bị khóa, lần quét gần nhất, nút mở thư mục và xem trước danh sách dọn. Quét theo yêu cầu, có hủy, tránh đếm hai lần qua junction. Không có nút dọn toàn bộ workspace.
- Đề xuất mặc định chỉ liệt kê tmp mồ côi sau 24 giờ và gói tải không dùng sau 30 ngày. Tuổi file không đủ để xác nhận được xóa. Bỏ qua file lạ, liên kết và job có trạng thái không chắc chắn. Khi thực thi kiểm tra lại từng mục và báo số byte thực thu.
- Trước khi chạy job, kiểm tra dung lượng theo từng volume cho input giải nén, file trung gian, đầu ra và bản giữ lại. File chờ công bố dùng `.part` cạnh đích để đổi tên trên cùng ổ. Khi qua ổ, sao chép, xác minh rồi mới công bố. Giữ file phục hồi nếu đích lỗi.
- PHP cần cùng cấu hình hiệu lực cho CGI, CLI và Composer. Chuyển `session.save_path` và `upload_tmp_dir` trong [php.ini.tpl](../templates/php.ini.tpl) và luồng chuẩn bị PHP. Nếu dùng INI ngoài bin, truyền vị trí rõ cho từng tiến trình, kiểm tra file INI thực nạp và extension sau restart.
- Tách giá trị người dùng sửa khỏi file sinh ra. Khi lưu từ editor, kiểm tra cú pháp bản nháp, lưu override, sinh file mới, reload và kiểm tra sức khỏe. Nếu lỗi, khôi phục cấu hình tốt gần nhất và báo dòng gây lỗi. Giữ kín `config.inc.php` có secret của phpMyAdmin.

### 4.4. Trình chuyển đổi và quay lui

1. **Kiểm kê chỉ đọc** — Đếm file, dung lượng, vùng ngoài, liên kết, quyền, cổng và công cụ thiếu. Xuất báo cáo theo từng mục gồm đường dẫn nguồn, đích, loại, số byte, trạng thái và lý do bị chặn. Không đưa nội dung bí mật vào báo cáo.
2. **Lập kế hoạch** — Chọn root mới trống ngoài cây nguồn, kiểm tra dung lượng từng ổ. Chụp mốc dữ liệu, sao lưu riêng ngoài cả hai root, thử khôi phục. Chỉ cho tiếp tục khi không còn xung đột đích. Bản backup trong cùng ổ không bảo vệ được khi mất ổ.
3. **Đóng băng** — Tạm dừng lịch, kết thúc job, chặn ghi, xuất DB, dừng dịch vụ và thoát Electron. Kiểm tra lại thay đổi so với bản kiểm kê. Ghi mốc cuối cho từng nguồn.
4. **Sao chép** — Ghi nhật ký `data/app/migrations/<id>/` tại đích, từng bước có ID, checksum, kết quả và lỗi. Nếu bị ngắt, kiểm tra lại nguồn và phần đã hoàn thành trước khi tiếp tục. Không gộp đích đã có file khác nội dung. Không sửa nguồn.
5. **Xác minh** — Chạy kiểm tra offline, sinh lại đường dẫn tuyệt đối, thử trên cổng riêng, tắt đồng bộ hosts, tin cậy CA, đăng nhập cùng Windows, deploy và lịch thật. Không để thử nghiệm ghi về site ngoài hoặc DB thật.
6. **Chuyển chính thức** — Ghi marker v2 sau khi kiểm tra thành công, mở Dashboard, xác nhận site, DB, PHP, backup, profile và lịch. Chuyển shortcut, xử lý đăng nhập tự động, bật lịch đúng một nơi. Lưu biên bản và mốc bắt đầu ghi mới.
7. **Quay lui** — Nếu chưa có ghi mới thì dừng bản mới, trả cổng, hosts, shortcut và lịch về bản cũ. Nếu đã có ghi mới thì xuất DB, so thay đổi file, cấu hình và upload, khôi phục thử vào bản sao v1, đối chiếu rồi mới mở lại Electron. Giữ cả hai bản đến khi xác nhận đủ dữ liệu. Không tự đồng bộ ngược thay đổi trên hosting.

## 5. Phân tích chức năng và tiêu chí nghiệm thu

Các mốc G0–G6 tương ứng mục 6. Mỗi dòng là một phần có thể bàn giao và kiểm thử độc lập. Các hành vi kiểm soát lỗi là yêu cầu cho bản mới, cần đối chiếu trước khi kết luận Electron đã hỗ trợ.

| Mốc | Chức năng và nguồn đối chiếu | Luồng cần giữ hoặc bổ sung | Điều kiện nghiệm thu |
|---|---|---|---|
| G1 | Cửa sổ và khay, `main.js` | Khởi động thu nhỏ, mở từ khay, đóng xuống khay, thoát hẳn, phiên thứ hai | Đóng cửa sổ giữ job, thoát xử lý job đang chạy theo lựa chọn, không nhân đôi timer |
| G1 | Dashboard, `dashboard.js`, `health.js` | Đọc snapshot site, trạng thái dịch vụ, cổng, phiên bản và cảnh báo | Phân biệt chưa cài, đã dừng, đang chuyển trạng thái, lỗi và chưa có dữ liệu |
| G1–2 | `telemetry.js`, `activity.js`, `logger.js` | CPU, RAM, ổ đĩa, port, log theo dịch vụ, lịch sử, xuất chẩn đoán | Không quét toàn bộ www mỗi nhịp, không lộ khóa hoặc nội dung .env, UI mở lại có dữ liệu mới |
| G2 | `registry.js`, `installer.js`, `template.js` | Nạp gói mặc định và tùy chỉnh, tải, xác minh, giải nén riêng, post-install, reload | Báo trùng ID, lỗi mẫu, gói hỏng, thiếu exe. Cài lỗi vẫn giữ bản đang dùng |
| G2 | `manager.js`, `ports.js` | Start, stop, restart từng dịch vụ và cả nhóm, phụ thuộc, timeout, tự khởi động lại | Dừng theo thứ tự ngược, giới hạn số lần thử lại, phân biệt cổng mở với dịch vụ sẵn sàng |
| G2 | Apache, Nginx, PHP, `vhosts.js` | Chọn PHP mặc định và từng site, render host, HTTPS, docroot, kiểm tra cấu hình | Hai site khác PHP trả về đúng phiên bản, lỗi một cấu hình không làm mất bản tốt |
| G2 | `hosts.js`, `ssl.js` | Xem trước thay đổi hosts, cấp chứng chỉ site, tin cậy CA khi được phép | Chỉ sửa vùng SnekBox, giữ mục ngoài, xử lý UAC bị từ chối, thử lại không thêm trùng |
| G2 | `php-config.js`, `tools.js` | Đọc và sửa INI, extension, chọn Node, mở Adminer, phpMyAdmin và công cụ đã cài | Đổi runtime không ghi đè cấu hình phiên bản khác, đúng cổng DB, báo thiếu công cụ |
| G3 | `sites.js`, `projects.js` | Phát hiện site, thêm đường dẫn ngoài, đổi host/PHP, clone, rename, cache, thao tác nhóm | Xem trước tác động, giữ liên kết, ghim và tùy chọn. Gỡ đăng ký giữ source và DB |
| G3 | `scaffold.js` | Chọn ZIP hoặc thư mục, preset, mẫu .env, DB và SQL, tạo project, đăng ký site | Đích tồn tại thì dừng, lỗi giữa chừng chỉ hoàn tác tài nguyên vừa tạo, báo bước cần xử lý |
| G3 | Chi tiết dự án, `php-env.js` | Đọc .env, kiểm tra yêu cầu PHP, extension, Composer, lưu tùy chọn phiên làm việc, start/reset | Báo yêu cầu thiếu trước khi chạy, reset chỉ trả thay đổi thuộc phiên, giữ thay đổi mới của người dùng |
| G3 | `php-logs.js`, `editor.js` | Liệt kê log, đọc tăng dần, phân tích file và dòng, mở editor đã chọn | Xử lý log xoay, file đã mất, đường dẫn Unicode và vị trí ngoài phạm vi site |
| G3 | `terminal.js`, `terminal-hub.js` | Terminal ngoài và trong app, tạo phiên, nhập, nhận output, đóng, lưu lệnh | Đúng cwd, PATH, PHP, Node. Gắn lại phiên còn sống khi mở UI, giới hạn bộ đệm |
| G3 | `git.js` | Status, diff, branch, checkout, commit file đã chọn, pull, push, log, clone, gitignore | Giữ thay đổi chưa commit, báo conflict và lỗi xác thực, không tự push lại |
| G3 | `database.js` | Liệt kê, kiểm tra, tạo, tạo lại, xóa, clone, so sánh, query, lịch sử | Kiểm tra đúng engine/schema, xác nhận thao tác phá hủy, giới hạn kết quả và thời gian chờ |
| G3 | Nhập, xuất SQL và thay domain | Chọn file, phạm vi xuất, preview số thay đổi, sao lưu trước ghi, thực thi và xác minh | SQL lớn chạy theo luồng, báo lỗi từng bước, hủy giữa chừng không báo thành công, kiểm tra dữ liệu có cấu trúc |
| G4 | `jobs.js` | Xếp hàng, log, tiến độ, hủy, dọn lịch sử, mở lại sau crash | Không dọn job đang chạy. Sau crash phân biệt chưa chạy với đã ghi một phần |
| G4 | `backup.js`, `backup-scheduler.js` | Chọn project, file và DB, tạo, kiểm tra, restore thử, restore thật, lịch, chạy ngay, retention | Kiểm tra cả SQL và source, lịch vẫn chạy khi ở khay, không xóa bản tốt cuối cùng khi backup lỗi |
| G4 | `ftp.js`, `sftp.js`, `deploy.js` | Profile, test kết nối, duyệt remote, tạo file/thư mục, xóa có xác nhận, chọn domain, kiểm tra remote DB | Hiện đúng host và đường dẫn trước khi ghi, giới hạn phạm vi remote, xử lý mất mạng và hủy |
| G4 | `deploy-conflicts.js` | Preview, so local với mốc và host, diff, xử lý từng xung đột, backup, upload, xác minh URL, ghi mốc mới | Host đổi sau preview thì dừng file liên quan. Chỉ cập nhật mốc cho file thành công |
| G4 | Phiên deploy, rollback và sync DB | Lịch sử, xem trước hoàn tác, kiểm tra thay đổi mới, khôi phục file, đồng bộ SQL riêng | Không gọi rollback file là phục hồi DB. Phiên dở có báo cáo file đã ghi và bước còn thiếu |
| G5 | `nasani.js` | Inspect, cấu hình, thumbs, đổi domain, validate, batch, dừng, báo cáo, so sánh, preview fix theo bản ghi, dọn upload, seed | Chạy thử trên bản sao, kiểm tra lại bản ghi trước ghi, không dọn upload khi chưa đủ phạm vi đối chiếu DB |
| G5 | `multilang.js` | Chọn kết nối, liệt kê DB, quét, xem thay đổi, thực thi, đồng bộ cấu hình | Báo riêng kết quả DB và file, quét lại sau lỗi, không thêm trùng khi chạy lại |
| G5 | `assistant.js`, `assistant-tools.js` | Cấu hình, kiểm tra kết nối, chat theo luồng, hủy, gọi công cụ, quản lý lịch sử | Chỉ cung cấp ngữ cảnh cần thiết, áp dụng cùng kiểm tra quyền như UI, yêu cầu xác nhận thao tác ghi |
| G5 | `settings.js`, `profile.js`, `main.js` | Theme, menu, editor, khởi động, profile export/preview/apply, reset module, VIP, cập nhật | Kiểm tra online, offline, hết hạn và lỗi mạng. Export bỏ bí mật, reset không tác động dữ liệu project |
| G6 | Phát hành portable | Chuẩn bị tài nguyên, runtime cần thiết, nâng cấp và quay lại bản cũ | Chạy trên máy sạch, di chuyển ổ, giữ cấu hình, không kèm dữ liệu dev hoặc công cụ cấp khóa |

### 5.1. Quy tắc vận hành chung

- **Dịch vụ** — `stopped → starting → running → stopping → stopped`. Mọi bước có thể chuyển sang `failed` với bước lỗi, log và hướng xử lý. Nếu phát hiện process ngoài, đánh dấu `external` và chặn dừng. Xác minh PID, thời điểm tạo, exe, đối số và workspace. Start All thất bại chỉ xem xét hoàn tác dịch vụ do chính lượt đó vừa bật.
- **Tác vụ** — `queued → running → succeeded / failed / cancelled / interrupted`. Lưu ID, loại, tài nguyên, mốc thời gian, bước đã hoàn thành và vị trí log đã lọc. Tách yêu cầu hủy khỏi xác nhận hủy thành công. Khi thao tác đã ghi một phần, ghi rõ dữ liệu bị ảnh hưởng và vị trí bản sao.
- **Khóa** — Sắp khóa theo thứ tự workspace, service, project, DB, remote. Job chỉ lấy phần cần dùng. Restore khóa cả project và schema đích. Deploy khóa profile cùng remote root. Chặn đổi PHP khi Composer đang chạy trên site đó. Không giữ khóa trong lúc chờ người dùng duyệt preview, kiểm tra lại phiên bản dữ liệu khi nhận duyệt.
- **Lịch** — Lưu ID lịch, múi giờ, thời điểm dự kiến, lần chạy cuối và kết quả. Khóa theo ID lịch và mốc chạy để tránh chạy hai lần sau sleep hoặc mở lại app. Khi app đã thoát hẳn, hiển thị lần bị bỏ lỡ ở lần mở sau. Chưa đưa Windows Service vào phạm vi.
- **Phục hồi** — Restore thử dùng thư mục và schema tạm riêng. Restore thật cần xác minh archive, dung lượng, backup hiện trạng và xác nhận đích. Nếu source đã thay nhưng SQL lỗi, khóa truy cập site liên quan và cho chọn phục hồi mốc trước hoặc tiếp tục sau khi xử lý. Không coi thay file và import SQL là một giao dịch nguyên tử.
- **UI** — Giữ HTML/CSS/JS và `window.api`. Đăng ký sự kiện một lần mỗi cửa sổ, lấy snapshot có số thứ tự, bỏ sự kiện cũ và đọc lại khi mất chuỗi. Khi đóng phải tháo listener. Giới hạn tần suất progress, đọc log theo trang. UI không được quyền chạy lệnh điều khiển hệ thống tùy ý.

### 5.2. Những thay đổi giao diện nên làm cùng đợt chuyển

| Vị trí | Nội dung cần hiển thị | Hành động |
|---|---|---|
| Lần mở đầu | Root hiện tại, phiên bản layout, phát hiện v1, quyền ghi, dung lượng | Tạo workspace mới, mở workspace, kiểm kê v1 |
| Dashboard | Đường dẫn workspace, dịch vụ lỗi, cổng bị chiếm, job đang chạy | Mở www, logs, backup, xem chi tiết lỗi |
| Chi tiết site | Thư mục source, document root, host, PHP web và CLI, DB liên kết | Mở editor, kiểm tra môi trường, xem log, sao lưu |
| Database | Engine, instance, phiên bản, port, datadir chỉ đọc, dung lượng, lần backup | Mở client, xuất SQL, backup, restore thử |
| Cài đặt → Quản lý lưu trữ | Nhóm dữ liệu theo mục 3, cảnh báo vùng khác ổ và file đang dùng | Xem trước dọn, đổi root qua trình chuyển dữ liệu, xuất báo cáo |
| Trung tâm tác vụ | Tác vụ đang chạy, chờ khóa, bị gián đoạn và cần xác minh | Xem log, hủy nếu được, mở bản sao hoặc hướng dẫn khôi phục |

Màn hình **Cài đặt → Quản lý lưu trữ** nhóm dung lượng theo tám vùng, tách dung lượng MySQL, MariaDB và SQLite. Hiển thị số byte có thể thu hồi riêng, kèm hành động Quét lại, Xem chi tiết và Dọn dẹp. Tính cả root ngoài ổ, ghi rõ vùng chưa quét được. Chỉ cho dọn theo mục 4.3.

Mở rộng danh sách khóa hợp lệ của `openPath` cho `database`, `tmp`, `config`, `reports`, `sqlExports`. Giữ `root`, `logs`, `www`, `downloads`, `backups`, `sqlSamples`. Đề xuất API mới `storageOverview`, `cleanupPreview`, `cleanupApply`, `migrationInspect`, `migrationPlan`, `migrationRun`, `migrationStatus`. Lệnh áp dụng nhận ID kế hoạch đã duyệt, không nhận danh sách đường dẫn xóa tự do. Các API mới nằm ngoài số đếm phụ lục.

## 6. Lộ trình triển khai

### Giai đoạn 0 · Chốt bản đối chiếu

- [ ] Ghi lại kết quả `npm test`, các lỗi có sẵn và số đo Electron ở mục 2. Giữ bản portable tương ứng để kiểm tra quay lui.
- [ ] Bổ sung vào phụ lục A và B hợp đồng từng hàm `window.api` với tham số, kết quả, lỗi, sự kiện, cách hủy đăng ký và bài kiểm thử. Đối chiếu cả handler trong `main.js` và `core/ipc-extra.js`.
- [ ] Kiểm tra Rust, Cargo, bộ công cụ biên dịch Windows và WebView2 trên máy phát triển. Chốt phiên bản Tauri 2 và khóa phụ thuộc khi dựng bản thử.

**Hoàn thành khi** có bộ dữ liệu thử, báo cáo bản gốc và danh sách chức năng cần giữ.

### Giai đoạn 1 · Thử nghiệm Dashboard và khay hệ thống

- [ ] Tạo Cargo Workspace và `apps/desktop/src-tauri/` theo mục 3.2 cùng lệnh chạy riêng. Giữ nguyên `npm start` và quy trình đóng gói Electron.
- [ ] Đọc cấu hình và danh sách dịch vụ từ bản sao. Triển khai các hàm chỉ đọc cần cho Dashboard, gồm `state`, `health` và cập nhật trạng thái. Khóa các nút chưa hỗ trợ.
- [ ] Thử khởi động vào khay, mở lại, đóng cửa sổ, thoát hẳn và mở ứng dụng lần hai. Kiểm tra không nhân đôi bộ hẹn giờ hoặc trình lắng nghe.
- [ ] Đo hai bản với cùng Dashboard và cùng khối lượng công việc nền. Đánh dấu kịch bản chưa tương đương và đo lại sau khi chuyển đủ chức năng.

**Điểm quyết định** — Chỉ sang giai đoạn 2 khi các chỉ số có thể so sánh ở mục 1 đạt yêu cầu. Nếu chưa đạt, ghi nguyên nhân và kết quả đo lại.

### Giai đoạn 2 · Quản lý dịch vụ và môi trường PHP

- [ ] Kiểm thử bộ chuyển JSON sang từng file site và SQLite theo mục 3.5–3.6 trên fixture. Chỉ bật ghi khi đã kiểm tra phục hồi và đo lại hiệu năng.
- [ ] Chuyển `paths`, `settings`, `registry`, `manager`, `ports`, `health`, `installer`, `logger` và `telemetry`. Kiểm tra thứ tự phụ thuộc, xung đột cổng và khởi động lại khi dịch vụ lỗi.
- [ ] Chuyển cấu hình PHP, môi trường từng site, Apache, virtual host, hosts và SSL. Tách thao tác cần UAC, kiểm thử khi người dùng từ chối.
- [ ] Xác thực quyền sở hữu tiến trình trước khi dừng hoặc dọn tiến trình cũ. Thử PID được tái sử dụng, hai bản MySQL và trường hợp app bị đóng đột ngột.

**Hoàn thành khi** có thể bật, tắt, khởi động lại nhóm dịch vụ nhiều lần, giữ đúng PHP của từng site và không dừng nhầm tiến trình ngoài SnekBox.

### Giai đoạn 3 · Dự án và công cụ làm việc

- [ ] Chuyển quản lý site, tạo dự án, mẫu, junction, cấu hình môi trường, Git, editor, terminal, nhật ký PHP và công cụ đi kèm.
- [ ] Chuyển quản lý DB, nhập và xuất SQL, lịch sử thao tác. Đọc ghi theo luồng để giới hạn RAM khi xử lý tệp lớn.
- [ ] Kiểm tra đường dẫn có dấu, khoảng trắng, đổi ổ đĩa, hủy thao tác và mở đúng file tại dòng gây lỗi. Kiểm tra phiên terminal khi đóng và mở lại cửa sổ.

**Hoàn thành khi** tạo được dự án thử, chạy đúng PHP, nhập và xuất lại DB, xem log và mở đúng vị trí lỗi như bản cũ.

### Giai đoạn 4 · Tác vụ nền, sao lưu và triển khai

- [ ] Chuyển hàng đợi, lịch sao lưu, giới hạn số bản lưu, kiểm tra toàn vẹn và phục hồi thử. Chạy lịch khi không mở cửa sổ.
- [ ] Chuyển FTP, SFTP, so sánh thay đổi trên host, sao lưu trước khi ghi và khôi phục file. Chỉ kiểm thử trên máy chủ thử nghiệm.
- [ ] Mô phỏng mất mạng, hết dung lượng, dừng giữa chừng và mở lại sau sự cố. Không tự chạy lại thao tác ghi dở dang lên host.
- [ ] Đối chiếu trường hợp file trên host thay đổi sau khi xem trước. Giữ giới hạn hiện tại của rollback file, không tự hoàn tác DB.

**Hoàn thành khi** khôi phục thành công trên dữ liệu thử, không chạy trùng lịch, không ghi đè thay đổi ngoài dự kiến và không lộ bí mật trong log.

### Giai đoạn 5 · Hoàn thiện tương thích

- [ ] Chuyển Nasani, đa ngôn ngữ, trợ lý, công cụ trợ lý, hồ sơ cấu hình, lịch sử hoạt động, thiết lập và xác thực VIP. Kiểm tra với dữ liệu thử hợp lệ.
- [ ] Đối chiếu đủ từng dòng trong bảng `window.api`. Kiểm tra cả trường hợp lỗi, hủy, mất quyền truy cập và mở lại UI.
- [ ] Chỉ cấp cho giao diện các lệnh cần thiết. Kiểm tra đường dẫn, tham số tiến trình và quyền thao tác ở backend.
- [ ] Chạy `npm test`, `cargo test --workspace --locked` và các luồng giao diện trên bản đóng gói. So sánh với bản đối chiếu giai đoạn 0.

**Hoàn thành khi** mọi chức năng có kết quả đối chiếu, mọi khác biệt đã được xử lý hoặc ghi nhận để quyết định trước phát hành.

### Giai đoạn 6 · Bản portable và phát hành thử

- [ ] Kiểm tra trên máy Windows sạch, tài khoản thường, có và thiếu WebView2, có và không có mạng. Chuẩn bị thông báo và phương án cài runtime khi thiếu.
- [ ] Thử di chuyển thư mục, chạy từ ổ khác và xử lý thư mục không có quyền ghi. Kiểm tra cơ chế ngăn hai bản cùng quản lý một thư mục dữ liệu.
- [ ] Chạy liên tục 8 giờ với dịch vụ, log và lịch sao lưu. Đo lại toàn bộ mục 2 trên bản đầy đủ, kiểm tra RAM, CPU, tiến trình sót và tác vụ bị lặp.
- [ ] Diễn tập chuyển bản và quay lui theo mục 4 và 7. Phát hành thử riêng trước khi thay thế bản chính.

**Hoàn thành khi** đạt toàn bộ tiêu chí mục 1 trên bản đầy đủ và có biên bản phục hồi thành công.

## 7. Bảo toàn dữ liệu và quay lại Electron

1. **Trước khi chuyển**, đợi hàng đợi rảnh, xuất DB khi dịch vụ còn hoạt động, kiểm tra phục hồi thử, sau đó thoát hẳn Electron. Sao lưu dữ liệu, cấu hình, mã nguồn và thư mục dữ liệu DB khi DB đã dừng. Ghi lại phiên bản dịch vụ và vị trí thật của các junction.
2. **Khi thử nghiệm**, dùng thư mục riêng và xác minh junction, đường dẫn tuyệt đối, cổng, tên miền và lịch tác vụ không trỏ về môi trường đang dùng. Không cho hai bản ghi chung dữ liệu.
3. **Với cấu hình**, giữ nguyên tên trường và các trường lạ trong JSON. Ghi qua file tạm, kiểm tra đọc lại trước khi thay thế. Không dùng lại PID từ bản sao cũ.
4. **Với mật khẩu deploy**, `core/deploy.js` dùng Electron `safeStorage` cho giá trị `enc:`. Kiểm tra khả năng tương thích bằng tài khoản thử. Nếu không đọc được, giữ nguyên dữ liệu cũ và yêu cầu nhập lại trên bản mới. Không xuất mật khẩu ra file văn bản hoặc log.
5. **Với dữ liệu giao diện**, danh sách site ghim và lịch sử trợ lý nằm trong `localStorage`. Chuẩn bị cách chuyển danh sách ghim. Chỉ chuyển lịch sử trò chuyện khi người dùng chọn.
6. **Khi cần quay lại**, dừng tác vụ và dịch vụ bản mới, lưu riêng mọi thay đổi phát sinh sau thời điểm chuyển. Đối chiếu và chuyển lại dữ liệu mới cần giữ trước khi mở Electron. Chỉ khôi phục bản sao cũ sau khi xác nhận không làm mất thay đổi. Kiểm tra site, DB, PHP, lịch sao lưu và thông tin kết nối.

## 8. Công việc đầu tiên

Mốc đầu tiên cần bàn giao gồm báo cáo RAM của Electron, bảng ánh xạ `window.api` và bản thử Dashboard chạy từ khay. Dùng kết quả này để ước lượng thời gian cho từng nhóm module và quyết định có tiếp tục chuyển toàn bộ ứng dụng hay không.

| Thứ tự | Đầu việc có thể giao riêng | Phụ thuộc | Bằng chứng hoàn thành |
|---|---|---|---|
| 01 | Chốt tag Electron, đưa test đã rà soát vào Git, ghi danh sách ca và lỗi nền | Không | Clone sạch thực thi đúng số ca |
| 02 | Tạo fixture v1 tối giản và đầy đủ, đường dẫn ngoài, DB thử, file hỏng, log và profile giả | 01 | Có thể tạo lại và xóa riêng môi trường thử |
| 03 | Ghi mẫu input, output, lỗi cho từng kênh IPC và trình tự sự kiện | 02 | Mỗi dòng phụ lục gắn với test hoặc ghi rõ chưa hỗ trợ |
| 04 | Đo Electron theo mục 2, tách app khỏi dịch vụ | 02 | Số đo thô, trung vị, thông tin máy |
| 05 | Dựng shell Tauri, adapter và bộ đọc v1 chỉ đọc, thử khay | 03 | Dashboard dùng cùng fixture, source không đổi |
| 06 | Đo lại, lập biên bản tiếp tục hoặc dừng | 04–05 | Đủ số liệu có thể so sánh |
| 07 | Xây Paths v2, khóa, JSON từng site, kiểm kê và thử nhập SQLite trên bản sao | 06 đạt | Chạy hai lần cùng kết quả, không ghi vào nguồn |
| 08 | Chạy một luồng hoàn chỉnh trên bản sao từ khởi động DB, Apache, PHP đến mở site và dừng sạch | 07 | Kiểm tra đúng datadir, docroot, INI, PID, log |
| 09 | Hoàn thiện từng nhóm G3–G5, chuyển thử toàn bộ và diễn tập quay lui | 08 | Báo cáo chức năng, dữ liệu, ngoại lệ |
| 10 | Đóng gói thử và kiểm tra G6 | 09 | Biên bản phát hành hoặc danh sách lỗi chặn |

Nền tảng job, sự kiện và khóa phải có ở bước 07 trước khi triển khai ghi dữ liệu. G4 hoàn thiện giao diện hàng đợi, hủy và phục hồi. Không chốt thời gian chuyển toàn bộ trước khi đo bước 06 và xác định độ lệch của các hợp đồng IPC.

## 9. Ma trận kiểm thử phát hành

| Mã | Dữ liệu và cách thử | Kết quả phải chứng minh |
|---|---|---|
| FS01 | Root có dấu và khoảng trắng, đổi ổ, chạy exe qua shortcut với cwd khác | Tất cả đường dẫn nội bộ đổi theo root, tham chiếu ngoài được kiểm tra lại |
| FS02 | Junction từ tmp sang www, ZIP có đường dẫn ra ngoài, root trùng | Từ chối thao tác, checksum file bảo vệ giữ nguyên |
| FS03 | Đang backup thì bấm dọn, mất quyền ghi, đầy ổ giữa lúc tạo ZIP | Không mất job đang chạy, không công bố ZIP lỗi, không xóa bản trước |
| MIG01 | Dừng sau từng bước migration, khởi động lại, nguồn có file thay đổi | Phát hiện khác biệt, không nhân đôi bản ghi, không ghi đè im lặng |
| MIG02 | Cấu hình hỏng, trường lạ, site ngoài, thiếu ổ, profile không mở được | Cho xem báo cáo riêng từng mục, dữ liệu nguồn không đổi |
| MIG03 | Tách site, đổi tên, cấu hình lỗi một site, nhập SQLite hai lần rồi xuất về v1 | Không trùng ID hoặc lịch, các site khác vẫn mở, khôi phục được cấu hình và lịch sử |
| REL02 | Cập nhật exe và core, so bảy vùng còn lại cùng snekbox.json trước lần chạy đầu | Không ghi đè file người dùng, mẫu tùy chỉnh hoặc dữ liệu DB |
| DB01 | Hai engine cùng khai báo cổng 3306, instance có dữ liệu thiếu marker | Chặn init và thao tác nhầm máy chủ |
| DB02 | Dump lớn, import bị hủy, khôi phục trên schema thử | RAM có giới hạn, báo trạng thái chính xác, kiểm chứng dữ liệu |
| WEB01 | Hai PHP, HTTPS, từ chối UAC, đổi editor, log xoay | Site đúng PHP, mở đúng file và dòng, hosts ngoài phạm vi giữ nguyên |
| JOB01 | Sleep qua lịch, đóng UI, mở lại nhiều lần, thoát giữa restore | Một lần chạy mỗi mốc, không nhân listener, chỉ rõ bước dở |
| DEP01 | Host thử đổi file giữa preview và upload, mất mạng, rollback | Chặn xung đột, không tự ghi lại, giữ mốc DB độc lập |
| SEC01 | Quét log, profile xuất, lỗi IPC, gói chẩn đoán, ZIP phát hành với bí mật thử | Không có giá trị thử bị lộ ngoài vùng lưu dự kiến |
| REL01 | Máy sạch, ngoại tuyến, thiếu WebView2, chạy 8 giờ, quay về v1 sau phát sinh upload và bản ghi DB | Có phương án khởi động, số đo đạt mục 1 và giữ được dữ liệu mới |

**Điều kiện dừng phát hành** — Có sai lệch dữ liệu chưa giải thích, init nhầm, dừng nhầm process, mất backup, rò bí mật, thao tác ghi tự lặp hoặc chưa diễn tập quay lui thành công. Mỗi lần thử lưu phiên bản, fixture, bước tái hiện, mong đợi, kết quả, log đã lọc và người xác nhận.

## Phụ lục A. Kiểm kê 170 hàm gọi

Trích từ [preload.js](../preload.js) và đối chiếu khai báo handler trong [main.js](../main.js) cùng [core/ipc-extra.js](../core/ipc-extra.js) tại mốc khảo sát. Số dòng dùng để tìm nhanh. Đây là đối chiếu tĩnh, chưa kiểm chứng dữ liệu trả về khi chạy. Tên Rust đề xuất chuyển camelCase sang snake_case. Adapter giữ tên JS, thứ tự tham số và dạng payload cũ.

Quy ước hiện tại của `respond` là `{ ok: true, data }` hoặc `{ ok: false, error }`. Kiểm tra riêng trường hợp hộp thoại bị hủy, kết quả rỗng và lỗi từ backend. Mỗi test hợp đồng lưu input, payload, kết quả thành công, lỗi, quyền, sự kiện, tác dụng ghi và cách hoàn tác. Ký hiệu — là không truyền payload.

| # | window.api | Kênh Electron | Payload | Handler cũ | Lệnh Rust dự kiến |
|---:|---|---|---|---|---|
| 1 | `state()` | `state` | — | `main.js:409` | `state` |
| 2 | `health()` | `health` | — | `main.js:410` | `health` |
| 3 | `reloadRegistry()` | `registry:reload` | — | `main.js:411` | `reload_registry` |
| 4 | `exportProfile()` | `profile:export` | — | `main.js:412` | `export_profile` |
| 5 | `previewProfile()` | `profile:preview` | — | `main.js:418` | `preview_profile` |
| 6 | `applyProfile(approved)` | `profile:apply` | `{ approved }` | `main.js:419` | `apply_profile` |
| 7 | `start(id)` | `start` | `{ id }` | `main.js:420` | `start` |
| 8 | `stop(id)` | `stop` | `{ id }` | `main.js:420` | `stop` |
| 9 | `restart(id)` | `restart` | `{ id }` | `main.js:420` | `restart` |
| 10 | `startAll()` | `startAll` | — | `main.js:426` | `start_all` |
| 11 | `stopAll()` | `stopAll` | — | `main.js:427` | `stop_all` |
| 12 | `logs(id, count)` | `logs` | `{ id, count }` | `main.js:429` | `logs` |
| 13 | `clearLogs(id)` | `logs:clear` | `{ id }` | `main.js:434` | `clear_logs` |
| 14 | `install(id, url)` | `install` | `{ id, url }` | `main.js:428` | `install` |
| 15 | `setSettings(value)` | `settings:set` | `value` | `main.js:440` | `set_settings` |
| 16 | `resetModule(mod)` | `settings:resetModule` | `{ module: mod }` | `ipc-extra.js:164` | `reset_module` |
| 17 | `exportDiagnostics()` | `diagnostics:export` | — | `ipc-extra.js:143` | `export_diagnostics` |
| 18 | `sites()` | `sites:list` | — | `main.js:483` | `sites` |
| 19 | `pickZip()` | `dialog:pickZip` | — | `main.js:484` | `pick_zip` |
| 20 | `pickFolder()` | `dialog:pickFolder` | — | `main.js:488` | `pick_folder` |
| 21 | `pickSql()` | `dialog:pickSql` | — | `main.js:549` | `pick_sql` |
| 22 | `scaffoldInfo()` | `scaffold:info` | — | `main.js:553` | `scaffold_info` |
| 23 | `scaffoldEnvTemplate(sourcePath)` | `scaffold:envTemplate` | `sourcePath` | `main.js:565` | `scaffold_env_template` |
| 24 | `scaffoldCreate(value)` | `scaffold:create` | `value` | `main.js:566` | `scaffold_create` |
| 25 | `presetsList()` | `presets:list` | — | `ipc-extra.js:293` | `presets_list` |
| 26 | `presetsSave(value)` | `presets:save` | `value` | `ipc-extra.js:294` | `presets_save` |
| 27 | `presetsRemove(id)` | `presets:remove` | `id` | `ipc-extra.js:295` | `presets_remove` |
| 28 | `createSite(value)` | `sites:create` | `value` | `main.js:498` | `create_site` |
| 29 | `setSite(value)` | `sites:set` | `value` | `main.js:598` | `set_site` |
| 30 | `removeSite(name)` | `sites:remove` | `name` | `main.js:534` | `remove_site` |
| 31 | `clearSiteCache(name)` | `sites:clearCache` | `name` | `main.js:544` | `clear_site_cache` |
| 32 | `projectDetail(name)` | `project:detail` | `{ name }` | `ipc-extra.js:184` | `project_detail` |
| 33 | `projectEnvRead(name)` | `project:env:read` | `{ name }` | `ipc-extra.js:205` | `project_env_read` |
| 34 | `projectEnvWrite(name, content)` | `project:env:write` | `{ name, content }` | `ipc-extra.js:210` | `project_env_write` |
| 35 | `projectClone(value)` | `project:clone` | `value` | `ipc-extra.js:218` | `project_clone` |
| 36 | `projectRename(value)` | `project:rename` | `value` | `ipc-extra.js:236` | `project_rename` |
| 37 | `projectComposer(name, args)` | `project:composer` | `{ name, args }` | `ipc-extra.js:250` | `project_composer` |
| 38 | `projectMarkOpened(name)` | `project:markOpened` | `{ name }` | `ipc-extra.js:258` | `project_mark_opened` |
| 39 | `projectBulkAction(value)` | `project:bulkAction` | `value` | `ipc-extra.js:263` | `project_bulk_action` |
| 40 | `projectPhpEnvInspect(name)` | `project:phpEnv:inspect` | `{ name }` | `ipc-extra.js:1114` | `project_php_env_inspect` |
| 41 | `projectPhpEnvEnableExt(value)` | `project:phpEnv:enableExt` | `value` | `ipc-extra.js:1129` | `project_php_env_enable_ext` |
| 42 | `projectWorkspacePrefsGet(name)` | `project:workspace:prefsGet` | `{ name }` | `ipc-extra.js:1155` | `project_workspace_prefs_get` |
| 43 | `projectWorkspacePrefsSet(value)` | `project:workspace:prefsSet` | `value` | `ipc-extra.js:1160` | `project_workspace_prefs_set` |
| 44 | `projectWorkspaceStart(value)` | `project:workspace:start` | `value` | `ipc-extra.js:1174` | `project_workspace_start` |
| 45 | `projectWorkspaceReset(sessionId)` | `project:workspace:reset` | `{ sessionId }` | `ipc-extra.js:1169` | `project_workspace_reset` |
| 46 | `projectLogsSnapshot(name)` | `project:logs:snapshot` | `{ name }` | `ipc-extra.js:1231` | `project_logs_snapshot` |
| 47 | `projectLogsRead(value)` | `project:logs:read` | `value` | `ipc-extra.js:1242` | `project_logs_read` |
| 48 | `projectLogsOpenLocation(value)` | `project:logs:openLocation` | `value` | `ipc-extra.js:1256` | `project_logs_open_location` |
| 49 | `trustCA()` | `ssl:trust` | — | `main.js:599` | `trust_ca` |
| 50 | `syncHosts()` | `hosts:sync` | — | `main.js:600` | `sync_hosts` |
| 51 | `openUrl(url)` | `open:url` | `url` | `main.js:601` | `open_url` |
| 52 | `openPath(key)` | `open:path` | `key` | `main.js:602` | `open_path` |
| 53 | `openExternalPath(filePath)` | `open:externalPath` | `filePath` | `ipc-extra.js:1262` | `open_external_path` |
| 54 | `openConfig(key)` | `open:config` | `key` | `main.js:607` | `open_config` |
| 55 | `openSite(name)` | `open:site` | `name` | `main.js:620` | `open_site` |
| 56 | `openEditor(name)` | `open:editor` | `name` | `main.js:619` | `open_editor` |
| 57 | `openTerminal(name)` | `terminal:open` | `name` | `main.js:624` | `open_terminal` |
| 58 | `telemetrySystem()` | `telemetry:system` | — | `ipc-extra.js:64` | `telemetry_system` |
| 59 | `telemetryServices()` | `telemetry:services` | — | `ipc-extra.js:66` | `telemetry_services` |
| 60 | `telemetryStorage(force)` | `telemetry:storage` | `{ force }` | `ipc-extra.js:87` | `telemetry_storage` |
| 61 | `telemetryPorts()` | `telemetry:ports` | — | `ipc-extra.js:89` | `telemetry_ports` |
| 62 | `activityList(limit)` | `activity:list` | `{ limit }` | `ipc-extra.js:102` | `activity_list` |
| 63 | `activityClear()` | `activity:clear` | — | `ipc-extra.js:103` | `activity_clear` |
| 64 | `phpExtensionsList(phpId)` | `php:extensions:list` | `{ phpId }` | `ipc-extra.js:105` | `php_extensions_list` |
| 65 | `phpExtensionsSet(phpId, name, enabled)` | `php:extensions:set` | `{ phpId, name, enabled }` | `ipc-extra.js:110` | `php_extensions_set` |
| 66 | `configRead(key)` | `config:read` | `{ key }` | `ipc-extra.js:118` | `config_read` |
| 67 | `configWrite(key, content)` | `config:write` | `{ key, content }` | `ipc-extra.js:125` | `config_write` |
| 68 | `nodeVersions()` | `node:versions` | — | `ipc-extra.js:134` | `node_versions` |
| 69 | `databases()` | `database:list` | — | `main.js:625` | `databases` |
| 70 | `databasesDetailed()` | `database:listDetailed` | — | `ipc-extra.js:297` | `databases_detailed` |
| 71 | `databaseExists(name)` | `database:exists` | `{ name }` | `main.js:626` | `database_exists` |
| 72 | `createDatabase(name)` | `database:create` | `{ name }` | `main.js:627` | `create_database` |
| 73 | `recreateDatabase(name)` | `database:recreate` | `{ name }` | `main.js:628` | `recreate_database` |
| 74 | `dropDatabase(name, confirmation)` | `database:drop` | `{ name, confirmation }` | `main.js:629` | `drop_database` |
| 75 | `cloneDatabase(source, target)` | `database:clone` | `{ source, target }` | `ipc-extra.js:299` | `clone_database` |
| 76 | `exportDatabase(name, mode)` | `database:export` | `{ name, mode }` | `ipc-extra.js:307` | `export_database` |
| 77 | `queryDatabase(name, sql, allowWrite)` | `database:query` | `{ name, sql, allowWrite }` | `ipc-extra.js:318` | `query_database` |
| 78 | `compareDatabases(dbA, dbB)` | `database:compare` | `{ dbA, dbB }` | `ipc-extra.js:323` | `compare_databases` |
| 79 | `replaceDomainPreview(name, oldDomain, newDomain)` | `database:replacePreview` | `{ name, oldDomain, newDomain }` | `ipc-extra.js:328` | `replace_domain_preview` |
| 80 | `replaceDomainExecute(name, oldDomain, newDomain, backupFirst)` | `database:replaceExecute` | `{ name, oldDomain, newDomain, backupFirst }` | `ipc-extra.js:333` | `replace_domain_execute` |
| 81 | `backupDatabase(name)` | `database:backup` | `{ name }` | `main.js:630` | `backup_database` |
| 82 | `restoreDatabase(name)` | `database:restore` | `{ name }` | `main.js:635` | `restore_database` |
| 83 | `restoreDatabaseFile(name, filePath, backupFirst)` | `database:restoreFile` | `{ name, filePath, backupFirst }` | `ipc-extra.js:346` | `restore_database_file` |
| 84 | `databaseHistory(limit)` | `database:history` | `{ limit }` | `ipc-extra.js:364` | `database_history` |
| 85 | `backupList()` | `backup:list` | — | `ipc-extra.js:366` | `backup_list` |
| 86 | `backupCreate(value)` | `backup:create` | `value` | `ipc-extra.js:368` | `backup_create` |
| 87 | `backupVerify(id)` | `backup:verify` | `{ id }` | `ipc-extra.js:407` | `backup_verify` |
| 88 | `backupTestRestore(id, requireDb)` | `backup:testRestore` | `{ id, requireDb }` | `ipc-extra.js:409` | `backup_test_restore` |
| 89 | `backupRestore(value)` | `backup:restore` | `value` | `ipc-extra.js:445` | `backup_restore` |
| 90 | `backupDelete(id)` | `backup:delete` | `{ id }` | `ipc-extra.js:464` | `backup_delete` |
| 91 | `backupScheduleGet()` | `backup:schedule:get` | — | `ipc-extra.js:471` | `backup_schedule_get` |
| 92 | `backupScheduleSet(value)` | `backup:schedule:set` | `value` | `ipc-extra.js:472` | `backup_schedule_set` |
| 93 | `backupScheduleRunNow(project)` | `backup:schedule:runNow` | `{ project }` | `ipc-extra.js:478` | `backup_schedule_run_now` |
| 94 | `jobsList()` | `jobs:list` | — | `main.js:811` | `jobs_list` |
| 95 | `jobsLogs(id)` | `jobs:logs` | `{ id }` | `main.js:812` | `jobs_logs` |
| 96 | `jobsCancel(id)` | `jobs:cancel` | `{ id }` | `main.js:816` | `jobs_cancel` |
| 97 | `jobsClear()` | `jobs:clear` | — | `main.js:821` | `jobs_clear` |
| 98 | `nasaniInspect(name)` | `nasani:inspect` | `{ name }` | `ipc-extra.js:485` | `nasani_inspect` |
| 99 | `nasaniClearThumbs(name, subfolder)` | `nasani:clearThumbs` | `{ name, subfolder }` | `ipc-extra.js:490` | `nasani_clear_thumbs` |
| 100 | `nasaniSwitchDomain(value)` | `nasani:switchDomain` | `value` | `ipc-extra.js:498` | `nasani_switch_domain` |
| 101 | `nasaniConfigsList(name)` | `nasani:configs:list` | `{ name }` | `ipc-extra.js:506` | `nasani_configs_list` |
| 102 | `nasaniConfigsRead(name, file)` | `nasani:configs:read` | `{ name, file }` | `ipc-extra.js:511` | `nasani_configs_read` |
| 103 | `nasaniConfigsWrite(name, file, content)` | `nasani:configs:write` | `{ name, file, content }` | `ipc-extra.js:517` | `nasani_configs_write` |
| 104 | `nasaniValidate(name, dbName)` | `nasani:validate` | `{ name, dbName }` | `ipc-extra.js:527` | `nasani_validate` |
| 105 | `nasaniBatchPrepare(names)` | `nasani:batchPrepare` | `{ names }` | `ipc-extra.js:548` | `nasani_batch_prepare` |
| 106 | `nasaniBatchStart(names)` | `nasani:batchStart` | `{ names }` | `ipc-extra.js:558` | `nasani_batch_start` |
| 107 | `nasaniBatchStop()` | `nasani:batchStop` | — | `ipc-extra.js:659` | `nasani_batch_stop` |
| 108 | `nasaniBatchStatus()` | `nasani:batchStatus` | — | `ipc-extra.js:676` | `nasani_batch_status` |
| 109 | `nasaniReportsList(filter)` | `nasani:reports:list` | `filter` | `ipc-extra.js:678` | `nasani_reports_list` |
| 110 | `nasaniReportsGet(scanId)` | `nasani:reports:get` | `{ scanId }` | `ipc-extra.js:686` | `nasani_reports_get` |
| 111 | `nasaniReportsCompare(baseScanId, targetScanId)` | `nasani:reports:compare` | `{ baseScanId, targetScanId }` | `ipc-extra.js:691` | `nasani_reports_compare` |
| 112 | `nasaniFixPreview(name, dbName)` | `nasani:fixPreview` | `{ name, dbName }` | `ipc-extra.js:698` | `nasani_fix_preview` |
| 113 | `nasaniFixPreviewRecords(payload)` | `nasani:fixPreviewRecords` | `payload` | `ipc-extra.js:712` | `nasani_fix_preview_records` |
| 114 | `nasaniFixApply(name, dbName, fixIds)` | `nasani:fixApply` | `{ name, dbName, fixIds }` | `ipc-extra.js:756` | `nasani_fix_apply` |
| 115 | `nasaniFixApplyRecords(payload)` | `nasani:fixApplyRecords` | `payload` | `ipc-extra.js:770` | `nasani_fix_apply_records` |
| 116 | `nasaniCleanUploads(name, files, dbCoverage)` | `nasani:cleanUploads` | `{ name, files, dbCoverage }` | `ipc-extra.js:819` | `nasani_clean_uploads` |
| 117 | `nasaniExportReport(report, format, diff)` | `nasani:exportReport` | `{ report, format, diff }` | `ipc-extra.js:835` | `nasani_export_report` |
| 118 | `nasaniSeedRun(value)` | `nasani:seedRun` | `value` | `ipc-extra.js:852` | `nasani_seed_run` |
| 119 | `multilangDatabases(conn)` | `multilang:databases` | `conn` | `main.js:641` | `multilang_databases` |
| 120 | `multilangScan(value)` | `multilang:scan` | `value` | `main.js:648` | `multilang_scan` |
| 121 | `multilangExecute(value)` | `multilang:execute` | `value` | `main.js:663` | `multilang_execute` |
| 122 | `multilangSyncConfig(value)` | `multilang:syncConfig` | `value` | `main.js:779` | `multilang_sync_config` |
| 123 | `assistantConfigGet()` | `assistant:config:get` | — | `main.js:677` | `assistant_config_get` |
| 124 | `assistantConfigSet(value)` | `assistant:config:set` | `value` | `main.js:682` | `assistant_config_set` |
| 125 | `assistantConfigTest(value)` | `assistant:config:test` | `value` | `main.js:695` | `assistant_config_test` |
| 126 | `assistantChat(value)` | `assistant:chat` | `value` | `main.js:714` | `assistant_chat` |
| 127 | `assistantAbort()` | `assistant:abort` | — | `main.js:706` | `assistant_abort` |
| 128 | `deployProfilesList()` | `deploy:profiles:list` | — | `main.js:791` | `deploy_profiles_list` |
| 129 | `deployProfilesSave(value)` | `deploy:profiles:save` | `value` | `main.js:792` | `deploy_profiles_save` |
| 130 | `deployProfilesRemove(id)` | `deploy:profiles:remove` | `id` | `main.js:793` | `deploy_profiles_remove` |
| 131 | `deployMeta(directory)` | `deploy:meta` | `{ directory }` | `main.js:794` | `deploy_meta` |
| 132 | `deployPreview(value)` | `deploy:preview` | `value` | `main.js:800` | `deploy_preview` |
| 133 | `deployPrecheck(value)` | `deploy:precheck` | `value` | `ipc-extra.js:868` | `deploy_precheck` |
| 134 | `deployCompare(value)` | `deploy:compare` | `value` | `ipc-extra.js:893` | `deploy_compare` |
| 135 | `deployCompareLive(value)` | `deploy:compareLive` | `value` | `ipc-extra.js:906` | `deploy_compare_live` |
| 136 | `deployInspectConflicts(value)` | `deploy:inspectConflicts` | `value` | `ipc-extra.js:923` | `deploy_inspect_conflicts` |
| 137 | `deployConflictDiff(previewId, relPath)` | `deploy:conflictDiff` | `{ previewId, relPath }` | `ipc-extra.js:940` | `deploy_conflict_diff` |
| 138 | `deployHistory()` | `deploy:history` | — | `ipc-extra.js:946` | `deploy_history` |
| 139 | `deployBackupsClear()` | `deploy:backups:clear` | — | `ipc-extra.js:951` | `deploy_backups_clear` |
| 140 | `deployRollbackPreview(value)` | `deploy:rollback:preview` | `value` | `ipc-extra.js:958` | `deploy_rollback_preview` |
| 141 | `deployRollback(value)` | `deploy:rollback` | `value` | `ipc-extra.js:968` | `deploy_rollback` |
| 142 | `deployVerifyUrl(url)` | `deploy:verifyUrl` | `{ url }` | `ipc-extra.js:1010` | `deploy_verify_url` |
| 143 | `deploySessions()` | `deploy:sessions` | — | `ipc-extra.js:1015` | `deploy_sessions` |
| 144 | `deployAbort()` | `deploy:abort` | — | `main.js:822` | `deploy_abort` |
| 145 | `deployTest(ftpConfig)` | `deploy:test` | `ftpConfig` | `main.js:837` | `deploy_test` |
| 146 | `deployCheckRemoteDb(value)` | `deploy:checkRemoteDb` | `value` | `main.js:838` | `deploy_check_remote_db` |
| 147 | `deployRemoteList(ftpConfig, remoteDir)` | `deploy:remote:list` | `{ ftpConfig, remoteDir }` | `main.js:851` | `deploy_remote_list` |
| 148 | `deployRemoteScanDomains(ftpConfig)` | `deploy:remote:scanDomains` | `{ ftpConfig }` | `main.js:856` | `deploy_remote_scan_domains` |
| 149 | `deployRemoteMkdir(ftpConfig, parentDir, name)` | `deploy:remote:mkdir` | `{ ftpConfig, parentDir, name }` | `main.js:861` | `deploy_remote_mkdir` |
| 150 | `deployRemoteMkfile(ftpConfig, parentDir, name, content)` | `deploy:remote:mkfile` | `{ ftpConfig, parentDir, name, content }` | `main.js:866` | `deploy_remote_mkfile` |
| 151 | `deployRemoteDelete(ftpConfig, remotePath, isDirectory)` | `deploy:remote:delete` | `{ ftpConfig, remotePath, isDirectory }` | `main.js:871` | `deploy_remote_delete` |
| 152 | `deployRun(value)` | `deploy:run` | `value` | `main.js:876` | `deploy_run` |
| 153 | `deploySyncDb(value)` | `deploy:syncDb` | `value` | `main.js:998` | `deploy_sync_db` |
| 154 | `termCreate(value)` | `term:create` | `value` | `ipc-extra.js:1020` | `term_create` |
| 155 | `termWrite(id, data)` | `term:write` | `{ id, data }` | `ipc-extra.js:1034` | `term_write` |
| 156 | `termClose(id)` | `term:close` | `{ id }` | `ipc-extra.js:1039` | `term_close` |
| 157 | `termCommandsGet()` | `term:commands:get` | — | `ipc-extra.js:1044` | `term_commands_get` |
| 158 | `termCommandsSave(value)` | `term:commands:save` | `value` | `ipc-extra.js:1045` | `term_commands_save` |
| 159 | `gitStatus(name)` | `git:status` | `{ name }` | `ipc-extra.js:1047` | `git_status` |
| 160 | `gitDiff(name, file)` | `git:diff` | `{ name, file }` | `ipc-extra.js:1055` | `git_diff` |
| 161 | `gitBranches(name)` | `git:branches` | `{ name }` | `ipc-extra.js:1061` | `git_branches` |
| 162 | `gitCheckout(name, branch, createNew)` | `git:checkout` | `{ name, branch, createNew }` | `ipc-extra.js:1066` | `git_checkout` |
| 163 | `gitCommit(name, message, files)` | `git:commit` | `{ name, message, files }` | `ipc-extra.js:1072` | `git_commit` |
| 164 | `gitPull(name)` | `git:pull` | `{ name }` | `ipc-extra.js:1081` | `git_pull` |
| 165 | `gitPush(name)` | `git:push` | `{ name }` | `ipc-extra.js:1086` | `git_push` |
| 166 | `gitLog(name, limit)` | `git:log` | `{ name, limit }` | `ipc-extra.js:1091` | `git_log` |
| 167 | `gitClone(url, folderName)` | `git:clone` | `{ url, folderName }` | `ipc-extra.js:1097` | `git_clone` |
| 168 | `gitGitignore(name, preset)` | `git:gitignore` | `{ name, preset }` | `ipc-extra.js:1108` | `git_gitignore` |
| 169 | `checkUpdate()` | `app:checkUpdate` | — | `main.js:1064` | `check_update` |
| 170 | `quit()` | `quit` | — | `main.js:1093` | `quit` |

## Phụ lục B. Kiểm kê 13 sự kiện

Mỗi hàm nhận callback và trả về hàm hủy đăng ký. Adapter phải xử lý cả trường hợp UI đóng trước khi đăng ký bất đồng bộ hoàn tất. Kiểm tra mỗi sự kiện đến đúng cửa sổ và đúng đối tượng sau khi mở lại.

| Hàm | Kênh | Kiểm tra khi chuyển |
|---|---|---|
| `onStatus` | `status` | Snapshot và thay đổi dịch vụ có thứ tự |
| `onProgress` | `progress` | Đúng gói tải và bước cài |
| `onDatabaseProgress` | `database-progress` | Đúng DB, thao tác và số byte |
| `onDeployProgress` | `deploy-progress` | Đúng phiên, file và bước truyền |
| `onAssistantProgress` | `assistant-progress` | Ghép nội dung đúng lượt chat, bỏ phần đến sau hủy |
| `onScaffoldProgress` | `scaffold-progress` | Đúng project và bước khởi tạo |
| `onBackupProgress` | `backup-progress` | Phân biệt tạo, kiểm tra và khôi phục |
| `onBackupScheduleUpdate` | `backup-schedule-update` | Lần chạy kế tiếp và kết quả gần nhất |
| `onJobsUpdate` | `jobs-update` | Không nhân job khi nạp lại danh sách |
| `onNasaniBatchProgress` | `nasani-batch-progress` | Hiển thị số site đã quét và trạng thái dừng |
| `onTerminalOutput` | `terminal-output` | Đúng terminal ID, không đảo thứ tự output |
| `onTerminalExit` | `terminal-exit` | Đúng ID, mã thoát, kết thúc một lần |
| `onNotice` | `notice` | Thông báo một lần và đã lọc bí mật |
