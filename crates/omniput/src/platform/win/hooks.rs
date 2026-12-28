//! Local keyboard and mouse: low-level hooks on a thread of their own.
//! Implements the core's `InputCapture`.
//!
//! The hooks always report keys and buttons (the core needs them for the
//! hotkeys and to know what is held). While captured they swallow
//! everything, so this PC sees nothing and the cursor stays put; mouse
//! motion then comes from Raw Input, which gives the mouse's own counts
//! without pointer acceleration or screen edges. If Raw Input is silent the
//! hook's own positions are used instead.
//!
//! While not captured, the mouse's own motion also feeds an [`EdgeWatch`]:
//! a push against the switching half of an outer screen edge sends
//! `Event::Edge`. That reads the pointer position and the monitors, never
//! keys.
//!
//! Events injected by software (on-screen keyboards, remote tools) are left
//! alone and never forwarded. Nothing here records or logs keys.
//!
//! Callbacks must return fast or Windows removes the hook, so they only
//! queue events for the main loop.

use std::cell::RefCell;
use std::collections::HashSet;
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use omniput_core::event::{Event, InputEvent, MouseButton};
use omniput_core::keymap::{self, Usage};
use omniput_core::layout::{EdgeWatch, Rect, Side, Zones};
use omniput_core::platform::InputCapture;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_NUMLOCK, VK_PAUSE};
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, MOUSE_MOVE_ABSOLUTE, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER,
    RID_INPUT, RIDEV_INPUTSINK, RIM_TYPEMOUSE, RegisterRawInputDevices,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use super::{AppEvent, Waker, now};

/// Raw Input counts as working if it delivered motion this recently.
const RAW_FRESH_MS: u64 = 250;

struct Shared {
    waker: Waker,
    captured: AtomicBool,
    /// Where the cursor was when capture started (for the fallback).
    pinned: Mutex<Option<POINT>>,
    last_raw: AtomicU64,
    /// Which screen edges switch (from the layout).
    zones: Mutex<Zones>,
}

static SHARED: OnceLock<Shared> = OnceLock::new();

#[derive(Default)]
struct HookState {
    keys_down: HashSet<u8>, // to drop auto-repeat
    wheel: i32,             // sub-notch wheel remainder
    edges: EdgeWatch,
}

thread_local! {
    static STATE: RefCell<HookState> = RefCell::new(HookState::default());
}

#[derive(Debug)]
pub struct HookError(String);
impl fmt::Display for HookError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for HookError {}

pub struct Hooks;

impl Hooks {
    /// The layout changed: which screen edges switch now.
    pub fn set_zones(&self, zones: Zones) {
        if let Some(shared) = SHARED.get() {
            *shared.zones.lock().unwrap() = zones;
        }
    }
}

impl InputCapture for Hooks {
    type Error = HookError;

    fn set_captured(&mut self, captured: bool) -> Result<(), HookError> {
        let shared = SHARED
            .get()
            .ok_or_else(|| HookError("hooks not started".into()))?;
        if captured {
            let mut p = POINT::default();
            let _ = unsafe { GetCursorPos(&mut p) };
            *shared.pinned.lock().unwrap() = Some(p);
        }
        shared.captured.store(captured, Ordering::SeqCst);
        Ok(())
    }
}

/// Install the hooks on their own thread.
pub fn start(waker: Waker) -> Result<Hooks, String> {
    SHARED
        .set(Shared {
            waker,
            captured: AtomicBool::new(false),
            pinned: Mutex::new(None),
            last_raw: AtomicU64::new(0),
            zones: Mutex::new(Zones::default()),
        })
        .map_err(|_| "hooks started twice".to_string())?;
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("omniput-input".into())
        .spawn(move || {
            let installed = unsafe { install() };
            let ok = installed.is_ok();
            let _ = ready_tx.send(installed);
            if ok {
                unsafe { pump() };
            }
        })
        .map_err(|e| e.to_string())?;
    ready_rx
        .recv()
        .map_err(|_| "the input thread stopped".to_string())??;
    Ok(Hooks)
}

