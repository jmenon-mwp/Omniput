//! The notification-area icon, menu and notifications, in plain Win32.
//! Implements the core's `Tray`. Shows names and states, never input.

use omniput_core::Target;
use omniput_core::platform::{Tray, TrayState};
use std::sync::OnceLock;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_NOSOUND, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use super::{AppEvent, Waker};

const WM_TRAY: u32 = WM_APP + 1;
const ID_SWITCH: usize = 100; // + slot
const ID_PAIR: usize = 200;
const ID_QUIT: usize = 201;
const ID_ARRANGE: usize = 202;

static WAKER: OnceLock<Waker> = OnceLock::new();
static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();

pub enum Choice {
    Switch(u8),
    Arrange,
    Pair,
    StopPairing,
    Quit,
}

struct Icons {
    here: HICON,
    remote: HICON,
    alone: HICON,
    pairing: HICON,
}

pub struct WinTray {
    hwnd: HWND,
    icons: Icons,
    state: TrayState,
    pairing: bool,
}

impl WinTray {
    pub fn new(waker: Waker) -> Result<WinTray, String> {
        let _ = WAKER.set(waker);
        let _ = TASKBAR_CREATED.set(unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
        let hwnd = unsafe {
            let module = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(tray_proc),
                hInstance: module.into(),
                lpszClassName: w!("OmniputTray"),
                ..Default::default()
            };
            RegisterClassW(&class);
            // A hidden top-level window: the menu needs one to own it.
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("OmniputTray"),
                w!("Omniput"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                None,
                None,
                Some(module.into()),
                None,
            )
            .map_err(|e| format!("creating the tray window: {e}"))?
        };
        let tray = WinTray {
            hwnd,
            icons: Icons {
                here: make_icon(0x2F6FED),
                remote: make_icon(0x1E9E5A),
                alone: make_icon(0x8A8F98),
                pairing: make_icon(0xE8A317),
            },
            state: TrayState {
                target: Target::Here,
                computers: vec![],
            },
            pairing: false,
        };
        tray.call(NIM_ADD, &tray.base());
        Ok(tray)
    }

    pub fn set_pairing(&mut self, on: bool) {
        self.pairing = on;
        self.refresh();
    }

    /// Explorer restarted: put the icon back.
    pub fn re_add(&self) {
        self.call(NIM_ADD, &self.base());
    }

    pub fn remove(&self) {
        self.call(NIM_DELETE, &self.base());
    }

    /// Show the menu at the pointer and return what was chosen.
    pub fn menu(&self) -> Option<Choice> {
        let here = self.state.target == Target::Here;
        unsafe {
            let menu = CreatePopupMenu().ok()?;
            let add = |flags: MENU_ITEM_FLAGS, id: usize, text: &str| {
                let text = wide(text);
                let _ = AppendMenuW(menu, flags, id, PCWSTR(text.as_ptr()));
            };
            add(MF_STRING | MF_GRAYED, 0, &self.status());
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            for (i, (name, connected)) in self.state.computers.iter().enumerate() {
                let mut label = format!("Switch to {name}  (Ctrl+Alt+{})", i + 2);
                if !connected {
                    label.push_str("  - not connected");
                }
                let flags = if here {
                    MF_STRING
                } else {
                    MF_STRING | MF_GRAYED
                };
                add(flags, ID_SWITCH + i + 1, &label);
            }
            add(MF_STRING | MF_GRAYED, 0, "To come back, press Ctrl+Alt+1");
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            if !self.state.computers.is_empty() {
                add(MF_STRING, ID_ARRANGE, "Computer layout...");
            }
            if self.pairing {
                add(MF_STRING, ID_PAIR, "Stop pairing");
            } else if self.state.computers.len() < omniput_core::MAX_TARGETS as usize {
                add(MF_STRING, ID_PAIR, "Pair a new computer...");
            }
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            add(MF_STRING, ID_QUIT, "Quit Omniput");

            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let _ = SetForegroundWindow(self.hwnd);
            let chosen = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                p.x,
                p.y,
                Some(0),
                self.hwnd,
                None,
            )
            .0 as usize;
            let _ = PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);
            match chosen {
                ID_QUIT => Some(Choice::Quit),
                ID_ARRANGE => Some(Choice::Arrange),
                ID_PAIR if self.pairing => Some(Choice::StopPairing),
                ID_PAIR => Some(Choice::Pair),
                n if n > ID_SWITCH && n <= ID_SWITCH + 8 => {
                    Some(Choice::Switch((n - ID_SWITCH) as u8))
                }
                _ => None,
            }
        }
    }

    fn status(&self) -> String {
        if self.pairing {
            return "Pairing: add this PC from the other computer's Bluetooth settings".into();
        }
        match self.state.target {
            Target::Remote(slot) => format!(
                "Keyboard and mouse: {}",
                self.state
                    .computers
                    .get(slot as usize - 1)
                    .map_or("?", |c| c.0.as_str())
            ),
            Target::Here if self.state.computers.iter().any(|c| c.1) => {
                "Keyboard and mouse: this computer".into()
            }
            Target::Here if self.state.computers.is_empty() => "No computer paired yet".into(),
            Target::Here => "No other computer connected".into(),
        }
    }

    fn refresh(&self) {
        let mut data = self.base();
        data.uFlags |= NIF_ICON | NIF_TIP;
        data.hIcon = if self.pairing {
            self.icons.pairing
        } else {
            match self.state.target {
                Target::Remote(_) => self.icons.remote,
                Target::Here if self.state.computers.iter().any(|c| c.1) => self.icons.here,
                Target::Here => self.icons.alone,
            }
        };
        copy(&mut data.szTip, &format!("Omniput - {}", self.status()));
        self.call(NIM_MODIFY, &data);
    }

    fn base(&self) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: self.icons.alone,
            ..Default::default()
        };
        copy(&mut data.szTip, "Omniput");
        data
    }

    fn call(&self, what: windows::Win32::UI::Shell::NOTIFY_ICON_MESSAGE, data: &NOTIFYICONDATAW) {
        unsafe {
            let _ = Shell_NotifyIconW(what, data);
        }
    }
}

