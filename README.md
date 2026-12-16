<img width="191" height="66" alt="image" src="https://github.com/user-attachments/assets/d62065e5-c71c-401b-bb82-dac5199810ff" />


# Battery Tray

Ứng dụng khay hệ thống (system tray) cho Windows, viết bằng Rust. Mỗi thiết bị ngoại vi có một icon riêng cạnh đồng hồ; di chuột lên icon để xem tên thiết bị, mức pin (nếu đọc được) và kiểu kết nối.

A Windows system-tray app written in Rust. Each peripheral gets its own icon next to the clock; hover an icon to see the device name, battery level (when readable), and connection type.

## Tính năng / Features

- Icon riêng theo loại thiết bị: chuột, bàn phím, tai nghe và tay cầm. Màu icon theo mức pin: xanh lá trên 50%, cam 21–50%, đỏ từ 20% trở xuống, xám khi chưa đọc được pin.
- Đọc pin chuột không dây dòng CompX (VGN, VXE, ATK, Pulsar, Lamzu...) qua receiver 2.4 GHz, gồm trạng thái đang sạc. Đã kiểm chứng trên VGN receiver `3554:F503`. Đọc pin chuột Valkyrie VK M3 / M3 Pro / M3 Lite / M3 Basic, chuột ATK (dòng CompX gồm F1 Pro Max, MouseInfo, Phantom/8K, HOLTEK cắm dây), chuột ASUS ROG (gồm Keris Wireless AimPoint, receiver OMNI) và chuột Razer không dây (gồm Viper V4 Pro). Giao thức tham khảo từ dự án Octans; VK M3 Lite receiver `249A:5C2F` đã kiểm chứng phản hồi pin thật (70% khi dò) và Viper V4 Pro `1532:00E6` đã trả pin thật 100% qua probe, các mẫu còn lại chưa kiểm chứng trên phần cứng thật. Đọc pin tay cầm Sony DualSense/DualShock 4, 8BitDo, Nintendo Switch Pro/Joy-Con, GameSir và Flydigi (Vader/Apex/Direwolf) qua HID; tay cầm Xbox và GuliKit qua Bluetooth/Windows (chưa kiểm chứng trên phần cứng thật).
- Đọc pin thiết bị Bluetooth qua GATT Battery Service và pin Bluetooth cổ điển mà Windows lưu (đã kiểm chứng với TOZO NC20 Pro), cập nhật mỗi 6 giây. Chỉ hiển thị thiết bị Bluetooth đang kết nối, không hiện thiết bị đã ghép nối nhưng chưa kết nối; ngắt kết nối thì icon tự biến mất trong khoảng 6 giây.
- Chỉ hiện chuột, bàn phím, tai nghe, tay cầm và bộ chuyển đổi âm thanh (SNOWSKY, FiiO, Topping, DAC/AMP); micro, ổ cứng ngoài và ngoại vi USB khác không hiện icon.
- Quét thiết bị qua Windows PnP mỗi 60 giây: cắm thêm thiết bị sẽ tự hiện icon, rút ra icon tự mất.
- Lọc thiết bị ảo (FakerInput, ViGEm, vJoy...), thiết bị hệ thống trên mainboard, touchpad I2C tích hợp, bộ điều khiển LED, dongle 1K phụ và các collection HID phụ để khay icon không bị trùng hay ngập icon.
- Chỉ chạy một bản duy nhất: mở app nhiều lần cũng không nhân đôi icon.
- Chạy không hiện cửa sổ console.
- Tự khởi động cùng Windows, bật/tắt bằng chuột phải vào icon và tick mục **Start with Windows**.

