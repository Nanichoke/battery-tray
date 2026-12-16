<img width="191" height="66" alt="image" src="https://github.com/user-attachments/assets/d62065e5-c71c-401b-bb82-dac5199810ff" />


# Battery Tray

A Windows system-tray app written in Rust. Each peripheral gets its own icon next to the clock; hover an icon to see the device name, battery level (when readable), and connection type.

## Features

- A distinct icon per device kind: mouse, keyboard, headphones, and gamepad. Icon colour follows battery level: green above 50%, orange 21–50%, red at 20% or below, grey when the level is unknown.
- Reads battery level and charging state for CompX-family wireless mice (VGN, VXE, ATK, Pulsar, Lamzu...) over their 2.4 GHz receiver. Verified on a VGN receiver `3554:F503`. Reads battery for Valkyrie VK M3 / M3 Pro / M3 Lite / M3 Basic mice, ATK mice (CompX including F1 Pro Max, MouseInfo, Phantom/8K and wired HOLTEK families), ASUS ROG mice (including Keris Wireless AimPoint and the OMNI receiver) and Razer wireless mice (including Viper V4 Pro). Protocol details are from the Octans project; the VK M3 Lite receiver `249A:5C2F` is verified against a real battery reply (70% when probed) and a Viper V4 Pro `1532:00E6` returned a real 100% battery reply via probe, the rest are not yet verified on real hardware. Reads battery for Sony DualSense/DualShock 4, 8BitDo, Nintendo Switch Pro/Joy-Con, GameSir and Flydigi (Vader/Apex/Direwolf) controllers over HID; Xbox and GuliKit controllers via Bluetooth/Windows (not yet verified on real hardware).
- Reads Bluetooth battery via the GATT Battery Service and the classic-Bluetooth battery level Windows stores (verified with TOZO NC20 Pro), refreshed every 6 seconds. Only connected Bluetooth devices are shown, not paired-but-disconnected ones; disconnecting removes the icon within about 6 seconds.
- Only mice, keyboards, headphones, gamepads and audio converters (SNOWSKY, FiiO, Topping, DAC/AMP) get icons; microphones, external drives and other USB peripherals are not shown.
- Scans Windows PnP every 60 seconds: plugging a device in adds its icon, unplugging removes it.
- Filters out virtual devices (FakerInput, ViGEm, vJoy...), motherboard system devices, built-in I2C touchpads, LED controllers, secondary 1K dongles, and auxiliary HID collections so the tray stays free of duplicates and clutter.
- Single instance only: launching the app again does not duplicate the icons.
- Runs without a console window.
- Starts with Windows; toggle it by right-clicking any icon and checking **Start with Windows**.

## Not yet supported

- Battery for Logitech (HID++) mice/keyboards over USB receivers: the devices still get icons, but the percentage is not read yet. The protocol is researched and will be added once hardware is available to verify against.
- Low-battery notifications.

## Run

```powershell
cargo run
```

Or run the built executable directly:

```powershell
cargo build
.\target\debug\battery-tray.exe
```

The app has no main window; its icons live in the system tray next to the clock (click the **^** arrow if they are hidden). Note: autostart launches the `.exe` at its current path — after building a release binary or moving the folder, toggle **Start with Windows** off and on again to refresh the path.

## Exit

Right-click any of the app's icons and choose **Exit**.

## Tech stack

- Rust, a single `src/main.rs`
- `tray-icon` + `winit`: tray icons and event loop
- `hidapi`: USB HID enumeration and reports
- `btleplug` + `tokio`: Bluetooth scanning and GATT battery reads
- Windows PnP (via PowerShell `Get-PnpDevice`) and the `HKCU\...\Run` registry key for device scanning and autostart
