mod popup;

use std::{
    collections::HashMap,
    error::Error,
    mem::zeroed,
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

use autobright::config::{AppConfig, ConfigStore};
use brightness::blocking::{
    Brightness, BrightnessDevice, brightness_devices, windows::BrightnessExt,
};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu},
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, KillTimer, MSG, PostQuitMessage, SetTimer, TranslateMessage,
        WM_DISPLAYCHANGE, WM_TIMER,
    },
};

use popup::{BrightnessPopup, PopupEvent, SliderTarget};

type AppResult<T> = Result<T, Box<dyn Error>>;

const REFRESH_INTERVAL_MS: u32 = 5_000;
const RESUME_RETRY_DELAYS_MS: [u32; 4] = [1_000, 3_000, 8_000, 15_000];
const BRIGHTNESS_STEPS: [u32; 11] = [0, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100];

#[derive(Debug, Clone)]
struct MonitorSnapshot {
    id: String,
    name: String,
    brightness: Option<u32>,
}

#[derive(Clone)]
enum AppEvent {
    Menu(MenuId),
    RefreshDisplays,
    TogglePopup(POINT),
}

struct BrightnessRequest {
    target: SliderTarget,
    value: u32,
    response: Option<mpsc::SyncSender<Vec<MonitorSnapshot>>>,
}

struct BrightnessWorker {
    sender: mpsc::Sender<BrightnessRequest>,
}

#[derive(Debug, Clone)]
enum Action {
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
    popup: BrightnessPopup,
    brightness_worker: BrightnessWorker,
    resume_retries: ResumeRetryScheduler,
}

struct ThreadTimer {
    id: usize,
}

#[derive(Default)]
struct ResumeRetryScheduler {
    timer_ids: Vec<usize>,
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
        .with_menu_on_left_click(false)
        .build()?;

    let popup = BrightnessPopup::new(&monitors, config.merge_displays)?;
    let brightness_worker = BrightnessWorker::spawn();
    let (sender, receiver) = mpsc::channel::<AppEvent>();
    let menu_sender = sender.clone();
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        let _ = menu_sender.send(AppEvent::Menu(event.id));
    }));
    let click_sequence = Arc::new(AtomicU64::new(0));
    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| match event {
        TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } => {
            let sequence = click_sequence.fetch_add(1, Ordering::Relaxed) + 1;
            let click_sequence = Arc::clone(&click_sequence);
            let sender = sender.clone();
            let double_click_time = unsafe { GetDoubleClickTime() };
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(double_click_time as u64));
                if click_sequence.load(Ordering::Relaxed) == sequence {
                    let _ = sender.send(AppEvent::RefreshDisplays);
                }
            });
        }
        TrayIconEvent::DoubleClick {
            position,
            button: MouseButton::Left,
            ..
        } => {
            click_sequence.fetch_add(1, Ordering::Relaxed);
            let _ = sender.send(AppEvent::TogglePopup(POINT {
                x: position.x.round() as i32,
                y: position.y.round() as i32,
            }));
        }
        _ => {}
    }));

    let mut app = App {
        config,
        store,
        monitors,
        actions,
        tray,
        auto_apply_item,
        popup,
        brightness_worker,
        resume_retries: ResumeRetryScheduler::default(),
    };

    // A thread timer makes topology changes visible even when Windows does not send
    // WM_DISPLAYCHANGE directly to the tray icon's hidden window.
    let refresh_timer = ThreadTimer::new(REFRESH_INTERVAL_MS)?;

    let loop_result = run_message_loop(&mut app, receiver, refresh_timer.id);

    MenuEvent::set_event_handler(None::<fn(MenuEvent)>);
    TrayIconEvent::set_event_handler(None::<fn(TrayIconEvent)>);
    loop_result
}