- A distinct icon per device kind: mouse, keyboard, headphones, and gamepad. Icon colour follows battery level: green above 50%, orange 21–50%, red at 20% or below, grey when the level is unknown.
- Reads battery level and charging state for CompX-family wireless mice (VGN, VXE, ATK, Pulsar, Lamzu...) over their 2.4 GHz receiver. Verified on a VGN receiver `3554:F503`. Reads battery for Valkyrie VK M3 / M3 Pro / M3 Lite / M3 Basic mice, ATK mice (CompX including F1 Pro Max, MouseInfo, Phantom/8K and wired HOLTEK families), ASUS ROG mice (including Keris Wireless AimPoint and the OMNI receiver) and Razer wireless mice (including Viper V4 Pro). Protocol details are from the Octans project; the VK M3 Lite receiver `249A:5C2F` is verified against a real battery reply (70% when probed) and a Viper V4 Pro `1532:00E6` returned a real 100% battery reply via probe, the rest are not yet verified on real hardware. Reads battery for Sony DualSense/DualShock 4, 8BitDo, Nintendo Switch Pro/Joy-Con, GameSir and Flydigi (Vader/Apex/Direwolf) controllers over HID; Xbox and GuliKit controllers via Bluetooth/Windows (not yet verified on real hardware).
- Reads Bluetooth battery via the GATT Battery Service and the classic-Bluetooth battery level Windows stores (verified with TOZO NC20 Pro), refreshed every 6 seconds. Only connected Bluetooth devices are shown, not paired-but-disconnected ones; disconnecting removes the icon within about 6 seconds.
- Only mice, keyboards, headphones, gamepads and audio converters (SNOWSKY, FiiO, Topping, DAC/AMP) get icons; microphones, external drives and other USB peripherals are not shown.
- Scans Windows PnP every 60 seconds: plugging a device in adds its icon, unplugging removes it.
- Filters out virtual devices (FakerInput, ViGEm, vJoy...), motherboard system devices, built-in I2C touchpads, LED controllers, secondary 1K dongles, and auxiliary HID collections so the tray stays free of duplicates and clutter.
- Single instance only: launching the app again does not duplicate the icons.
- Runs without a console window.
- Starts with Windows; toggle it by right-clicking any icon and checking **Start with Windows**.

## Chưa hỗ trợ / Not yet supported

- Pin chuột/bàn phím Logitech (giao thức HID++) qua receiver USB: thiết bị vẫn hiện icon, nhưng chưa đọc được phần trăm pin. Giao thức đã được tìm hiểu và sẽ thêm khi có thiết bị để kiểm chứng.
- Cảnh báo pin yếu.

- Battery for Logitech (HID++) mice/keyboards over USB receivers: the devices still get icons, but the percentage is not read yet. The protocol is researched and will be added once hardware is available to verify against.
- Low-battery notifications.

## Chạy / Run

```powershell
cargo run
```

Hoặc chạy trực tiếp file thực thi sau khi build / Or run the built executable directly:

```powershell
cargo build
.\target\debug\battery-tray.exe
```

App không có cửa sổ chính; icon nằm ở khay hệ thống cạnh đồng hồ (bấm mũi tên **^** nếu icon bị ẩn). Lưu ý: nếu bật tự khởi động, Windows sẽ chạy file `.exe` tại đường dẫn hiện tại — sau khi build bản release hoặc dời thư mục, hãy tắt rồi bật lại mục **Start with Windows** để cập nhật đường dẫn.

The app has no main window; its icons live in the system tray next to the clock (click the **^** arrow if they are hidden). Note: autostart launches the `.exe` at its current path — after building a release binary or moving the folder, toggle **Start with Windows** off and on again to refresh the path.

## Thoát / Exit

Nhấp chuột phải vào bất kỳ icon nào của app và chọn **Exit**.

Right-click any of the app's icons and choose **Exit**.

## Công nghệ / Tech stack

- Rust, một file duy nhất `src/main.rs` / Rust, a single `src/main.rs`
- `tray-icon` + `winit`: icon khay hệ thống và vòng lặp sự kiện / tray icons and event loop
- `hidapi`: liệt kê và đọc thiết bị USB HID / USB HID enumeration and reports
- `btleplug` + `tokio`: quét Bluetooth và đọc pin GATT / Bluetooth scanning and GATT battery reads
- Windows PnP (qua PowerShell `Get-PnpDevice`) và registry `HKCU\...\Run` cho quét thiết bị và tự khởi động / Windows PnP (via PowerShell `Get-PnpDevice`) and the `HKCU\...\Run` registry key for device scanning and autostart