unsafe fn install() -> Result<(), String> {
    unsafe {
        // Real pixels for the pointer and the monitors, whatever their scaling.
        let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let module = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), Some(module.into()), 0)
            .map_err(|e| format!("installing the keyboard hook: {e}"))?;
        SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), Some(module.into()), 0)
            .map_err(|e| format!("installing the mouse hook: {e}"))?;

        // A message-only window to receive Raw Input mouse motion.
        let class = WNDCLASSW {
            lpfnWndProc: Some(raw_proc),
            hInstance: module.into(),
            lpszClassName: w!("OmniputRawInput"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("OmniputRawInput"),
            w!("Omniput input"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(module.into()),
            None,
        )
        .map_err(|e| format!("creating the input window: {e}"))?;
        let mouse = RAWINPUTDEVICE {
            usUsagePage: 0x01,
            usUsage: 0x02,
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        };
        // Without it, motion falls back to the hook's positions.
        let _ = RegisterRawInputDevices(&[mouse], size_of::<RAWINPUTDEVICE>() as u32);

        // Lock screen, Ctrl+Alt+Del and UAC prompts switch desktops; the
        // hooks see nothing there, so input comes back here.
        SetWinEventHook(
            EVENT_SYSTEM_DESKTOPSWITCH,
            EVENT_SYSTEM_DESKTOPSWITCH,
            None,
            Some(desktop_switched),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        Ok(())
    }
}

unsafe fn pump() {
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn shared() -> &'static Shared {
    SHARED.get().expect("hooks started")
}

fn post(input: InputEvent) {
    shared().waker.send(AppEvent::Core(Event::Input(input)));
}

fn captured() -> bool {
    shared().captured.load(Ordering::Relaxed)
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if k.flags.0 & LLKHF_INJECTED.0 == 0 {
            let down = matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            let extended = k.flags.0 & LLKHF_EXTENDED.0 != 0;
            let usage = match k.vkCode as u16 {
                v if v == VK_NUMLOCK.0 => Some(Usage(0x53)),
                v if v == VK_PAUSE.0 => Some(Usage(0x48)),
                _ => keymap::from_scancode(k.scanCode as u16, extended),
            };
            if let Some(usage) = usage {
                let repeat = STATE.with_borrow_mut(|s| {
                    if down {
                        !s.keys_down.insert(usage.0)
                    } else {
                        s.keys_down.remove(&usage.0);
                        false
                    }
                });
                if !repeat {
                    post(InputEvent::Key { usage, down });
                }
                if captured() {
                    return LRESULT(1);
                }
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let m = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        if m.flags & LLMHF_INJECTED == 0 {
            let captured = captured();
            let button = |button, down| post(InputEvent::Button { button, down });
            match wparam.0 as u32 {
                WM_MOUSEMOVE if captured => {
                    let raw_fresh = now().saturating_sub(shared().last_raw.load(Ordering::Relaxed))
                        < RAW_FRESH_MS;
                    if !raw_fresh && let Some(p) = *shared().pinned.lock().unwrap() {
                        let (dx, dy) = (m.pt.x - p.x, m.pt.y - p.y);
                        if dx != 0 || dy != 0 {
                            post(InputEvent::Motion { dx, dy });
                        }
                    }
                }
                WM_LBUTTONDOWN => button(MouseButton::Left, true),
                WM_LBUTTONUP => button(MouseButton::Left, false),
                WM_RBUTTONDOWN => button(MouseButton::Right, true),
                WM_RBUTTONUP => button(MouseButton::Right, false),
                WM_MBUTTONDOWN => button(MouseButton::Middle, true),
                WM_MBUTTONUP => button(MouseButton::Middle, false),
                WM_MOUSEWHEEL if captured => {
                    let delta = (m.mouseData >> 16) as i16 as i32;
                    let notches = STATE.with_borrow_mut(|s| {
                        s.wheel += delta;
                        let n = s.wheel / WHEEL_DELTA as i32;
                        s.wheel -= n * WHEEL_DELTA as i32;
                        n
                    });
                    if notches != 0 {
                        post(InputEvent::Wheel { notches });
                    }
                }
                _ => {}
            }
            if captured {
                return LRESULT(1); // includes side buttons and horizontal wheel
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn raw_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_INPUT {
        let mut raw = RAWINPUT::default();
        let mut size = size_of::<RAWINPUT>() as u32;
        let read = unsafe {
            GetRawInputData(
                HRAWINPUT(lparam.0 as _),
                RID_INPUT,
                Some(&mut raw as *mut _ as *mut _),
                &mut size,
                size_of::<RAWINPUTHEADER>() as u32,
            )
        };
        // Real devices only (injected input has no device), relative motion only.
        if read != u32::MAX
            && raw.header.dwType == RIM_TYPEMOUSE.0
            && !raw.header.hDevice.is_invalid()
        {
            let mouse = unsafe { raw.data.mouse };
            let absolute = mouse.usFlags.0 & MOUSE_MOVE_ABSOLUTE.0 != 0;
            if !absolute && (mouse.lLastX != 0 || mouse.lLastY != 0) {
                shared().last_raw.store(now(), Ordering::Relaxed);
                if captured() {
                    post(InputEvent::Motion {
                        dx: mouse.lLastX,
                        dy: mouse.lLastY,
                    });
                } else if let Some(side) = edge(mouse.lLastX, mouse.lLastY) {
                    shared().waker.send(AppEvent::Core(Event::Edge { side }));
                }
            }
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// The mouse moved this PC's pointer by (`dx`, `dy`) counts: a push against
/// a switching edge?
fn edge(dx: i32, dy: i32) -> Option<Side> {
    let zones = *shared().zones.lock().unwrap();
    if zones.is_empty() {
        return None;
    }
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) }.ok()?;
    let monitor = monitor_at(p.x, p.y)?;
    let beyond = |x, y| monitor_at(x, y).is_some();
    STATE.with_borrow_mut(|s| {
        if s.edges.zones() != zones {
            s.edges.set_zones(zones);
        }
        s.edges.motion((p.x, p.y), monitor, beyond, (dx, dy), now())
    })
}

/// The monitor holding a point, if any.
fn monitor_at(x: i32, y: i32) -> Option<Rect> {
    unsafe {
        let handle = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL);
        if handle.is_invalid() {
            return None;
        }
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(handle, &mut info).as_bool() {
            return None;
        }
        let r = info.rcMonitor;
        Some(Rect {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        })
    }
}

unsafe extern "system" fn desktop_switched(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    STATE.with_borrow_mut(|s| *s = HookState::default());
    let s = shared();
    s.waker.send(AppEvent::Core(Event::ReturnHere));
    s.waker
        .send(AppEvent::Core(Event::Input(InputEvent::Resync {
            keys: vec![],
            buttons: vec![],
        })));
}
