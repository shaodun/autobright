use std::{collections::HashMap, error::Error, mem::size_of, ptr::null_mut};

use windows_sys::Win32::{
    Foundation::{GetLastError, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM},
    Graphics::Gdi::{
        COLOR_WINDOW, DEFAULT_GUI_FONT, GetMonitorInfoW, GetStockObject, MONITOR_DEFAULTTONEAREST,
        MONITORINFO, MonitorFromPoint,
    },
    System::LibraryLoader::GetModuleHandleW,
    System::{
        Power::{
            HPOWERNOTIFY, POWERBROADCAST_SETTING, RegisterPowerSettingNotification,
            UnregisterPowerSettingNotification,
        },
        SystemServices::GUID_SESSION_DISPLAY_STATUS,
    },
    UI::{
        Controls::{
            BST_CHECKED, ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx,
            TB_THUMBPOSITION, TB_THUMBTRACK, TBM_SETPAGESIZE, TBM_SETPOS, TBM_SETRANGEMAX,
            TBM_SETRANGEMIN, TBS_AUTOTICKS,
        },
        WindowsAndMessaging::{
            BM_GETCHECK, BM_SETCHECK, BN_CLICKED, BS_AUTOCHECKBOX, CreateWindowExW,
            DEVICE_NOTIFY_WINDOW_HANDLE, DefWindowProcW, DestroyWindow, HMENU, IsWindowVisible,
            PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PBT_POWERSETTINGCHANGE, PostMessageW,
            RegisterClassW, SW_HIDE, SWP_SHOWWINDOW, SendMessageW, SetForegroundWindow,
            SetWindowPos, SetWindowTextW, ShowWindow, WM_ACTIVATE, WM_APP, WM_CLOSE, WM_COMMAND,
            WM_HSCROLL, WM_POWERBROADCAST, WM_SETFONT, WNDCLASSW, WS_BORDER, WS_CHILD,
            WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_TABSTOP, WS_VISIBLE,
        },
    },
};

use super::MonitorSnapshot;

type PopupResult<T> = Result<T, Box<dyn Error>>;

const POPUP_CLASS: &str = "AutoBrightPopupWindow";
const POPUP_WIDTH: i32 = 420;
const HEADER_HEIGHT: i32 = 76;
const ROW_HEIGHT: i32 = 66;
const BOTTOM_PADDING: i32 = 14;
const MERGE_CHECKBOX_ID: usize = 100;
const TBM_GETPOS: u32 = 0x0400;
const WM_POPUP_COMMAND: u32 = WM_APP + 1;
const WM_POPUP_HSCROLL: u32 = WM_APP + 2;
const WM_POPUP_POWER_RESTORED: u32 = WM_APP + 3;
const POWER_MONITOR_ON: u32 = 1;

#[derive(Debug, Clone)]
pub(super) enum SliderTarget {
    All,
    Monitor(String),
}

#[derive(Debug, Clone)]
pub(super) enum PopupEvent {
    MergeChanged(bool),
    PowerRestored,
    BrightnessChanged {
        target: SliderTarget,
        value: u32,
        finished: bool,
    },
}

struct SliderControl {
    target: SliderTarget,
    value_label: HWND,
}

pub(super) struct BrightnessPopup {
    hwnd: HWND,
    controls: Vec<HWND>,
    sliders: HashMap<isize, SliderControl>,
    merged: bool,
    power_notification: HPOWERNOTIFY,
    height: i32,
}

impl BrightnessPopup {
    pub(super) fn new(monitors: &[MonitorSnapshot], merged: bool) -> PopupResult<Self> {
        unsafe {
            let controls = INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_BAR_CLASSES,
            };
            if InitCommonControlsEx(&controls) == 0 {
                return Err(std::io::Error::last_os_error().into());
            }
        }

        let instance = unsafe { GetModuleHandleW(null_mut()) } as HINSTANCE;
        register_window_class(instance)?;