fn run_message_loop(
    app: &mut App,
    receiver: mpsc::Receiver<AppEvent>,
    refresh_timer_id: usize,
) -> AppResult<()> {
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

        if message.hwnd == app.popup.hwnd()
            && let Some(event) =
                app.popup
                    .handle_message(message.message, message.wParam, message.lParam)
        {
            app.handle_popup_event(event)?;
        }

        while let Ok(event) = receiver.try_recv() {
            match event {
                AppEvent::Menu(id) => app.handle_menu_event(&id)?,
                AppEvent::RefreshDisplays => app.refresh_displays()?,
                AppEvent::TogglePopup(point) => {
                    app.popup.toggle_near(point);
                }
            }
        }

        if message.message == WM_DISPLAYCHANGE
            || (message.message == WM_TIMER && message.wParam == refresh_timer_id)
        {
            app.refresh_if_topology_changed()?;
        } else if message.message == WM_TIMER && app.resume_retries.take_due(message.wParam) {
            app.apply_after_power_restore()?;
        }
    }
}

impl App {
    fn handle_popup_event(&mut self, event: PopupEvent) -> AppResult<()> {
        match event {
            PopupEvent::MergeChanged(merged) => {
                self.config.merge_displays = merged;
                self.store.save(&self.config)?;
                self.popup.rebuild(&self.monitors, merged)?;
            }
            PopupEvent::PowerRestored => {
                if self.config.apply_on_start {
                    self.resume_retries.restart()?;
                }
            }
            PopupEvent::BrightnessChanged {
                target,
                value,
                finished,
            } => {
                if finished {
                    let updated = self.brightness_worker.set_and_wait(target, value)?;
                    for monitor in &updated {
                        let actual = monitor.brightness.unwrap_or(value);
                        self.config.remember(&monitor.id, &monitor.name, actual);
                    }
                    self.merge_monitor_snapshots(updated);
                    self.store.save(&self.config)?;
                } else {
                    self.brightness_worker.preview(target, value);
                }
            }
        }
        Ok(())
    }

