use std::{collections::HashMap, error::Error, mem::zeroed, ptr::null_mut, sync::mpsc};

use autobright::config::{AppConfig, ConfigStore};
use brightness::blocking::{
    Brightness, BrightnessDevice, brightness_devices, windows::BrightnessExt,
};
use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder,
    menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu},
};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, KillTimer, MSG, PostQuitMessage, SetTimer, TranslateMessage,
        WM_DISPLAYCHANGE, WM_TIMER,
    },
};

type AppResult<T> = Result<T, Box<dyn Error>>;

const REFRESH_TIMER_ID: usize = 1;
const REFRESH_INTERVAL_MS: u32 = 5_000;
const BRIGHTNESS_STEPS: [u32; 11] = [0, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100];

#[derive(Debug, Clone)]
struct MonitorSnapshot {
    id: String,
    name: String,
    brightness: Option<u32>,
}

#[derive(Debug, Clone)]
enum Action {
    ApplySaved,
    ToggleAutoApply,
    Refresh,
    SetAll(u32),
    SetMonitor { id: String, value: u32 },
    SaveCurrent,
    Quit,
}

struct App {
    config: AppConfig,
    store: ConfigStore,
    monitors: Vec<MonitorSnapshot>,
    actions: HashMap<MenuId, Action>,
    tray: TrayIcon,
    auto_apply_item: CheckMenuItem,
}

pub fn run() -> AppResult<()> {
    let store = ConfigStore::discover()?;
    let mut config = store.load()?;
    let mut monitors = enumerate_monitors();

    if config.monitors.is_empty() {
        remember_current(&mut config, &monitors);
        store.save(&config)?;
    } else if config.apply_on_start {
        apply_saved_preferences(&config);
        monitors = enumerate_monitors();
    }

    let (menu, actions, auto_apply_item) = build_menu(&monitors, &config)?;
    let icon = create_tray_icon()?;
    let tray = TrayIconBuilder::new()
        .with_tooltip("AutoBright - 显示器亮度")
        .with_icon(icon)
        .with_menu(Box::new(menu))
        .build()?;

    let (sender, receiver) = mpsc::channel();
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        let _ = sender.send(event.id);
    }));

    let mut app = App {
        config,
        store,
        monitors,
        actions,
        tray,
        auto_apply_item,
    };

    // A thread timer makes topology changes visible even when Windows does not send
    // WM_DISPLAYCHANGE directly to the tray icon's hidden window.
    unsafe {
        SetTimer(
            null_mut::<core::ffi::c_void>() as HWND,
            REFRESH_TIMER_ID,
            REFRESH_INTERVAL_MS,
            None,
        );
    }

    let loop_result = run_message_loop(&mut app, receiver);

    unsafe {
        KillTimer(null_mut::<core::ffi::c_void>() as HWND, REFRESH_TIMER_ID);
    }
    MenuEvent::set_event_handler(None::<fn(MenuEvent)>);
    loop_result
}

fn run_message_loop(app: &mut App, receiver: mpsc::Receiver<MenuId>) -> AppResult<()> {
    let mut message: MSG = unsafe { zeroed() };

    loop {
        let result = unsafe { GetMessageW(&mut message, null_mut(), 0, 0) };
        if result == 0 {
            return Ok(());
        }
        if result == -1 {
            return Err(std::io::Error::last_os_error().into());
        }

        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }

        while let Ok(id) = receiver.try_recv() {
            app.handle_menu_event(&id)?;
        }

        if message.message == WM_DISPLAYCHANGE
            || (message.message == WM_TIMER && message.wParam == REFRESH_TIMER_ID)
        {
            app.refresh_if_topology_changed()?;
        }
    }
}

