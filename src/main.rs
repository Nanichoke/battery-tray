#![windows_subsystem = "windows"]

use std::{
    collections::HashMap,
    sync::Arc,
    time::Duration,
};

use btleplug::{
    api::{Central, Manager as _, Peripheral, ScanFilter},
    platform::Manager,
};
use hidapi::HidApi;
use tray_icon::{
    menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem},
    Icon, TrayIcon, TrayIconBuilder,
};
use uuid::Uuid;
use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy},
    window::WindowId,
};

const BATTERY_SERVICE_UUID: Uuid = Uuid::from_u128(0x0000180f_0000_1000_8000_00805f9b34fb);
const BATTERY_LEVEL_UUID: Uuid = Uuid::from_u128(0x00002a19_0000_1000_8000_00805f9b34fb);
const EXIT_MENU_ID: &str = "battery-tray.exit";
const AUTOSTART_MENU_ID: &str = "battery-tray.autostart";
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

/// Single-instance guard: a named Windows mutex. The first copy holds
/// it for its whole lifetime; later copies see ERROR_ALREADY_EXISTS
/// and exit immediately, so double-clicking the exe (or autostart plus
/// a manual launch) never stacks duplicate tray icons.
fn already_running() -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateMutexW(
            attrs: *mut std::ffi::c_void,
            initial_owner: i32,
            name: *const u16,
        ) -> *mut std::ffi::c_void;
        fn GetLastError() -> u32;
    }
    let name: Vec<u16> = "Local\\BatteryTraySingleInstance"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let handle = CreateMutexW(std::ptr::null_mut(), 0, name.as_ptr());
        if handle.is_null() {
            return false;
        }
        // Intentionally leak the handle: it must stay open while this
        // copy runs. Windows closes it when the process exits.
        GetLastError() == 183 // ERROR_ALREADY_EXISTS
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if already_running() {
        return Ok(());
    }
    let event_loop = EventLoop::<AppEvent>::with_user_event().build()?;
    let proxy = event_loop.create_proxy();
    let menu_proxy = proxy.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |event| {
        let _ = menu_proxy.send_event(AppEvent::Menu(event));
    })));

    let mut app = App {
        proxy: Some(proxy),
        ..Default::default()
    };

    event_loop.run_app(&mut app)?;
    Ok(())
}