    fn handle_menu_event(&mut self, id: &MenuId) -> AppResult<()> {
        let Some(action) = self.actions.get(id).cloned() else {
            return Ok(());
        };

        match action {
            Action::ToggleAutoApply => {
                self.config.apply_on_start = !self.config.apply_on_start;
                if !self.config.apply_on_start {
                    self.resume_retries.clear();
                }
                self.auto_apply_item.set_checked(self.config.apply_on_start);
                self.store.save(&self.config)?;
            }
            Action::Refresh => {
                self.refresh_displays()?;
            }
            Action::SetAll(value) => {
                let updated = set_all_monitors(value);
                for monitor in updated {
                    let actual = monitor.brightness.unwrap_or(value);
                    self.config.remember(monitor.id, monitor.name, actual);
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
        let became_readable = any_monitor_became_readable(&self.monitors, &monitors);

        if old_ids != new_ids || became_readable {
            if self.config.apply_on_start {
                apply_saved_preferences(&self.config);
            }
            self.refresh_menu()?;
        } else {
            self.monitors = monitors;
        }
        Ok(())
    }

    fn refresh_displays(&mut self) -> AppResult<()> {
        if self.config.apply_on_start {
            apply_saved_preferences(&self.config);
        }
        self.refresh_menu()
    }

    fn apply_after_power_restore(&mut self) -> AppResult<()> {
        if self.config.apply_on_start {
            apply_saved_preferences(&self.config);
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
        self.popup
            .rebuild(&self.monitors, self.config.merge_displays)?;
        Ok(())
    }

    fn merge_monitor_snapshots(&mut self, updated: Vec<MonitorSnapshot>) {
        for changed in updated {
            if let Some(current) = self
                .monitors
                .iter_mut()
                .find(|monitor| monitor.id == changed.id)
            {
                *current = changed;
            }
        }
    }
}

impl ThreadTimer {
    fn new(interval_ms: u32) -> AppResult<Self> {
        Ok(Self {
            id: register_thread_timer(interval_ms)?,
        })
    }
}

impl Drop for ThreadTimer {
    fn drop(&mut self) {
        unsafe {
            KillTimer(null_mut::<core::ffi::c_void>() as HWND, self.id);
        }
    }
}

impl ResumeRetryScheduler {
    fn restart(&mut self) -> AppResult<()> {
        self.clear();
        for delay in RESUME_RETRY_DELAYS_MS {
            match register_thread_timer(delay) {
                Ok(timer_id) => self.timer_ids.push(timer_id),
                Err(error) => {
                    self.clear();
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    fn take_due(&mut self, timer_id: usize) -> bool {
        let Some(index) = self.timer_ids.iter().position(|id| *id == timer_id) else {
            return false;
        };
        self.timer_ids.swap_remove(index);
        unsafe {
            KillTimer(null_mut::<core::ffi::c_void>() as HWND, timer_id);
        }
        true
    }

    fn clear(&mut self) {
        for timer_id in self.timer_ids.drain(..) {
            unsafe {
                KillTimer(null_mut::<core::ffi::c_void>() as HWND, timer_id);
            }
        }
    }
}

fn register_thread_timer(interval_ms: u32) -> AppResult<usize> {
    let id = unsafe {
        SetTimer(
            null_mut::<core::ffi::c_void>() as HWND,
            0,
            interval_ms,
            None,
        )
    };
    if id == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(id)
}

impl Drop for ResumeRetryScheduler {
    fn drop(&mut self) {
        self.clear();
    }
}

impl BrightnessWorker {
    fn spawn() -> Self {
        let (sender, receiver) = mpsc::channel::<BrightnessRequest>();
        thread::spawn(move || {
            while let Ok(mut request) = receiver.recv() {
                if request.response.is_none() {
                    while let Ok(newer) = receiver.try_recv() {
                        request = newer;
                        if request.response.is_some() {
                            break;
                        }
                    }
                }

                let updated = match &request.target {
                    SliderTarget::All => set_all_monitors(request.value),
                    SliderTarget::Monitor(id) => {
                        set_monitor(id, request.value).into_iter().collect()
                    }
                };
                if let Some(response) = request.response {
                    let _ = response.send(updated);
                }
            }
        });
        Self { sender }
    }

    fn preview(&self, target: SliderTarget, value: u32) {
        let _ = self.sender.send(BrightnessRequest {
            target,
            value,
            response: None,
        });
    }

    fn set_and_wait(&self, target: SliderTarget, value: u32) -> AppResult<Vec<MonitorSnapshot>> {
        let (response_sender, response_receiver) = mpsc::sync_channel(1);
        self.sender.send(BrightnessRequest {
            target,
            value,
            response: Some(response_sender),
        })?;
        Ok(response_receiver.recv()?)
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

fn any_monitor_became_readable(previous: &[MonitorSnapshot], current: &[MonitorSnapshot]) -> bool {
    current.iter().any(|monitor| {
        monitor.brightness.is_some()
            && previous
                .iter()
                .find(|item| item.id == monitor.id)
                .is_some_and(|item| item.brightness.is_none())
    })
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
    let rgba = include_bytes!("../resources/tray-icon.rgba").to_vec();
    Ok(Icon::from_rgba(rgba, SIZE, SIZE)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(id: &str, brightness: Option<u32>) -> MonitorSnapshot {
        MonitorSnapshot {
            id: id.into(),
            name: id.into(),
            brightness,
        }
    }

    #[test]
    fn detects_monitor_becoming_readable_after_power_on() {
        let previous = vec![monitor("display-a", None)];
        let current = vec![monitor("display-a", Some(60))];

        assert!(any_monitor_became_readable(&previous, &current));
    }

    #[test]
    fn normal_brightness_change_is_not_treated_as_reconnection() {
        let previous = vec![monitor("display-a", Some(40))];
        let current = vec![monitor("display-a", Some(60))];

        assert!(!any_monitor_became_readable(&previous, &current));
    }
}