impl App {
    fn handle_menu_event(&mut self, id: &MenuId) -> AppResult<()> {
        let Some(action) = self.actions.get(id).cloned() else {
            return Ok(());
        };

        match action {
            Action::ApplySaved => {
                apply_saved_preferences(&self.config);
                self.refresh_menu()?;
            }
            Action::ToggleAutoApply => {
                self.config.apply_on_start = !self.config.apply_on_start;
                self.auto_apply_item.set_checked(self.config.apply_on_start);
                self.store.save(&self.config)?;
            }
            Action::Refresh => {
                if self.config.apply_on_start {
                    apply_saved_preferences(&self.config);
                }
                self.refresh_menu()?;
            }
            Action::SetAll(value) => {
                let updated = set_all_monitors(value);
                for monitor in updated {
                    self.config.remember(monitor.id, monitor.name, value);
                }
                self.store.save(&self.config)?;
                self.refresh_menu()?;
            }
            Action::SetMonitor { id, value } => {
                if let Some(monitor) = set_monitor(&id, value) {
                    self.config.remember(monitor.id, monitor.name, value);
                    self.store.save(&self.config)?;
                }
                self.refresh_menu()?;
            }
            Action::SaveCurrent => {
                self.monitors = enumerate_monitors();
                remember_current(&mut self.config, &self.monitors);
                self.store.save(&self.config)?;
                self.refresh_menu()?;
            }
            Action::Quit => unsafe { PostQuitMessage(0) },
        }
        Ok(())
    }

    fn refresh_if_topology_changed(&mut self) -> AppResult<()> {
        let monitors = enumerate_monitors();
        let old_ids: Vec<_> = self.monitors.iter().map(|item| &item.id).collect();
        let new_ids: Vec<_> = monitors.iter().map(|item| &item.id).collect();

        if old_ids != new_ids {
            if self.config.apply_on_start {
                apply_saved_preferences(&self.config);
            }
            self.refresh_menu()?;
        }
        Ok(())
    }

    fn refresh_menu(&mut self) -> AppResult<()> {
        self.monitors = enumerate_monitors();
        let (menu, actions, auto_apply_item) = build_menu(&self.monitors, &self.config)?;
        self.tray.set_menu(Some(Box::new(menu)));
        self.actions = actions;
        self.auto_apply_item = auto_apply_item;
        Ok(())
    }
}

fn enumerate_monitors() -> Vec<MonitorSnapshot> {
    let mut monitors: Vec<_> = brightness_devices()
        .filter_map(Result::ok)
        .filter_map(|device| snapshot(&device))
        .collect();
    monitors.sort_by(|left, right| left.name.cmp(&right.name).then(left.id.cmp(&right.id)));
    monitors
}

fn snapshot(device: &BrightnessDevice) -> Option<MonitorSnapshot> {
    let id = stable_device_id(device)?;
    let name = device
        .friendly_device_name()
        .ok()
        .filter(|name| !name.trim().is_empty())
        .or_else(|| device.device_description().ok())
        .unwrap_or_else(|| id.clone());
    Some(MonitorSnapshot {
        id,
        name,
        brightness: device.get().ok().map(|value| value.min(100)),
    })
}

fn set_monitor(id: &str, value: u32) -> Option<MonitorSnapshot> {
    brightness_devices()
        .filter_map(Result::ok)
        .find_map(|device| {
            if stable_device_id(&device).as_deref() != Some(id) {
                return None;
            }
            device.set(value.min(100)).ok()?;
            snapshot(&device)
        })
}

fn set_all_monitors(value: u32) -> Vec<MonitorSnapshot> {
    brightness_devices()
        .filter_map(Result::ok)
        .filter_map(|device| {
            device.set(value.min(100)).ok()?;
            snapshot(&device)
        })
        .collect()
}

fn apply_saved_preferences(config: &AppConfig) {
    for device in brightness_devices().filter_map(Result::ok) {
        let Some(id) = stable_device_id(&device) else {
            continue;
        };
        if let Some(preference) = config.monitors.get(&id) {
            let _ = device.set(preference.brightness);
        }
    }
}