        let class = wide(POPUP_CLASS);
        let title = wide("AutoBright");
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP | WS_BORDER,
                0,
                0,
                POPUP_WIDTH,
                200,
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            )
        };
        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }

        let power_notification = unsafe {
            RegisterPowerSettingNotification(
                hwnd as HANDLE,
                &GUID_SESSION_DISPLAY_STATUS,
                DEVICE_NOTIFY_WINDOW_HANDLE,
            )
        };
        if power_notification == 0 {
            unsafe {
                DestroyWindow(hwnd);
            }
            return Err(std::io::Error::last_os_error().into());
        }

        let mut popup = Self {
            hwnd,
            controls: Vec::new(),
            sliders: HashMap::new(),
            merged,
            power_notification,
            height: 200,
        };
        popup.rebuild(monitors, merged)?;
        Ok(popup)
    }

    pub(super) fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub(super) fn rebuild(
        &mut self,
        monitors: &[MonitorSnapshot],
        merged: bool,
    ) -> PopupResult<()> {
        self.merged = merged;
        self.sliders.clear();
        for control in self.controls.drain(..) {
            unsafe {
                DestroyWindow(control);
            }
        }

        self.add_label("显示器亮度", 16, 12, 240, 24)?;
        let checkbox = self.add_control(
            "BUTTON",
            "合并所有显示器",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX as u32,
            16,
            40,
            230,
            24,
            MERGE_CHECKBOX_ID,
        )?;
        unsafe {
            SendMessageW(
                checkbox,
                BM_SETCHECK,
                if merged { BST_CHECKED } else { 0 } as WPARAM,
                0,
            );
        }

        let rows = if monitors.is_empty() {
            self.add_label("未发现可调节亮度的显示器", 16, HEADER_HEIGHT, 360, 24)?;
            1
        } else {
            for (index, monitor) in monitors.iter().enumerate() {
                self.add_slider_row(
                    &monitor.name,
                    monitor.brightness.unwrap_or(50),
                    if merged {
                        SliderTarget::All
                    } else {
                        SliderTarget::Monitor(monitor.id.clone())
                    },
                    HEADER_HEIGHT + index as i32 * ROW_HEIGHT,
                )?;
            }
            monitors.len() as i32
        };

        self.height = HEADER_HEIGHT + rows * ROW_HEIGHT + BOTTOM_PADDING;
        unsafe {
            SetWindowPos(
                self.hwnd,
                null_mut(),
                0,
                0,
                POPUP_WIDTH,
                self.height,
                0x0002 | 0x0004, // SWP_NOMOVE | SWP_NOZORDER
            );
        }
        Ok(())
    }

    pub(super) fn toggle_near(&self, point: POINT) {
        unsafe {
            if IsWindowVisible(self.hwnd) != 0 {
                ShowWindow(self.hwnd, SW_HIDE);
                return;
            }

            let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                rcMonitor: Default::default(),
                rcWork: Default::default(),
                dwFlags: 0,
            };
            let _ = GetMonitorInfoW(monitor, &mut info);

            let mut x = point.x - POPUP_WIDTH / 2;
            let mut y = point.y - self.height - 12;
            x = x.clamp(info.rcWork.left, info.rcWork.right - POPUP_WIDTH);
            if y < info.rcWork.top {
                y = (point.y + 12).min(info.rcWork.bottom - self.height);
            }

            SetWindowPos(
                self.hwnd,
                -1isize as HWND, // HWND_TOPMOST
                x,
                y,
                POPUP_WIDTH,
                self.height,
                SWP_SHOWWINDOW,
            );
            SetForegroundWindow(self.hwnd);
        }
    }

    pub(super) fn handle_message(
        &mut self,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<PopupEvent> {
        if message == WM_POPUP_COMMAND {
            let control_id = wparam & 0xffff;
            let notification = (wparam >> 16) as u32;
            if control_id == MERGE_CHECKBOX_ID && notification == BN_CLICKED {
                let checked = unsafe { SendMessageW(lparam as HWND, BM_GETCHECK, 0, 0) } as u32
                    == BST_CHECKED;
                return Some(PopupEvent::MergeChanged(checked));
            }
        }

        if message == WM_POPUP_POWER_RESTORED {
            return Some(PopupEvent::PowerRestored);
        }

        if message == WM_POPUP_HSCROLL {
            let slider = lparam as HWND;
            let value = unsafe { SendMessageW(slider, TBM_GETPOS, 0, 0) }.clamp(0, 100) as u32;
            let code = (wparam & 0xffff) as u32;
            let control = self.sliders.get(&(slider as isize))?;
            set_text(control.value_label, &format!("{value}%"));
            if self.merged {
                self.sync_slider_positions(value);
            }
            return Some(PopupEvent::BrightnessChanged {
                target: control.target.clone(),
                value,
                finished: !matches!(code, TB_THUMBTRACK | TB_THUMBPOSITION),
            });
        }

        None
    }

    fn sync_slider_positions(&self, value: u32) {
        for (slider, control) in &self.sliders {
            unsafe {
                SendMessageW(*slider as HWND, TBM_SETPOS, 1, value.min(100) as LPARAM);
            }
            set_text(control.value_label, &format!("{}%", value.min(100)));
        }
    }

    fn add_slider_row(
        &mut self,
        name: &str,
        brightness: u32,
        target: SliderTarget,
        y: i32,
    ) -> PopupResult<()> {
        self.add_label(name, 16, y, 320, 22)?;
        let value_label = self.add_label(&format!("{}%", brightness.min(100)), 346, y, 56, 22)?;
        let slider = self.add_control(
            "msctls_trackbar32",
            "",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | TBS_AUTOTICKS,
            12,
            y + 22,
            390,
            36,
            0,
        )?;
        unsafe {
            SendMessageW(slider, TBM_SETRANGEMIN, 0, 0);
            SendMessageW(slider, TBM_SETRANGEMAX, 0, 100);
            SendMessageW(slider, TBM_SETPAGESIZE, 0, 5);
            SendMessageW(slider, TBM_SETPOS, 1, brightness.min(100) as LPARAM);
        }
        self.sliders.insert(
            slider as isize,
            SliderControl {
                target,
                value_label,
            },
        );
        Ok(())
    }

    fn add_label(
        &mut self,
        text: &str,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    ) -> PopupResult<HWND> {
        self.add_control(
            "STATIC",
            text,
            WS_CHILD | WS_VISIBLE,
            x,
            y,
            width,
            height,
            0,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn add_control(
        &mut self,
        class: &str,
        text: &str,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        id: usize,
    ) -> PopupResult<HWND> {
        let class = wide(class);
        let text = wide(text);
        let control = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                text.as_ptr(),
                style,
                x,
                y,
                width,
                height,
                self.hwnd,
                id as HMENU,
                null_mut(),
                null_mut(),
            )
        };
        if control.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }

        unsafe {
            let font = GetStockObject(DEFAULT_GUI_FONT);
            SendMessageW(control, WM_SETFONT, font as WPARAM, 1);
        }
        self.controls.push(control);
        Ok(control)
    }
}