#[derive(Debug)]
enum AppEvent {
    DeviceUpdate(DeviceUpdate),
    PnpDevices(Vec<DeviceUpdate>),
    BluetoothDevices(Vec<DeviceUpdate>),
    Menu(MenuEvent),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeviceKind {
    Mouse,
    Keyboard,
    Headphones,
    Gamepad,
    Usb,
    Generic,
}

#[derive(Clone, Debug)]
struct DeviceUpdate {
    id: String,
    name: String,
    source: String,
    percent: Option<u8>,
    kind: DeviceKind,
}

/// Virtual HID drivers (FakerInput, ViGEm, vJoy...) emulate a keyboard
/// or mouse in software; they have no battery and should not get an icon.
/// Audio converters (DAC/AMP) keep their USB icon; other wired USB
/// peripherals and external drives do not get icons.
fn is_audio_converter(name: &str, manufacturer: &str) -> bool {
    let text = format!("{} {}", name.to_lowercase(), manufacturer.to_lowercase());
    [
        "snowsky",
        "fiio",
        "topping",
        "dac",
        "amp",
        "audio converter",
        "usb audio",
        "sound card",
        "bộ chuyển đổi âm thanh",
    ]
    .iter()
    .any(|keyword| text.contains(keyword))
}

fn is_virtual_device(name: &str, manufacturer: &str) -> bool {
    let text = format!("{} {}", name, manufacturer).to_lowercase();
    [
        "fakerinput",
        "vigem",
        "vjoy",
        "nefarius",
        "virtual hid",
        "virtual keyboard",
        "virtual mouse",
        "virtual gamepad",
        "virtual controller",
        "hidhide",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

fn kind_from_name(name: &str) -> DeviceKind {
    let n = name.to_lowercase();
    if n.contains("mouse") || n.contains("chuột") {
        DeviceKind::Mouse
    } else if n.contains("keyboard") || n.contains("bàn phím") || n.contains("keypad")
        || n.contains("leopold") || n.contains("fc660") || n.contains("fc750")
        || n.contains("fc900") || n.contains("fc980") {
        DeviceKind::Keyboard
    } else if n.contains("headphone") || n.contains("headset") || n.contains("earbud")
        || n.contains("tai nghe") || n.contains("buds") || n.contains("airpods")
        || n.contains(" ear") || n.contains("freebuds") || n.contains("linkbuds")
        || n.contains("wh-") || n.contains("wf-") || n.contains("goojodoq")
        || n.contains("cmf") || n.contains("nothing ear") {
        DeviceKind::Headphones
    } else if n.contains("controller") || n.contains("gamepad") || n.contains("tay cầm")
        || n.contains("xbox") || n.contains("dualsense") || n.contains("dualshock")
        || n.contains("8bitdo") || n.contains("gamesir") || n.contains("gulikit")
        || n.contains("pro controller") || n.contains("joy-con")
        || n.contains("flydigi") || n.contains("vader") || n.contains("apex") {
        DeviceKind::Gamepad
    } else {
        DeviceKind::Generic
    }
}

#[derive(Default)]
struct App {
    initialized: bool,
    devices: HashMap<String, TrayDevice>,
    proxy: Option<EventLoopProxy<AppEvent>>,
}

struct TrayDevice {
    name: String,
    source: String,
    percent: Option<u8>,
    icon: TrayIcon,
}

impl App {
    fn add_or_update(&mut self, update: DeviceUpdate) {
        // Devices hidden entirely: motherboard LED
        // controllers and auxiliary 1K dongles.
        let lower = update.name.to_lowercase();
        if lower.contains("aura led")
            || lower.contains("led controller")
            || lower.contains("1k dongle")
        {
            return;
        }
        // A PnP device whose VID:PID already has an HID icon (mouse,
        // keyboard, DAC...) does not get a second USB icon.
        if let Some(vid_pid) = update.id.strip_prefix("pnp:") {
            if vid_pid.contains(':') && !vid_pid.starts_with("disk:") {
                let hid_prefix = format!("hid:{}:", vid_pid);
                if self.devices.keys().any(|id| id.starts_with(&hid_prefix)) {
                    return;
                }
            }
        }
        if (update.id.starts_with("bt:") || update.id.starts_with("ble:"))
            && self.devices.iter().any(|(id, device)| {
                id != &update.id
                    && (id.starts_with("bt:") || id.starts_with("ble:"))
                    && device.name == update.name
                    && (device.percent.is_some() || update.percent.is_none())
            })
        {
            return;
        }
        let tooltip = tooltip_text(&update);
        let icon = device_icon(update.kind, update.percent);

        if let Some(device) = self.devices.get_mut(&update.id) {
            device.name = update.name;
            device.source = update.source;
            device.percent = update.percent;
            let _ = device.icon.set_tooltip(Some(tooltip));
            let _ = device.icon.set_icon(icon.ok());
            return;
        }

        let tray = TrayIconBuilder::new()
            .with_id(update.id.clone())
            .with_tooltip(tooltip)
            .with_icon(icon.unwrap_or_else(|_| create_unknown_icon()))
            .with_menu(Box::new(create_tray_menu(autostart_enabled())))
            .build();

        if let Ok(tray) = tray {
            self.devices.insert(
                update.id,
                TrayDevice {
                    name: update.name,
                    source: update.source,
                    percent: update.percent,
                    icon: tray,
                },
            );
        }
    }

    fn discover_usb_devices(&mut self) {
        let Ok(api) = HidApi::new() else {
            return;
        };

        let mut found: Vec<DeviceUpdate> = Vec::new();
        let mut usb_candidates: Vec<DeviceUpdate> = Vec::new();
        for info in api.device_list() {
            // Only top-level input collections: mouse / keyboard / gamepad.
            // This skips vendor-defined, consumer-control and system
            // collections that would otherwise flood the tray with icons.
            let usage_kind = if info.usage_page() == 0x01 {
                match info.usage() {
                    0x02 => Some(DeviceKind::Mouse),
                    0x06 | 0x07 => Some(DeviceKind::Keyboard),
                    0x04 | 0x05 => Some(DeviceKind::Gamepad),
                    _ => None,
                }
            } else {
                None
            };
            let name = info
                .product_string()
                .filter(|value| !value.is_empty())
                .unwrap_or("USB HID device")
                .to_string();
            if is_virtual_device(&name, info.manufacturer_string().unwrap_or("")) {
                continue;
            }
            let kind = match usage_kind {
                Some(kind) => kind,
                None => match kind_from_name(&name) {
        DeviceKind::Generic => {
            // Not an input device. Audio converters (SNOWSKY, FiiO,
            // Topping, DAC/AMP) keep a USB icon; other USB
            // peripherals and external drives do not get icons.
            if is_audio_converter(&name, info.manufacturer_string().unwrap_or("")) {
                let candidate = DeviceUpdate {
                    id: format!(
                        "hid:{:04x}:{:04x}:{:?}",
                        info.vendor_id(),
                        info.product_id(),
                        DeviceKind::Usb
                    ),
                    name: name.clone(),
                    source: "USB".to_string(),
                    percent: None,
                    kind: DeviceKind::Usb,
                };
                if !usb_candidates.iter().any(|u| u.id == candidate.id) {
                    usb_candidates.push(candidate);
                }
            }
            continue;
        }
        kind => kind,
                },
            };
            let id = format!("hid:{:04x}:{:04x}:{:?}", info.vendor_id(), info.product_id(), kind);
            let vendor = match info.vendor_id() {
                0x046d => "Logitech",
                0x1532 => "Razer",
                0x28de => "VGN",
                _ => "USB",
            };
            let source = if matches!(info.vendor_id(), 0x046d | 0x1532 | 0x28de) {
                format!("{vendor} HID; vendor-specific battery protocol")
            } else {
                "USB HID".to_string()
            };

            let update = DeviceUpdate {
                id,
                name,
                source,
                percent: None,
                kind,
            };
            if !found.iter().any(|u| u.id == update.id) {
                found.push(update);
            }
        }

        // One physical device can expose several input collections:
        // custom keyboards (QMK/VIA) often add a mouse collection for
        // mouse-keys, so the same product would get both a mouse and a
        // keyboard icon. Collapse same-name devices to a single icon,
        // preferring the kind named in the product string, then
        // keyboard over gamepad over mouse. Combo receivers keep both.
        let mut groups: HashMap<String, Vec<DeviceUpdate>> = HashMap::new();
        for update in found {
            let key = update.name.to_lowercase();
            groups.entry(key).or_default().push(update);
        }
        for (_, mut group) in groups {
            let kinds: Vec<DeviceKind> = group.iter().map(|u| u.kind).collect();
            // A mouse receiver also exposes a keyboard collection for
            // macro keys, so "receiver" alone must not keep both icons.
            // Only a name that says combo / both mouse and keyboard does.
            let lower = group[0].name.to_lowercase();
            let is_combo = lower.contains("combo")
                || (lower.contains("mouse") && lower.contains("keyboard"));
            if group.len() > 1 && !is_combo {
                let named = kind_from_name(&group[0].name);
                let keep = if named != DeviceKind::Generic && kinds.contains(&named) {
                    named
                } else if kinds.contains(&DeviceKind::Keyboard) {
                    DeviceKind::Keyboard
                } else if kinds.contains(&DeviceKind::Gamepad) {
                    DeviceKind::Gamepad
                } else {
                    group[0].kind
                };
                group.retain(|u| u.kind == keep);
            }
            for update in group {
                self.add_or_update(update);
            }
        }

        // USB peripherals whose VID:PID did not already get an input icon.
        let input_ids: Vec<String> = self.devices.keys().cloned().collect();
        for candidate in usb_candidates {
            let prefix = candidate.id.rsplit(':').nth(1).unwrap_or("");
            let vid_pid = candidate
                .id
                .strip_suffix(&format!(":{:?}", DeviceKind::Usb))
                .unwrap_or(&candidate.id)
                .to_string();
            let _ = prefix;
            if !input_ids.iter().any(|id| id.starts_with(&vid_pid)) {
                self.add_or_update(candidate);
            }
        }
    }
}

impl ApplicationHandler<AppEvent> for App {
    fn resumed(&mut self, _event_loop: &ActiveEventLoop) {
        if self.initialized {
            return;
        }
        self.initialized = true;

        self.discover_usb_devices();

        if let Some(proxy) = self.proxy.clone() {
            let compx_proxy = proxy.clone();
            std::thread::spawn(move || poll_compx_mice(compx_proxy));
            let valkyrie_proxy = proxy.clone();
            std::thread::spawn(move || poll_valkyrie_mice(valkyrie_proxy));
            let atk_proxy = proxy.clone();
            std::thread::spawn(move || poll_atk_mice(atk_proxy));
            let rog_razer_proxy = proxy.clone();
            std::thread::spawn(move || poll_rog_razer_mice(rog_razer_proxy));
            let gamepad_proxy = proxy.clone();
            std::thread::spawn(move || poll_gamepads(gamepad_proxy));
            let pnp_proxy = proxy.clone();
            std::thread::spawn(move || poll_pnp_devices(pnp_proxy));
            std::thread::spawn(move || {
                let rt = tokio::runtime::Runtime::new().expect("failed to create Tokio runtime");
                rt.block_on(discover_bluetooth(proxy));
            });
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::DeviceUpdate(update) => self.add_or_update(update),
            AppEvent::PnpDevices(updates) => {
                // Drop PnP icons for devices that were unplugged.
                let current: Vec<&str> = updates.iter().map(|u| u.id.as_str()).collect();
                self.devices.retain(|id, _| {
                    !(id.starts_with("pnp:") || id.starts_with("bt:"))
                        || current.contains(&id.as_str())
                });
                for update in updates {
                    self.add_or_update(update);
                }
            }
            AppEvent::BluetoothDevices(updates) => {
                // Drop Bluetooth icons for devices that disconnected.
                let current: Vec<&str> = updates.iter().map(|u| u.id.as_str()).collect();
                self.devices
                    .retain(|id, _| !id.starts_with("ble:") || current.contains(&id.as_str()));
                for update in updates {
                    self.add_or_update(update);
                }
            }
            AppEvent::Menu(event) if event.id().0 == EXIT_MENU_ID => event_loop.exit(),
            AppEvent::Menu(event) if event.id().0 == AUTOSTART_MENU_ID => {
                let enabled = !autostart_enabled();
                set_autostart(enabled);
                // Refresh every icon's menu so the check mark is current.
                for device in self.devices.values() {
                    device.icon.set_menu(Some(Box::new(create_tray_menu(enabled))));
                }
            }
            AppEvent::Menu(_) => {}
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        if event == WindowEvent::CloseRequested {
            event_loop.exit();
        }
    }
}

/// CompX-family mice (VGN / VXE / ATK / Pulsar / Lamzu receivers, VID
/// 0x3554 / 0x373B / 0x25A7 ...) answer a read-only 17-byte report:
/// request `08 04` (GetPower) on the FF02:0002 vendor collection,
/// reply byte 6 = battery percent, byte 7 = charging flag,
/// bytes 8..9 = millivolts big-endian, byte 16 = checksum so the
/// whole frame sums to 0x55. Verified on a VGN receiver 3554:F503
/// (reply `08 04 00 00 00 02 64 00 10 33 ... a0` = 100%, 4147 mV).
/// Areson 0x25A7 receivers report level in 10% steps instead.
fn poll_compx_mice(proxy: EventLoopProxy<AppEvent>) {
    loop {
        if let Ok(api) = HidApi::new() {
            for info in api.device_list() {
                let vid = info.vendor_id();
                if !matches!(vid, 0x3554 | 0x373b | 0x25a7 | 0x3770 | 0x33e4)
                    || !((info.usage_page() == 0xff02 && info.usage() == 0x0002)
                        || (info.usage_page() == 0xff04
                            && matches!(info.usage(), 0x0000 | 0x0002)))
                {
                    continue;
                }
                let name = info
                    .product_string()
                    .filter(|value| !value.is_empty())
                    .unwrap_or("CompX mouse")
                    .to_string();
                let Ok(device) = info.open_device(&api) else {
                    continue;
                };
                let mut frame = [0u8; 17];
                frame[0] = 0x08;
                frame[1] = 0x04;
                frame[16] = (0x55u16
                    - frame[..16].iter().map(|b| *b as u16).sum::<u16>() % 256)
                    as u8;
                if device.write(&frame).is_err() {
                    continue;
                }
                let mut buf = [0u8; 64];
                let Ok(n) = device.read_timeout(&mut buf, 500) else {
                    continue;
                };
                if n < 17 || buf[1] != 0x04 {
                    continue;
                }
                let sum: u16 = buf[..17].iter().map(|b| *b as u16).sum();
                if sum % 256 != 0x55 {
                    continue;
                }
                let raw = buf[6];
                let percent = if vid == 0x25a7 && raw <= 10 {
                    raw.saturating_mul(10)
                } else {
                    raw
                };
                if percent > 100 {
                    continue;
                }
                let charging = buf[7] != 0;
                let _ = proxy.send_event(AppEvent::DeviceUpdate(DeviceUpdate {
                    id: format!("hid:{:04x}:{:04x}:{:?}", vid, info.product_id(), DeviceKind::Mouse),
                    name,
                    source: if charging {
                        "USB HID (charging)".to_string()
                    } else {
                        "USB HID".to_string()
                    },
                    percent: Some(percent),
                    kind: DeviceKind::Mouse,
                }));
            }
        }
        std::thread::sleep(Duration::from_secs(60));
    }
}

/// Valkyrie VK M3 family. The M3 line ships on three different chips,
/// so there are three read-only battery queries (protocol details from
/// the Octans project's reverse engineering of the official drivers):
/// - VK M3 / M3 Pro (VID 0x374A, PAR2862): 65-byte feature report on
///   FF00:0001, request `03 <sum> 50 00 02 4F 81`, reply byte 6 =
///   level with bit 7 = charging.
/// - VK M3 Lite (VID 0x248A/0x249A, PID 0x5C2F dongle / 0x5C2E and
///   0x5E2E wired): 33-byte output report on FF01:0010, command 0x10
///   (fallback 0x30), reply `C0 .. <percent> <state>`.
/// - VK M3 Basic and other 0x374A models (RongYuan): feature report
///   on FFFF:0002 starting `F7`, reply carries percent + charging.
/// Not yet verified on real Valkyrie hardware.
fn poll_valkyrie_mice(proxy: EventLoopProxy<AppEvent>) {
    loop {
        if let Ok(api) = HidApi::new() {
            for info in api.device_list() {
                let vid = info.vendor_id();
                let pid = info.product_id();
                let page = info.usage_page();
                let usage = info.usage();
                let par = vid == 0x374a && page == 0xff00 && usage == 0x0001;
                let lite = matches!(vid, 0x248a | 0x249a)
                    && ((page == 0xff01 && usage == 0x0010)
                        || (matches!(pid, 0x5c2f | 0x5c2e | 0x5e2e)
                            && info.interface_number() == 2
                            && page == 0x0001
                            && usage == 0x0000));
                let rongyuan = vid == 0x374a && page == 0xffff && usage == 0x0002;
                if !par && !lite && !rongyuan {
                    continue;
                }
                let Ok(device) = info.open_device(&api) else {
                    continue;
                };
                let reading = if par {
                    valkyrie_par_battery(&device)
                } else if lite {
                    valkyrie_lite_battery(&device)
                } else {
                    valkyrie_rongyuan_battery(&device)
                };
                let Some((percent, charging)) = reading else {
                    continue;
                };
                let product = info.product_string().unwrap_or("");
                let name = if product.to_lowercase().contains("valkyrie")
                    || product.to_lowercase().contains("vk")
                {
                    product.to_string()
                } else if lite {
                    "Valkyrie VK M3 Lite".to_string()
                } else {
                    "Valkyrie VK M3".to_string()
                };
                let _ = proxy.send_event(AppEvent::DeviceUpdate(DeviceUpdate {
                    id: format!("hid:{:04x}:{:04x}:{:?}", vid, pid, DeviceKind::Mouse),
                    name,
                    source: if charging {
                        "USB HID (charging)".to_string()
                    } else {
                        "USB HID".to_string()
                    },
                    percent: Some(percent),
                    kind: DeviceKind::Mouse,
                }));
            }
        }
        std::thread::sleep(Duration::from_secs(60));
    }
}

fn valkyrie_par_battery(device: &hidapi::HidDevice) -> Option<(u8, bool)> {
    let mut req = [0u8; 65];
    req[0] = 0x03;
    req[2] = 0x50;
    req[4] = 0x02;
    req[5] = 0x4f;
    req[6] = 0x81;
    req[1] = req[2..64].iter().fold(0u8, |acc, b| acc.wrapping_add(*b));
    for _ in 0..3 {
        device.send_feature_report(&req).ok()?;
        std::thread::sleep(Duration::from_millis(25));
        let mut buf = [0u8; 65];
        buf[0] = 0x03;
        let n = device.get_feature_report(&mut buf).ok()?;
        if n >= 7 && buf[0] == 0x03 && buf[2] == 0x00 && buf[4] == 0x02 {
            let level = buf[6] & 0x7f;
            if (1..=100).contains(&level) {
                return Some((level, buf[6] & 0x80 != 0));
            }
        }
    }
    None
}

fn valkyrie_lite_battery(device: &hidapi::HidDevice) -> Option<(u8, bool)> {
    // Drop any stale input so an old reply cannot be mistaken for ours.
    let mut drain = [0u8; 64];
    while matches!(device.read_timeout(&mut drain, 0), Ok(n) if n > 0) {}
    for cmd in [0x10u8, 0x30] {
        let mut req = [0u8; 33];
        req[1] = cmd;
        req[32] = req[5..32].iter().fold(0u8, |acc, b| acc.wrapping_add(*b));
        for frame in [&req[..]] {
            for attempt in 0..2 {
                let sent = if attempt == 0 {
                    device.write(frame).is_ok()
                } else {
                    device.send_output_report(&req).is_ok()
                };
                if !sent {
                    continue;
                }
                for _ in 0..5 {
                    let mut buf = [0u8; 64];
                    let Ok(n) = device.read_timeout(&mut buf, 160) else {
                        break;
                    };
                    if n == 0 {
                        break;
                    }
                    let d = if buf[0] == 0x00 && n >= 4 { &buf[1..n] } else { &buf[..n] };
                    if d.len() >= 4 && d[0] == 0xc0 && (1..=100).contains(&d[2]) && d[3] <= 2 {
                        return Some((d[2], d[3] >= 1));
                    }
                    if d.len() >= 4 && d[0] == 0xc1 && (1..=100).contains(&d[2]) {
                        return Some((d[2], d[3] != 0));
                    }
                    if d.len() >= 3 && d[0] == 0xd1 && d[1] == 0x01 && d[2] <= 100 {
                        return Some((d[2], false));
                    }
                    if d.len() >= 3 && d[0] == 0xc0 && d[1] == 0x01 && d[2] <= 100 {
                        return Some((d[2], false));
                    }
                    // VK M3 Lite receiver (249A:5C2F, verified by probe
                    // log 2026-12-14) answers cmd 0x10 with a 32-byte
                    // `10 00 01 0B ...` frame: byte 13 = percent,
                    // byte 31 = checksum of bytes 4..31. Example reply
                    // had byte 13 = 0x46 = 70%.
                    if d.len() >= 32
                        && d[0] == 0x10
                        && d[1] == 0x00
                        && d[2] == 0x01
                        && d[3] == 0x0b
                        && (1..=100).contains(&d[13])
                        && d[4..31].iter().fold(0u8, |acc, b| acc.wrapping_add(*b)) == d[31]
                    {
                        return Some((d[13], false));
                    }
                }
            }
        }
    }
    // AJAZZ-style query on the same receiver hardware.
    let mut req = [0u8; 33];
    req[0] = 0x10;
    req[2] = 0x01;
    req[3] = 0x0b;
    for attempt in 0..2 {
        let sent = if attempt == 0 {
            device.write(&req).is_ok()
        } else {
            device.send_output_report(&req).is_ok()
        };
        if !sent {
            continue;
        }
        for _ in 0..5 {
            let mut buf = [0u8; 64];
            let Ok(n) = device.read_timeout(&mut buf, 160) else {
                break;
            };
            if n == 0 {
                break;
            }
            let d = if buf[0] == 0x00 && n >= 4 { &buf[1..n] } else { &buf[..n] };
            if d.len() >= 3 && d[0] == 0xc0 && d[1] == 0x01 && d[2] <= 100 {
                return Some((d[2], false));
            }
            if d.len() >= 32
                && d[0] == 0x10
                && d[1] == 0x00
                && d[2] == 0x01
                && d[3] == 0x0b
                && d[13] <= 100
                && d[4..31].iter().fold(0u8, |acc, b| acc.wrapping_add(*b)) == d[31]
            {
                return Some((d[13], d[14] == 0x00));
            }
        }
    }
    None
}

fn valkyrie_rongyuan_battery(device: &hidapi::HidDevice) -> Option<(u8, bool)> {
    for rid in [0x00u8, 0x03] {
        let mut req = [0u8; 65];
        req[0] = rid;
        req[1] = 0xf7;
        req[8] = 0x08;
        if device.send_feature_report(&req).is_err() {
            continue;
        }
        for _ in 0..3 {
            std::thread::sleep(Duration::from_millis(45));
            let mut buf = [0u8; 65];
            buf[0] = rid;
            let Ok(n) = device.get_feature_report(&mut buf) else {
                break;
            };
            if n < 8 {
                continue;
            }
            // Reply may or may not carry the report-id byte first.
            let d = if buf[5] == 0x01 && buf[7] == 0x01 {
                &buf[1..n]
            } else {
                &buf[..n]
            };
            if d.len() >= 7 && d[4] == 0x01 && d[6] == 0x01 {
                if (1..=100).contains(&d[1]) && d[3] <= 1 {
                    return Some((d[1], d[3] == 1));
                }
            }
        }
    }
    None
}

/// ATK mice (VID 0x373B). Several chip families, protocol details from
/// the Octans project's reverse engineering of ATK HUB:
/// - CompX receivers (FF04:0000): same 17-byte `08 04` GetPower as VGN.
/// - MouseInfo (FF04:0000 / FFA0:0002 / FF88:0088): 64-byte report,
///   command 0x13, reply byte 17 = percent, byte 16 = charging.
/// - Phantom / 8K receivers (FF05:0001): 64-byte report `08 <sum> 72
///   02 00 01 <cmd> 01`, cmd 0x07 = battery, cmd 0x0F = charging.
/// - HOLTEK wired models (FF10:0001): feature report `82`, reply
///   byte 8 = percent with bit 7 = charging.
/// Not yet verified on real ATK hardware.
fn poll_atk_mice(proxy: EventLoopProxy<AppEvent>) {
    loop {
        if let Ok(api) = HidApi::new() {
            for info in api.device_list() {
                if info.vendor_id() != 0x373b {
                    continue;
                }
                let page = info.usage_page();
                let usage = info.usage();
                let compx = page == 0xff04 && usage == 0x0000;
                let mouseinfo = compx
                    || (page == 0xffa0 && usage == 0x0002)
                    || (page == 0xff88 && usage == 0x0088);
                let phantom = page == 0xff05 && usage == 0x0001;
                let holtek = page == 0xff10 && usage == 0x0001;
                if !mouseinfo && !phantom && !holtek {
                    continue;
                }
                let Ok(device) = info.open_device(&api) else {
                    continue;
                };
                let reading = if phantom {
                    atk_phantom_battery(&device)
                } else if holtek {
                    atk_holtek_battery(&device)
                } else {
                    atk_compx_battery(&device).or_else(|| atk_mouseinfo_battery(&device))
                };
                let Some((percent, charging)) = reading else {
                    continue;
                };
                let product = info.product_string().unwrap_or("");
                let name = if product.is_empty() {
                    "ATK mouse".to_string()
                } else {
                    product.to_string()
                };
                let _ = proxy.send_event(AppEvent::DeviceUpdate(DeviceUpdate {
                    id: format!(
                        "hid:{:04x}:{:04x}:{:?}",
                        info.vendor_id(),
                        info.product_id(),
                        DeviceKind::Mouse
                    ),
                    name,
                    source: if charging {
                        "USB HID (charging)".to_string()
                    } else {
                        "USB HID".to_string()
                    },
                    percent: Some(percent),
                    kind: DeviceKind::Mouse,
                }));
            }
        }
        std::thread::sleep(Duration::from_secs(60));
    }
}

fn atk_compx_battery(device: &hidapi::HidDevice) -> Option<(u8, bool)> {
    let mut frame = [0u8; 17];
    frame[0] = 0x08;
    frame[1] = 0x04;
    frame[16] = 0x49;
    device.write(&frame).ok()?;
    for _ in 0..4 {
        let mut buf = [0u8; 64];
        let n = device.read_timeout(&mut buf, 150).ok()?;
        if n >= 8 && buf[0] == 0x08 && buf[1] == 0x04 && buf[6] <= 100 {
            return Some((buf[6], buf[7] != 0));
        }
        if n == 0 {
            break;
        }
    }
    None
}

fn atk_mouseinfo_battery(device: &hidapi::HidDevice) -> Option<(u8, bool)> {
    for rid in [11u8, 8, 6] {
        let mut req = [0u8; 64];
        req[0] = rid;
        req[1] = 0x13;
        if device.write(&req).is_err() {
            continue;
        }
        for _ in 0..4 {
            let mut buf = [0u8; 64];
            let Ok(n) = device.read_timeout(&mut buf, 160) else {
                break;
            };
            if n == 0 {
                break;
            }
            let d = if buf[0] != 0x13 && n >= 21 && buf[1] == 0x13 {
                &buf[1..n]
            } else {
                &buf[..n]
            };
            if d.len() >= 20 && d[0] == 0x13 && d[2] == 0x00 && (1..=100).contains(&d[17]) {
                return Some((d[17], d[16] == 1 || d[18] == 1));
            }
        }
    }
    None
}

fn atk_phantom_query(device: &hidapi::HidDevice, cmd: u8) -> Option<u8> {
    let mut req = [0u8; 64];
    req[0] = 0x08;
    req[2] = 0x72;
    req[3] = 0x02;
    req[5] = 0x01;
    req[6] = cmd;
    req[7] = 0x01;
    req[1] = req[2..8].iter().fold(0u8, |acc, b| acc.wrapping_add(*b));
    device.write(&req).ok()?;
    for _ in 0..6 {
        let mut buf = [0u8; 64];
        let n = device.read_timeout(&mut buf, 150).ok()?;
        if n == 0 {
            break;
        }
        let d = if buf[0] == 0x00 && n >= 9 { &buf[1..n] } else { &buf[..n] };
        if d.len() >= 8
            && d[0] == 0x08
            && d[1] == 0x72
            && d[2] == 0x00
            && d[5] == cmd
            && d[6] >= 1
        {
            return Some(d[7]);
        }
    }
    None
}

fn atk_phantom_battery(device: &hidapi::HidDevice) -> Option<(u8, bool)> {
    let percent = atk_phantom_query(device, 0x07).filter(|p| *p <= 100)?;
    let charging = atk_phantom_query(device, 0x0f).map(|v| v != 0).unwrap_or(false);
    Some((percent, charging))
}

fn atk_holtek_battery(device: &hidapi::HidDevice) -> Option<(u8, bool)> {
    let mut req = [0u8; 9];
    req[1] = 0x82;
    device.send_feature_report(&req).ok()?;
    for _ in 0..6 {
        let mut buf = [0u8; 64];
        let Ok(n) = device.read_timeout(&mut buf, 180) else {
            break;
        };
        if n == 0 {
            break;
        }
        if let Some(reading) = atk_holtek_parse(&buf[..n]) {
            return Some(reading);
        }
    }
    let mut buf = [0u8; 65];
    let n = device.get_feature_report(&mut buf).ok()?;
    atk_holtek_parse(&buf[..n])
}

fn atk_holtek_parse(buf: &[u8]) -> Option<(u8, bool)> {
    let d = if buf.len() >= 11 && buf[0] == 0x00 && buf[1] == 0x82 {
        &buf[1..]
    } else {
        buf
    };
    if d.len() < 10 || d[0] != 0x82 {
        return None;
    }
    let percent = d[8] & 0x7f;
    if !(1..=100).contains(&percent) {
        return None;
    }
    Some((percent, d[8] & 0x80 != 0))
}

/// ASUS ROG mice (VID 0x0B05, e.g. Keris Wireless AimPoint
/// 1A66 wired / 1A68 2.4G, OMNI receiver 1ACE) and Razer wireless
/// mice (VID 0x1532, e.g. Viper V4 Pro). Protocol details from the
/// Octans / G-Helper reverse engineering:
/// - ROG: 64-byte report `12 07` (report id 0x00 direct, 0x03 on the
///   OMNI receiver); reply byte 4/5 = percent (legacy models report
///   0..4 steps of 25%), charging flag near byte 9/10.
/// - Razer: 90-byte feature report, class 0x07, id 0x80 = battery
///   (0..255 scale), id 0x84 = charging, XOR checksum; transaction
///   ids 0x1F / 0x3F / 0xFF depending on model generation.
/// Not yet verified on real ROG/Razer hardware.
fn poll_rog_razer_mice(proxy: EventLoopProxy<AppEvent>) {
    loop {
        if let Ok(api) = HidApi::new() {
            for info in api.device_list() {
                let vid = info.vendor_id();
                let page = info.usage_page();
                let usage = info.usage();
                let rog = vid == 0x0b05 && matches!(page, 0xff00 | 0xff01);
                let razer = vid == 0x1532
                    && ((page == 0x0001 && usage == 0x0002)
                        || page == 0xff00
                        || (page == 0x000c && usage == 0x0001));
                if !rog && !razer {
                    continue;
                }
                let Ok(device) = info.open_device(&api) else {
                    continue;
                };
                let reading = if rog {
                    rog_battery(&device)
                } else {
                    razer_battery(&device)
                };
                let Some((percent, charging)) = reading else {
                    continue;
                };
                let product = info.product_string().unwrap_or("");
                let name = if matches!(info.product_id(), 0x1a66 | 0x1a68) {
                    "ROG Keris Wireless AimPoint".to_string()
                } else if !product.is_empty() {
                    product.to_string()
                } else if rog {
                    "ROG mouse".to_string()
                } else {
                    "Razer mouse".to_string()
                };
                let _ = proxy.send_event(AppEvent::DeviceUpdate(DeviceUpdate {
                    id: format!(
                        "hid:{:04x}:{:04x}:{:?}",
                        vid,
                        info.product_id(),
                        DeviceKind::Mouse
                    ),
                    name,
                    source: if charging {
                        "USB HID (charging)".to_string()
                    } else {
                        "USB HID".to_string()
                    },
                    percent: Some(percent),
                    kind: DeviceKind::Mouse,
                }));
            }
        }
        std::thread::sleep(Duration::from_secs(60));
    }
}

fn rog_battery(device: &hidapi::HidDevice) -> Option<(u8, bool)> {
    for report_id in [0x00u8, 0x03] {
        let mut req = [0u8; 65];
        req[0] = report_id;
        req[1] = 0x12;
        req[2] = 0x07;
        let frame: &[u8] = if report_id == 0 { &req[..] } else { &req[..64] };
        for attempt in 0..2 {
            let sent = if attempt == 0 {
                device.write(frame).is_ok()
            } else {
                device.send_output_report(frame).is_ok()
            };
            if !sent {
                continue;
            }
            for _ in 0..5 {
                let mut buf = [0u8; 64];
                let Ok(n) = device.read_timeout(&mut buf, 160) else {
                    break;
                };
                if n == 0 {
                    break;
                }
                if let Some(reading) = rog_parse(&buf[..n]) {
                    return Some(reading);
                }
            }
        }
    }
    None
}

fn rog_parse(buf: &[u8]) -> Option<(u8, bool)> {
    if buf.len() < 12 {
        return None;
    }
    // Reply is `12 07 ...`, optionally prefixed by report id 00/03.
    let (pct, chg, mv) = if buf[0] == 0x12 && buf[1] == 0x07 {
        (
            buf[4],
            buf[9],
            u16::from_le_bytes([buf[7], buf[8]]),
        )
    } else if matches!(buf[0], 0x00 | 0x03) && buf[1] == 0x12 && buf[2] == 0x07 {
        (
            buf[5],
            buf[10],
            u16::from_le_bytes([buf[8], buf[9]]),
        )
    } else {
        return None;
    };
    if pct == 0 && chg == 0 {
        return None;
    }
    let percent = if pct <= 4 && chg == 0 && !(2500..=5000).contains(&mv) {
        pct * 25
    } else if pct <= 100 {
        pct
    } else {
        return None;
    };
    Some((percent, chg != 0))
}

fn razer_query(device: &hidapi::HidDevice, tx_id: u8, cmd_id: u8) -> Option<u8> {
    let mut req = [0u8; 91];
    // Frame: [report id, status, tx, remaining x2, protocol, size,
    // class, cmd, args...]. Verified on Viper V4 Pro (1532:00E6,
    // MI_03) by probe log 2026-12-14: status 0x02 after ~100 ms,
    // battery byte 0xFF = 100%, charging byte 0x00.
    req[2] = tx_id;
    req[6] = 0x02;
    req[7] = 0x07;
    req[8] = cmd_id;
    req[89] = req[3..88].iter().fold(0u8, |acc, b| acc ^ b);
    if device.send_feature_report(&req).is_err()
        && device.send_feature_report(&req[1..]).is_err()
    {
        return None;
    }
    for wait in [30u64, 60, 120, 200, 300, 400, 500] {
        std::thread::sleep(Duration::from_millis(wait));
        let mut buf = [0u8; 91];
        let Ok(n) = device.get_feature_report(&mut buf) else {
            continue;
        };
        if n < 90 {
            continue;
        }
        // Reply: [report id, status, tx, ..., size, class, cmd,
        // arg0, value, ...]. Ignore stale replies to earlier queries.
        if buf[7] == 0x07 && buf[8] == cmd_id && buf[2] == tx_id {
            // Status 0x02 = success; 0x05 = not supported on this tx id.
            if buf[1] == 0x02 {
                return Some(buf[10]);
            }
            if buf[1] == 0x05 {
                return None;
            }
        }
    }
    None
}

fn razer_battery(device: &hidapi::HidDevice) -> Option<(u8, bool)> {
    for tx_id in [0x1fu8, 0x3f, 0xff] {
        if let Some(raw) = razer_query(device, tx_id, 0x80) {
            let percent = ((raw as u32 * 100 + 127) / 255) as u8;
            let charging = razer_query(device, tx_id, 0x84).map(|v| v != 0).unwrap_or(false);
            return Some((percent.min(100), charging));
        }
    }
    None
}


/// Gamepad battery support (protocol details from the Octans project,
/// unverified on real hardware here):
/// - Sony DualSense / DualSense Edge / DualShock 4 (VID 054C): passive
///   input reports; level is in 10% steps. Bluetooth needs a feature
///   report 0x05 read first to switch to the full report.
/// - 8BitDo (VID 2DC8): passive input report, byte 14 = percent with
///   bit 7 = charging.
/// - Nintendo Switch Pro / Joy-Con (VID 057E): passive report 0x30,
///   battery in 25% steps.
/// - GameSir (VID 3537): Cyclone 2 / G7 Pro query `0F F2` -> reply
///   0x12 byte 36 = percent, byte 35 = charging state; Super Nova /
///   Tarantula Pro query `07 03 0A 01` -> reply byte 13 = percent.
/// - Xbox and GuliKit controllers report battery over Bluetooth
///   itself (GATT Battery Service / Windows battery property), which
///   the Bluetooth paths already read; no vendor query is sent.
fn poll_gamepads(proxy: EventLoopProxy<AppEvent>) {
    loop {
        if let Ok(api) = hidapi::HidApi::new() {
            for info in api.device_list() {
                let vid = info.vendor_id();
                let pid = info.product_id();
                let page = info.usage_page();
                let usage = info.usage();
                let sony = vid == 0x054c
                    && matches!(pid, 0x0ce6 | 0x0df2 | 0x05c4 | 0x09cc | 0x0ba0)
                    && page == 0x0001
                    && usage == 0x0005;
                let bitdo = vid == 0x2dc8 && page == 0x0001 && usage == 0x0005;
                let nintendo = vid == 0x057e
                    && matches!(pid, 0x2006 | 0x2007 | 0x2009)
                    && page == 0x0001
                    && usage == 0x0005;
                let gamesir = vid == 0x3537 && (page == 0xfff0 || page == 0x0001);
                let flydigi_v2 = vid == 0x37d7 && (page == 0xffa0 || page == 0xa0ff);
                let flydigi_v1 = matches!(vid, 0x04b4 | 0x04b5);
                if !(sony || bitdo || nintendo || gamesir || flydigi_v2 || flydigi_v1) {
                    continue;
                }
                let Ok(device) = info.open_device(&api) else {
                    continue;
                };
                let reading = if sony {
                    // Activate the full Bluetooth report; harmless on USB.
                    let mut feat = [0u8; 64];
                    feat[0] = 0x05;
                    let _ = device.get_feature_report(&mut feat);
                    read_gamepad_reports(&device, |buf| parse_sony_gamepad(pid, buf))
                } else if bitdo {
                    read_gamepad_reports(&device, parse_8bitdo_gamepad)
                } else if nintendo {
                    read_gamepad_reports(&device, parse_nintendo_gamepad)
                } else if flydigi_v2 {
                    query_flydigi_v2_gamepad(&device, pid)
                } else if flydigi_v1 {
                    query_flydigi_v1_gamepad(&device)
                } else {
                    query_gamesir_gamepad(&device)
                };
                if let Some((percent, charging)) = reading {
                    let fallback = match vid {
                        0x054c => match pid {
                            0x0ce6 => "DualSense Wireless Controller",
                            0x0df2 => "DualSense Edge",
                            _ => "DualShock 4",
                        },
                        0x2dc8 => "8BitDo Wireless Controller",
                        0x057e => match pid {
                            0x2006 => "Joy-Con (L)",
                            0x2007 => "Joy-Con (R)",
                            _ => "Switch Pro Controller",
                        },
                        0x37d7 | 0x04b4 | 0x04b5 => "Flydigi Wireless Controller",
                        _ => "GameSir Controller",
                    };
                    let name = info
                        .product_string()
                        .filter(|n| !n.trim().is_empty())
                        .unwrap_or(fallback)
                        .to_string();
                    let _ = proxy.send_event(AppEvent::DeviceUpdate(DeviceUpdate {
                        id: format!("hid:{:04x}:{:04x}:Gamepad", vid, pid),
                        name,
                        source: if charging {
                            "USB HID (charging)".to_string()
                        } else {
                            "USB HID".to_string()
                        },
                        percent: Some(percent),
                        kind: DeviceKind::Gamepad,
                    }));
                }
            }
        }
        std::thread::sleep(Duration::from_secs(60));
    }
}

fn read_gamepad_reports(
    device: &hidapi::HidDevice,
    parse: impl Fn(&[u8]) -> Option<(u8, bool)>,
) -> Option<(u8, bool)> {
    let mut buf = [0u8; 128];
    for _ in 0..30 {
        match device.read_timeout(&mut buf, 200) {
            Ok(n) if n > 0 => {
                if let Some(reading) = parse(&buf[..n]) {
                    return Some(reading);
                }
            }
            _ => break,
        }
    }
    None
}

fn parse_sony_gamepad(pid: u16, buf: &[u8]) -> Option<(u8, bool)> {
    let dualsense = matches!(pid, 0x0ce6 | 0x0df2);
    let b = if dualsense {
        if buf.first() == Some(&0x01) && buf.len() >= 54 {
            buf[53]
        } else if buf.first() == Some(&0x31) && buf.len() >= 55 {
            buf[54]
        } else {
            return None;
        }
    } else if buf.first() == Some(&0x01) && buf.len() >= 32 {
        buf[30]
    } else if buf.first() == Some(&0x11) && buf.len() >= 34 {
        buf[32]
    } else {
        return None;
    };
    let level = b & 0x0f;
    if dualsense {
        let state = (b >> 4) & 0x0f;
        if state > 0x02 || level > 10 {
            return None;
        }
        let percent = if state == 0x02 {
            100
        } else {
            (level * 10 + 5).min(100)
        };
        Some((percent, state == 0x01))
    } else {
        let cable = b & 0x10 != 0;
        if level > 11 {
            return None;
        }
        let percent = if level >= 10 { 100 } else { level * 10 + 5 };
        Some((percent, cable && level < 11))
    }
}

fn parse_8bitdo_gamepad(buf: &[u8]) -> Option<(u8, bool)> {
    if buf.len() < 15 || !matches!(buf[0], 0x01 | 0x04) {
        return None;
    }
    let raw = buf[14];
    let percent = raw & 0x7f;
    (percent <= 100).then_some((percent, raw & 0x80 != 0))
}

fn parse_nintendo_gamepad(buf: &[u8]) -> Option<(u8, bool)> {
    if buf.len() < 3 || buf[0] != 0x30 {
        return None;
    }
    let hi = (buf[2] >> 4) & 0x0f;
    let step = (hi >> 1) & 0x07;
    Some(((step * 25).min(100), hi & 0x01 != 0))
}

fn query_gamesir_gamepad(device: &hidapi::HidDevice) -> Option<(u8, bool)> {
    // Cyclone 2 / G7 Pro family.
    let mut req = [0u8; 64];
    req[0] = 0x0f;
    req[1] = 0xf2;
    if device.write(&req).is_ok() {
        let mut buf = [0u8; 128];
        for _ in 0..10 {
            match device.read_timeout(&mut buf, 120) {
                Ok(n) if n >= 37 && buf[0] == 0x12 && buf[36] <= 100 => {
                    return Some((buf[36], buf[35] == 1 || buf[35] == 2));
                }
                Ok(_) => continue,
                Err(_) => break,
            }
        }
    }
    // Super Nova / Tarantula Pro family.
    let mut req = [0u8; 32];
    req[0] = 0x07;
    req[1] = 0x03;
    req[2] = 0x0a;
    req[3] = 0x01;
    if device.write(&req).is_ok() {
        let mut buf = [0u8; 128];
        for _ in 0..10 {
            match device.read_timeout(&mut buf, 120) {
                Ok(n) if n >= 14 && buf[0] == 0x06 && buf[2] == 0x0a && buf[3] == 0x01 => {
                    if buf[13] <= 100 {
                        return Some((buf[13], false));
                    }
                }
                Ok(_) => continue,
                Err(_) => break,
            }
        }
    }
    None
}

/// Flydigi V2 (Apex 5 / Vader 5 Pro / Apex 6, VID 37D7): query
/// `5A A5 01 02` (report id 0x00, or 0x03 on Apex 5); reply
/// `5A A5 01 ...` carries state/level nibbles (20% steps, Apex 6
/// 10% steps) at byte idx+6. Protocol from the Octans project.
fn query_flydigi_v2_gamepad(device: &hidapi::HidDevice, pid: u16) -> Option<(u8, bool)> {
    let report_ids: [u8; 2] = if pid == 0x2501 { [0x03, 0x00] } else { [0x00, 0x03] };
    for rid in report_ids {
        for len in [33usize, 32] {
            let mut req = vec![0u8; len];
            req[0] = rid;
            req[1] = 0x5a;
            req[2] = 0xa5;
            req[3] = 0x01;
            req[4] = 0x02;
            if device.write(&req).is_err() {
                continue;
            }
            let mut buf = [0u8; 128];
            for _ in 0..40 {
                match device.read_timeout(&mut buf, 60) {
                    Ok(n) if n >= 17 => {
                        if let Some(reading) = parse_flydigi_v2(pid, &buf[..n]) {
                            return Some(reading);
                        }
                    }
                    Ok(_) => continue,
                    Err(_) => break,
                }
            }
        }
    }
    None
}

fn parse_flydigi_v2(pid: u16, buf: &[u8]) -> Option<(u8, bool)> {
    let p: &[u8] = if buf.first() == Some(&0x5a) {
        buf
    } else if buf.len() > 1 {
        &buf[1..]
    } else {
        return None;
    };
    if p.len() < 17 || p[0] != 0x5a || p[1] != 0xa5 || p[2] != 0x01 {
        return None;
    }
    let idx = if p[5] == 0 && p[4] != 0 { 4 } else { 5 };
    if idx + 7 > p.len() || p[idx] == 0 {
        return None;
    }
    let apex6 = pid == 0x2502 || matches!(p[idx], 149 | 150 | 152);
    let state = (p[idx + 6] >> 4) & 0x0f;
    let step = p[idx + 6] & 0x0f;
    if state > 2 || step > if apex6 { 10 } else { 5 } {
        return None;
    }
    let percent = if state == 2 {
        100
    } else {
        (step * if apex6 { 10 } else { 20 }).min(100)
    };
    Some((percent, state == 1))
}

/// Flydigi V1 (Vader 3/4 Pro, Apex 3/4, Direwolf 2, VID 04B4/04B5):
/// report id 5 command 0xEC; reply byte 15 = 0xEC, byte 11 carries
/// state/level nibbles in 20% steps. Protocol from Octans.
fn query_flydigi_v1_gamepad(device: &hidapi::HidDevice) -> Option<(u8, bool)> {
    for len in [12usize, 32, 64] {
        let mut req = vec![0u8; len];
        req[0] = 0x05;
        req[1] = 0xec;
        if device.write(&req).is_err() {
            continue;
        }
        let mut buf = [0u8; 128];
        for _ in 0..40 {
            match device.read_timeout(&mut buf, 60) {
                Ok(n) if n >= 16 => {
                    let b = &buf[..n];
                    if b[15] != 0xec || b[3] == 0 {
                        continue;
                    }
                    let raw = b[11];
                    let state = (raw >> 4) & 0x0f;
                    let step = raw & 0x0f;
                    if state <= 2 && step <= 5 && !(state == 1 && step == 0) {
                        let percent = if state == 2 { 100 } else { step * 20 };
                        return Some((percent.min(100), state == 1));
                    }
                }
                Ok(_) => continue,
                Err(_) => break,
            }
        }
    }
    None
}

async fn discover_bluetooth(
    proxy: winit::event_loop::EventLoopProxy<AppEvent>,
) {
    loop {
        let mut updates: Vec<DeviceUpdate> = Vec::new();
        if let Ok(manager) = Manager::new().await {
            if let Ok(adapters) = manager.adapters().await {
                for adapter in adapters {
                    // A short scan refreshes the peripheral list; only
                    // devices already connected to Windows get an icon.
                    // Scanned or merely paired devices are ignored, and
                    // the app never initiates a connection itself.
                    let _ = adapter.start_scan(ScanFilter::default()).await;
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    let _ = adapter.stop_scan().await;

                    if let Ok(peripherals) = adapter.peripherals().await {
                        for peripheral in peripherals {
                            if !peripheral.is_connected().await.unwrap_or(false) {
                                continue;
                            }
                            let Ok(properties) = peripheral.properties().await else {
                                continue;
                            };
                            let Some(name) =
                                properties.and_then(|value| value.local_name)
                            else {
                                continue;
                            };
                            let percent = read_battery_level(&peripheral).await;
                            // A connected Bluetooth device that is not a
                            // mouse/keyboard/gamepad is almost always
                            // headphones or earbuds, whose names rarely
                            // say so (e.g. "GOOJODOQ FB033").
                            let kind = match kind_from_name(&name) {
                                DeviceKind::Generic => DeviceKind::Headphones,
                                kind => kind,
                            };
                            updates.push(DeviceUpdate {
                                id: format!("ble:{}", peripheral.id()),
                                kind,
                                name,
                                source: "Bluetooth (Battery Service)".to_string(),
                                percent,
                            });
                        }
                    }
                }
            }
        }
        if proxy
            .send_event(AppEvent::BluetoothDevices(updates))
            .is_err()
        {
            return;
        }
        tokio::time::sleep(Duration::from_secs(6)).await;
    }
}

async fn read_battery_level(peripheral: &btleplug::platform::Peripheral) -> Option<u8> {
    use btleplug::api::Peripheral as _;

    peripheral.discover_services().await.ok()?;
    for characteristic in peripheral.characteristics() {
        if characteristic.service_uuid == BATTERY_SERVICE_UUID
            && characteristic.uuid == BATTERY_LEVEL_UUID
        {
            let value = peripheral.read(&characteristic).await.ok()?;
            return value.first().copied();
        }
    }
    None
}

fn tooltip_text(update: &DeviceUpdate) -> String {
    match update.percent {
        Some(percent) => format!("{} — {}% — {}", update.name, percent, update.source),
        None => {
            let lower = update.name.to_lowercase();
            let wireless = lower.contains("receiver")
                || lower.contains("wireless")
                || update.source.starts_with("Bluetooth");
            if wireless {
                format!("{} — Battery unavailable — {}", update.name, update.source)
            } else {
                // Wired / no-battery device: just name and connection.
                format!("{} — {}", update.name, update.source)
            }
        }
    }
}

fn create_tray_menu(autostart: bool) -> Menu {
    let menu = Menu::new();
    let autostart_item = CheckMenuItem::with_id(
        AUTOSTART_MENU_ID,
        "Start with Windows",
        true,
        autostart,
        None,
    );
    let exit_item = MenuItem::with_id(EXIT_MENU_ID, "Exit", true, None);
    let _ = menu.append(&autostart_item);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&exit_item);
    menu
}

/// Autostart lives in the per-user Run key; no admin rights needed and
/// the user can also remove it from Task Manager > Startup apps.
fn autostart_enabled() -> bool {
    run_reg(&["query", RUN_KEY, "/v", "BatteryTray"])
}

fn set_autostart(enable: bool) {
    if enable {
        if let Ok(exe) = std::env::current_exe() {
            let value = format!("\"{}\"", exe.display());
            run_reg(&[
                "add", RUN_KEY, "/v", "BatteryTray", "/t", "REG_SZ", "/d", &value, "/f",
            ]);
        }
    } else {
        run_reg(&["delete", RUN_KEY, "/v", "BatteryTray", "/f"]);
    }
}

/// Run reg.exe without flashing a console window. The app itself has no
/// console (windows_subsystem), so a plain Command would pop a CMD
/// window for every call.
fn run_reg(args: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("reg")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

/// Scan Windows PnP for USB peripherals HID cannot see (USB storage,
/// printers, DACs without a control interface...). Runs through
/// PowerShell's Get-PnpDevice once a minute; present devices only, so
/// unplugging removes the icon on the next scan.
fn poll_pnp_devices(proxy: EventLoopProxy<AppEvent>) {
    loop {
        if let Some(updates) = scan_pnp_devices() {
            if proxy.send_event(AppEvent::PnpDevices(updates)).is_err() {
                return;
            }
        }
        std::thread::sleep(Duration::from_secs(6));
    }
}

fn scan_pnp_devices() -> Option<Vec<DeviceUpdate>> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let script = concat!(
        "Get-PnpDevice -PresentOnly | Where-Object { ",
        "$_.InstanceId -like 'USB\\VID_*' -or ",
        "($_.Class -eq 'DiskDrive' -and $_.FriendlyName -match 'USB') } | ",
        "ForEach-Object { \"$($_.Class)|$($_.FriendlyName)|$($_.InstanceId)\" }; ",
        "$all = Get-PnpDevice -PresentOnly; ",
        "$connected = @(); ",
        "foreach ($d in $all | Where-Object { $_.InstanceId -like 'BTHENUM\\DEV_*' }) { ",
        "$conn = (Get-PnpDeviceProperty -InstanceId $d.InstanceId ",
        "-KeyName '{83DA6326-97A6-4088-9453-A1923F573B29} 15' ",
        "-ErrorAction SilentlyContinue).Data; ",
        "if ($conn -ne $true) { continue }; ",
        "$addr = (($d.InstanceId -split 'DEV_')[1] -split '\\\\')[0]; ",
        "$connected += $addr; ",
        "$cont = (Get-PnpDeviceProperty -InstanceId $d.InstanceId ",
        "-KeyName '{83DA6326-97A6-4088-9453-A1923F573B29} 2' ",
        "-ErrorAction SilentlyContinue).Data; ",
        "$pct = ''; ",
        "foreach ($sib in $all | Where-Object { $_.InstanceId -like 'BTH*' -or $_.InstanceId -like 'HID*' }) { ",
        "if ($sib.InstanceId -notmatch $addr) { ",
        "$sc = (Get-PnpDeviceProperty -InstanceId $sib.InstanceId ",
        "-KeyName '{83DA6326-97A6-4088-9453-A1923F573B29} 2' ",
        "-ErrorAction SilentlyContinue).Data; ",
        "if ($null -eq $cont -or $sc -ne $cont) { continue } }; ",
        "$v = (Get-PnpDeviceProperty -InstanceId $sib.InstanceId ",
        "-KeyName '{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2' ",
        "-ErrorAction SilentlyContinue).Data; ",
        "if ($null -ne $v) { $pct = $v; break } }; ",
        "\"BT|$($d.FriendlyName)|$addr|$pct\" }; ",
        "foreach ($d in $all | Where-Object { $_.InstanceId -like 'BTH*' }) { ",
        "$conn = (Get-PnpDeviceProperty -InstanceId $d.InstanceId ",
        "-KeyName '{83DA6326-97A6-4088-9453-A1923F573B29} 15' ",
        "-ErrorAction SilentlyContinue).Data; ",
        "$known = $false; ",
        "foreach ($a in $connected) { if ($d.InstanceId -match $a) { $known = $true } }; ",
        "if ($conn -ne $true -and -not $known) { continue }; ",
        "$v = (Get-PnpDeviceProperty -InstanceId $d.InstanceId ",
        "-KeyName '{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2' ",
        "-ErrorAction SilentlyContinue).Data; ",
        "if ($null -ne $v -and $d.FriendlyName) { ",
        "\"BT|$($d.FriendlyName)|$($d.InstanceId)|$v\" } }"
    );
    let output = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);

    let mut updates: Vec<DeviceUpdate> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("BT|") {
            let mut parts = rest.splitn(3, '|');
            let (Some(name), Some(addr), Some(pct)) =
                (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let name = name
                .trim()
                .trim_end_matches(" Hands-Free AG")
                .trim_end_matches(" Avrcp Transport")
                .trim_end_matches(" Hands-Free")
                .to_string();
            let percent = pct.trim().parse::<u8>().ok().filter(|p| *p <= 100);
            if let Some(existing) = updates
                .iter_mut()
                .find(|u| u.id.starts_with("bt:") && u.name == name)
            {
                if existing.percent.is_none() && percent.is_some() {
                    existing.percent = percent;
                }
                continue;
            }
            let kind = match kind_from_name(&name) {
                DeviceKind::Generic => DeviceKind::Headphones,
                kind => kind,
            };
            updates.push(DeviceUpdate {
                id: format!("bt:{}", addr.trim().to_lowercase()),
                name,
                source: "Bluetooth".to_string(),
                percent,
                kind,
            });
            continue;
        }
        let mut parts = line.splitn(3, '|');
        let (Some(class), Some(name), Some(instance)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let name = name.trim();
        let lower = name.to_lowercase();
        // Infrastructure and duplicates of HID/Bluetooth handling.
        if matches!(class, "HIDClass" | "Bluetooth" | "SCSIAdapter")
            || lower.contains("composite device")
            || lower.contains("root hub")
            || lower.contains("generic") && lower.contains("hub")
            || lower.contains("usb input device")
            || lower.contains("ite device")
            || is_virtual_device(name, "")
        {
            continue;
        }
        // Only audio converters keep a USB icon from this scan;
        // other USB peripherals and external drives are skipped.
        if class == "DiskDrive" || !is_audio_converter(name, "") {
            continue;
        }
        let id = if class == "DiskDrive" {
            let slug: String = lower
                .chars()
                .map(|c| if c.is_alphanumeric() { c } else { '-' })
                .collect();
            format!("pnp:disk:{}", slug.trim_matches('-'))
        } else {
            let vid = extract_id_part(instance, "VID_");
            let pid = extract_id_part(instance, "PID_");
            match (vid, pid) {
                (Some(vid), Some(pid)) => format!("pnp:{}:{}", vid, pid),
                _ => continue,
            }
        };
        if updates.iter().any(|u: &DeviceUpdate| u.id == id) {
            continue;
        }
        updates.push(DeviceUpdate {
            id,
            name: name.to_string(),
            source: "USB".to_string(),
            percent: None,
            kind: DeviceKind::Usb,
        });
    }
    Some(updates)
}

fn extract_id_part(instance: &str, marker: &str) -> Option<String> {
    let start = instance.find(marker)? + marker.len();
    let value: String = instance[start..]
        .chars()
        .take_while(|c| c.is_ascii_hexdigit())
        .collect();
    if value.is_empty() {
        None
    } else {
        Some(value.to_lowercase())
    }
}

fn device_icon(kind: DeviceKind, percent: Option<u8>) -> Result<Icon, tray_icon::BadIcon> {
    let width = 32i32;
    let height = 32i32;
    let mut rgba = vec![0u8; (width * height * 4) as usize];

    // Fill colour shows battery state; white outline keeps the shape
    // readable on light and dark taskbars.
    let fill: [u8; 4] = match percent {
        Some(p) if p <= 20 => [230, 60, 50, 255],
        Some(p) if p <= 50 => [240, 160, 40, 255],
        Some(_) => [60, 200, 90, 255],
        None => [150, 150, 160, 255],
    };
    let outline: [u8; 4] = [255, 255, 255, 255];
    let dark: [u8; 4] = [35, 35, 40, 255];

    macro_rules! px {
        ($x:expr, $y:expr, $c:expr) => {{
            let (x, y) = ($x, $y);
            if (0..width).contains(&x) && (0..height).contains(&y) {
                let i = ((y * width + x) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&$c);
            }
        }};
    }
    macro_rules! rect {
        ($x0:expr, $y0:expr, $x1:expr, $y1:expr, $c:expr) => {
            for y in $y0..=$y1 {
                for x in $x0..=$x1 {
                    px!(x, y, $c);
                }
            }
        };
    }
    // Rounded-rectangle test used for mouse / keyboard / gamepad bodies.
    let in_rounded = |x: i32, y: i32, x0: i32, y0: i32, x1: i32, y1: i32, r: i32| -> bool {
        if x < x0 || x > x1 || y < y0 || y > y1 {
            return false;
        }
        let r = r.min((x1 - x0) / 2).min((y1 - y0) / 2);
        let cx = x.clamp(x0 + r, x1 - r);
        let cy = y.clamp(y0 + r, y1 - r);
        (x - cx) * (x - cx) + (y - cy) * (y - cy) <= r * r
    };

    match kind {
        DeviceKind::Mouse => {
            for y in 0..height {
                for x in 0..width {
                    if in_rounded(x, y, 9, 2, 22, 29, 7) {
                        let edge = !in_rounded(x, y, 11, 4, 20, 27, 6);
                        px!(x, y, if edge { outline } else { fill });
                    }
                }
            }
            // Button split and scroll wheel.
            rect!(15, 4, 16, 12, dark);
            rect!(14, 7, 17, 11, outline);
            rect!(15, 8, 16, 10, dark);
        }
        DeviceKind::Keyboard => {
            for y in 0..height {
                for x in 0..width {
                    if in_rounded(x, y, 1, 8, 30, 24, 3) {
                        let edge = !in_rounded(x, y, 3, 10, 28, 22, 2);
                        px!(x, y, if edge { outline } else { fill });
                    }
                }
            }
            // Key dots and spacebar.
            for row in 0..2 {
                for col in 0..6 {
                    rect!(5 + col * 4, 12 + row * 4, 6 + col * 4, 13 + row * 4, dark);
                }
            }
            rect!(10, 20, 21, 21, dark);
        }
        DeviceKind::Headphones => {
            // Headband arc.
            for y in 0..height {
                for x in 0..width {
                    let dx = x - 16;
                    let dy = y - 18;
                    let d2 = dx * dx + dy * dy;
                    if y <= 18 && (110..=170).contains(&d2) {
                        px!(x, y, outline);
                    }
                }
            }
            // Ear cups.
            rect!(2, 15, 7, 27, outline);
            rect!(3, 16, 6, 26, fill);
            rect!(24, 15, 29, 27, outline);
            rect!(25, 16, 28, 26, fill);
        }
        DeviceKind::Gamepad => {
            for y in 0..height {
                for x in 0..width {
                    if in_rounded(x, y, 2, 9, 29, 24, 7) {
                        let edge = !in_rounded(x, y, 4, 11, 27, 22, 6);
                        px!(x, y, if edge { outline } else { fill });
                    }
                }
            }
            // D-pad and buttons.
            rect!(8, 14, 9, 19, dark);
            rect!(6, 16, 11, 17, dark);
            rect!(22, 13, 23, 14, dark);
            rect!(25, 16, 26, 17, dark);
            rect!(19, 16, 20, 17, dark);
            rect!(22, 19, 23, 20, dark);
        }
        DeviceKind::Usb => {
            // USB plug: metal connector on top, cable below, trident mark.
            rect!(10, 2, 21, 12, outline);
            rect!(12, 4, 19, 10, dark);
            rect!(13, 5, 14, 7, outline);
            rect!(17, 5, 18, 7, outline);
            rect!(8, 12, 23, 20, fill);
            rect!(14, 20, 17, 29, fill);
            // Trident dots on the body.
            rect!(15, 14, 16, 18, dark);
            rect!(11, 15, 12, 16, dark);
            rect!(19, 15, 20, 16, dark);
        }
        DeviceKind::Generic => {
            // Battery outline with level fill.
            rect!(3, 10, 26, 21, outline);
            rect!(5, 12, 24, 19, dark);
            rect!(27, 13, 29, 18, outline);
            let level = percent.unwrap_or(0) as i32;
            let filled = 5 + (20 * level / 100);
            if level > 0 {
                rect!(5, 12, filled.min(24), 19, fill);
            }
        }
    }

    Icon::from_rgba(rgba, width as u32, height as u32)
}

fn create_unknown_icon() -> Icon {
    let rgba = vec![128u8; 32 * 32 * 4];
    Icon::from_rgba(rgba, 32, 32).expect("valid generated icon")
}