fn stable_device_id(device: &BrightnessDevice) -> Option<String> {
    device
        .device_path()
        .ok()
        .or_else(|| device.device_name().ok())
}

fn remember_current(config: &mut AppConfig, monitors: &[MonitorSnapshot]) {
    for monitor in monitors {
        if let Some(value) = monitor.brightness {
            config.remember(&monitor.id, &monitor.name, value);
        }
    }
}

fn build_menu(
    monitors: &[MonitorSnapshot],
    config: &AppConfig,
) -> AppResult<(Menu, HashMap<MenuId, Action>, CheckMenuItem)> {
    let menu = Menu::new();
    let mut actions = HashMap::new();

    let title = MenuItem::new(
        format!("AutoBright · {} 台显示器", monitors.len()),
        false,
        None,
    );
    menu.append(&title)?;

    let auto_apply = CheckMenuItem::new(
        "启动及显示器接入时自动应用",
        true,
        config.apply_on_start,
        None,
    );
    actions.insert(auto_apply.id().clone(), Action::ToggleAutoApply);
    menu.append(&auto_apply)?;

    let apply = MenuItem::new("立即应用已保存亮度", true, None);
    actions.insert(apply.id().clone(), Action::ApplySaved);
    menu.append(&apply)?;

    let refresh = MenuItem::new("刷新显示器", true, None);
    actions.insert(refresh.id().clone(), Action::Refresh);
    menu.append(&refresh)?;
    menu.append(&PredefinedMenuItem::separator())?;

    if monitors.is_empty() {
        menu.append(&MenuItem::new("未发现可调节亮度的显示器", false, None))?;
    } else {
        let all = Submenu::new("全部显示器", true);
        append_brightness_steps(&all, &mut actions, Action::SetAll)?;
        menu.append(&all)?;

        for monitor in monitors {
            let label = match monitor.brightness {
                Some(value) => format!("{} · {}%", monitor.name, value),
                None => format!("{} · 未知", monitor.name),
            };
            let submenu = Submenu::new(label, true);
            let id = monitor.id.clone();
            append_brightness_steps(&submenu, &mut actions, move |value| Action::SetMonitor {
                id: id.clone(),
                value,
            })?;
            menu.append(&submenu)?;
        }

        menu.append(&PredefinedMenuItem::separator())?;
        let save = MenuItem::new("保存所有显示器当前亮度", true, None);
        actions.insert(save.id().clone(), Action::SaveCurrent);
        menu.append(&save)?;
    }

    menu.append(&PredefinedMenuItem::separator())?;
    let quit = MenuItem::new("退出", true, None);
    actions.insert(quit.id().clone(), Action::Quit);
    menu.append(&quit)?;

    Ok((menu, actions, auto_apply))
}

fn append_brightness_steps(
    submenu: &Submenu,
    actions: &mut HashMap<MenuId, Action>,
    action: impl Fn(u32) -> Action,
) -> AppResult<()> {
    for value in BRIGHTNESS_STEPS {
        let item = MenuItem::new(format!("{value}%"), true, None);
        actions.insert(item.id().clone(), action(value));
        submenu.append(&item)?;
    }
    Ok(())
}

fn create_tray_icon() -> AppResult<Icon> {
    const SIZE: u32 = 32;
    let center = (SIZE as f32 - 1.0) / 2.0;
    let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);

    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let distance = (dx * dx + dy * dy).sqrt();
            let on_sun = distance <= 8.0
                || ((dx.abs() <= 1.5 || dy.abs() <= 1.5) && distance <= 14.0)
                || (((dx - dy).abs() <= 1.6 || (dx + dy).abs() <= 1.6) && distance <= 13.0);
            if on_sun {
                rgba.extend_from_slice(&[255, 190, 35, 255]);
            } else {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }

    Ok(Icon::from_rgba(rgba, SIZE, SIZE)?)
}