impl Tray for WinTray {
    fn show(&mut self, state: &TrayState) {
        self.state = state.clone();
        self.refresh();
    }

    fn notify(&mut self, title: &str, body: &str) {
        let mut data = self.base();
        data.uFlags = NIF_INFO;
        data.dwInfoFlags = NIIF_INFO | NIIF_NOSOUND;
        copy(&mut data.szInfoTitle, title);
        copy(&mut data.szInfo, if body.is_empty() { " " } else { body });
        self.call(NIM_MODIFY, &data);
    }
}

unsafe extern "system" fn tray_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let send = |e| {
        if let Some(w) = WAKER.get() {
            w.send(e)
        }
    };
    if msg == WM_TRAY {
        if matches!(lparam.0 as u32, WM_LBUTTONUP | WM_RBUTTONUP) {
            send(AppEvent::TrayClicked);
        }
        return LRESULT(0);
    }
    if Some(&msg) == TASKBAR_CREATED.get() {
        send(AppEvent::TaskbarRestarted);
        return LRESULT(0);
    }
    if msg == WM_QUERYENDSESSION || msg == WM_ENDSESSION {
        send(AppEvent::Quit);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Copy into a fixed, NUL-terminated UTF-16 field, cutting if needed.
fn copy(field: &mut [u16], text: &str) {
    let mut n = 0;
    let room = field.len() - 1;
    for (slot, unit) in field.iter_mut().zip(text.encode_utf16()).take(room) {
        *slot = unit;
        n += 1;
    }
    field[n] = 0;
}

/// The logo's small form (assets/logo/omniput-icon-small.svg): a key with a
/// pointer leaving it, on a tile in the state's color.
fn make_icon(rgb: u32) -> HICON {
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64);
    let pixels = draw_mark(size, rgb);
    unsafe {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let Ok(color) = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
            return LoadIconW(None, IDI_APPLICATION).unwrap_or_default();
        };
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u32, pixels.len());
        let mask = CreateBitmap(size, size, 1, 1, None);
        let icon = CreateIconIndirect(&ICONINFO {
            fIcon: true.into(),
            hbmMask: mask,
            hbmColor: color,
            ..Default::default()
        })
        .unwrap_or_default();
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        icon
    }
}

/// Pointer outline in the logo's 512-unit space.
const POINTER: [(f32, f32); 7] = [
    (250.0, 214.0),
    (250.0, 450.0),
    (304.0, 398.0),
    (344.0, 484.0),
    (388.0, 464.0),
    (348.0, 380.0),
    (424.0, 376.0),
];

fn in_round_rect(x: f32, y: f32, (left, top, w, h, r): (f32, f32, f32, f32, f32)) -> bool {
    if x < left || y < top || x > left + w || y > top + h {
        return false;
    }
    let cx = x.clamp(left + r, left + w - r);
    let cy = y.clamp(top + r, top + h - r);
    (x - cx).powi(2) + (y - cy).powi(2) <= r * r
}

fn in_polygon(x: f32, y: f32, poly: &[(f32, f32)]) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let ((xi, yi), (xj, yj)) = (poly[i], poly[j]);
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn near_edge(x: f32, y: f32, poly: &[(f32, f32)], width: f32) -> bool {
    (0..poly.len()).any(|i| {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let t = (((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        (x - a.0 - t * dx).powi(2) + (y - a.1 - t * dy).powi(2) <= width * width
    })
}

/// Premultiplied BGRA pixels, 4x4 samples per pixel for smooth edges.
fn draw_mark(size: i32, tile: u32) -> Vec<u32> {
    const KEY: u32 = 0xFFFFFF;
    const MINT: u32 = 0x5EEAD4;
    const NAVY: u32 = 0x1B2C86;
    let scale = 512.0 / size as f32;
    let mut out = vec![0u32; (size * size) as usize];
    for py in 0..size {
        for px in 0..size {
            let (mut a, mut r, mut g, mut b) = (0u32, 0u32, 0u32, 0u32);
            for sy in 0..4 {
                for sx in 0..4 {
                    let x = (px as f32 + (sx as f32 + 0.5) / 4.0) * scale;
                    let y = (py as f32 + (sy as f32 + 0.5) / 4.0) * scale;
                    let color = if in_polygon(x, y, &POINTER) {
                        if near_edge(x, y, &POINTER, 11.0) {
                            NAVY
                        } else {
                            MINT
                        }
                    } else if near_edge(x, y, &POINTER, 11.0) {
                        NAVY
                    } else if in_round_rect(x, y, (72.0, 80.0, 248.0, 248.0, 52.0)) {
                        KEY
                    } else if in_round_rect(x, y, (0.0, 0.0, 512.0, 512.0, 104.0)) {
                        tile
                    } else {
                        continue;
                    };
                    a += 1;
                    r += (color >> 16) & 0xFF;
                    g += (color >> 8) & 0xFF;
                    b += color & 0xFF;
                }
            }
            // average over 16 samples; transparent samples count as black
            out[(py * size + px) as usize] =
                ((a * 255 / 16) << 24) | ((r / 16) << 16) | ((g / 16) << 8) | (b / 16);
        }
    }
    out
}