impl Drop for BrightnessPopup {
    fn drop(&mut self) {
        unsafe {
            if self.power_notification != 0 {
                UnregisterPowerSettingNotification(self.power_notification);
            }
            DestroyWindow(self.hwnd);
        }
    }
}

fn register_window_class(instance: HINSTANCE) -> PopupResult<()> {
    let class = wide(POPUP_CLASS);
    let window_class = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(window_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance,
        hIcon: null_mut(),
        hCursor: null_mut(),
        hbrBackground: (COLOR_WINDOW as usize + 1) as _,
        lpszMenuName: null_mut(),
        lpszClassName: class.as_ptr(),
    };
    let atom = unsafe { RegisterClassW(&window_class) };
    if atom == 0 {
        let error = unsafe { GetLastError() };
        const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;
        if error != ERROR_CLASS_ALREADY_EXISTS {
            return Err(std::io::Error::from_raw_os_error(error as i32).into());
        }
    }
    Ok(())
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_POWERBROADCAST {
        let is_system_resume =
            matches!(wparam as u32, PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND);
        let is_display_on = wparam as u32 == PBT_POWERSETTINGCHANGE
            && power_setting_value(lparam, &GUID_SESSION_DISPLAY_STATUS) == Some(POWER_MONITOR_ON);
        if is_system_resume || is_display_on {
            unsafe {
                PostMessageW(hwnd, WM_POPUP_POWER_RESTORED, 0, 0);
            }
        }
        return 1;
    }
    if message == WM_COMMAND {
        unsafe {
            PostMessageW(hwnd, WM_POPUP_COMMAND, wparam, lparam);
        }
        return 0;
    }
    if message == WM_HSCROLL {
        unsafe {
            PostMessageW(hwnd, WM_POPUP_HSCROLL, wparam, lparam);
        }
        return 0;
    }
    if message == WM_CLOSE || (message == WM_ACTIVATE && (wparam & 0xffff) == 0) {
        unsafe {
            ShowWindow(hwnd, SW_HIDE);
        }
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

fn power_setting_value(lparam: LPARAM, expected: &windows_sys::core::GUID) -> Option<u32> {
    if lparam == 0 {
        return None;
    }
    let setting = unsafe { &*(lparam as *const POWERBROADCAST_SETTING) };
    if !guid_eq(&setting.PowerSetting, expected) || setting.DataLength < size_of::<u32>() as u32 {
        return None;
    }
    Some(unsafe { (setting.Data.as_ptr() as *const u32).read_unaligned() })
}

fn guid_eq(left: &windows_sys::core::GUID, right: &windows_sys::core::GUID) -> bool {
    left.data1 == right.data1
        && left.data2 == right.data2
        && left.data3 == right.data3
        && left.data4 == right.data4
}

fn set_text(hwnd: HWND, text: &str) {
    let text = wide(text);
    unsafe {
        SetWindowTextW(hwnd, text.as_ptr());
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::zeroed;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MSG, PBT_APMRESUMEAUTOMATIC, PM_REMOVE, PeekMessageW, SendMessageW, WM_HSCROLL,
        WM_POWERBROADCAST,
    };

    fn monitors() -> Vec<MonitorSnapshot> {
        vec![
            MonitorSnapshot {
                id: "monitor-a".into(),
                name: "Monitor A".into(),
                brightness: Some(25),
            },
            MonitorSnapshot {
                id: "monitor-b".into(),
                name: "Monitor B".into(),
                brightness: Some(75),
            },
        ]
    }

    #[test]
    fn window_proc_forwards_trackbar_notifications() {
        let mut popup = BrightnessPopup::new(&monitors(), false).unwrap();
        let slider = *popup.sliders.keys().next().unwrap() as HWND;
        unsafe {
            SendMessageW(slider, TBM_SETPOS, 1, 62);
            SendMessageW(
                popup.hwnd(),
                WM_HSCROLL,
                TB_THUMBTRACK as WPARAM,
                slider as LPARAM,
            );
        }

        let mut message: MSG = unsafe { zeroed() };
        let received = unsafe {
            PeekMessageW(
                &mut message,
                popup.hwnd(),
                WM_POPUP_HSCROLL,
                WM_POPUP_HSCROLL,
                PM_REMOVE,
            )
        };
        assert_ne!(received, 0);

        let event = popup
            .handle_message(message.message, message.wParam, message.lParam)
            .unwrap();
        assert!(matches!(
            event,
            PopupEvent::BrightnessChanged {
                value: 62,
                finished: false,
                target: SliderTarget::Monitor(_),
            }
        ));
    }

    #[test]
    fn merged_mode_moves_every_slider_and_targets_all_monitors() {
        let mut popup = BrightnessPopup::new(&monitors(), true).unwrap();
        let slider = *popup.sliders.keys().next().unwrap() as HWND;
        unsafe {
            SendMessageW(slider, TBM_SETPOS, 1, 41);
        }

        let event = popup
            .handle_message(WM_POPUP_HSCROLL, TB_THUMBTRACK as WPARAM, slider as LPARAM)
            .unwrap();
        assert!(matches!(
            event,
            PopupEvent::BrightnessChanged {
                value: 41,
                finished: false,
                target: SliderTarget::All,
            }
        ));
        for slider in popup.sliders.keys() {
            let value = unsafe { SendMessageW(*slider as HWND, TBM_GETPOS, 0, 0) };
            assert_eq!(value, 41);
        }
    }

    #[test]
    fn window_proc_forwards_system_resume() {
        let mut popup = BrightnessPopup::new(&monitors(), false).unwrap();
        unsafe {
            SendMessageW(
                popup.hwnd(),
                WM_POWERBROADCAST,
                PBT_APMRESUMEAUTOMATIC as WPARAM,
                0,
            );
        }

        let mut message: MSG = unsafe { zeroed() };
        let received = unsafe {
            PeekMessageW(
                &mut message,
                popup.hwnd(),
                WM_POPUP_POWER_RESTORED,
                WM_POPUP_POWER_RESTORED,
                PM_REMOVE,
            )
        };
        assert_ne!(received, 0);
        assert!(matches!(
            popup.handle_message(message.message, message.wParam, message.lParam),
            Some(PopupEvent::PowerRestored)
        ));
    }
}
