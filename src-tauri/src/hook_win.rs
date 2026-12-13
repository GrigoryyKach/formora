//! Windows: low-level mouse and keyboard hooks that feed the trigger state machine, and the checks made
//! before the menu is shown (full-screen window in front, excluded program).
//!
//! The hook callbacks do a few comparisons on thread-local state and call `Trigger::on`. They allocate nothing
//! and take no lock. A message is sent through a channel only when the menu has to appear, disappear or switch.

use crate::trigger::{self, Act, Ev, Trigger};
use std::cell::RefCell;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::Sender;
use std::sync::OnceLock;
use std::time::Instant;
use windows_sys::Win32::Foundation::{CloseHandle, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_TAB};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// What the hook thread tells the rest of the app.
#[derive(Debug, Clone, Copy)]
pub enum HookMsg {
    Show { x: i32, y: i32, at: Instant },
    Hide,
    Release { x: i32, y: i32 },
    Mode,
}

/// Required modifier groups (`trigger::required_groups`), changed from the settings without restarting the hook.
static GROUPS: AtomicU8 = AtomicU8::new(1);
/// Hide distance in physical pixels, set by the dispatcher.
static RADIUS: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(250);
/// Set by the dispatcher when it declines to show the menu.
static REFUSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static TX: OnceLock<Sender<HookMsg>> = OnceLock::new();

thread_local! {
    static TRIG: RefCell<Trigger> = const { RefCell::new(Trigger::new()) };
}

pub fn set_groups(groups: u8) {
    GROUPS.store(groups, Ordering::Relaxed);
}

pub fn refuse() {
    REFUSE.store(true, Ordering::SeqCst);
}

pub fn set_radius(px: i32) {
    RADIUS.store(px.max(60), Ordering::Relaxed);
}

fn key_bit(vk: u32) -> Option<u8> {
    match vk as u16 {
        VK_LCONTROL => Some(trigger::L_CTRL),
        VK_RCONTROL => Some(trigger::R_CTRL),
        VK_LMENU => Some(trigger::L_ALT),
        VK_RMENU => Some(trigger::R_ALT),
        VK_LSHIFT => Some(trigger::L_SHIFT),
        VK_RSHIFT => Some(trigger::R_SHIFT),
        _ => None,
    }
}

/// Real state of the modifier keys, used at start and on every button press, so a missed key-up cannot stick.
fn held_now() -> u8 {
    let down = |vk: u16| unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000 != 0;
    let mut m = 0;
    for (vk, bit) in [(VK_LCONTROL, trigger::L_CTRL), (VK_RCONTROL, trigger::R_CTRL), (VK_LMENU, trigger::L_ALT), (VK_RMENU, trigger::R_ALT), (VK_LSHIFT, trigger::L_SHIFT), (VK_RSHIFT, trigger::R_SHIFT)] {
        if down(vk) {
            m |= bit;
        }
    }
    m
}

fn dispatch(act: Act, at: Instant) {
    let msg = match act {
        Act::None => return,
        Act::Show(x, y) => HookMsg::Show { x, y, at },
        Act::Hide => HookMsg::Hide,
        Act::Release(x, y) => HookMsg::Release { x, y },
        Act::Mode => HookMsg::Mode,
    };
    if let Some(tx) = TX.get() {
        let _ = tx.send(msg);
    }
}

/// Runs one event through the state machine; returns the action and whether the menu is visible afterwards.
fn feed(ev: Ev) -> (Act, bool) {
    TRIG.with(|t| {
        let mut t = t.borrow_mut();
        t.groups = GROUPS.load(Ordering::Relaxed);
        t.radius = RADIUS.load(Ordering::Relaxed);
        if REFUSE.swap(false, Ordering::Relaxed) {
            t.refuse();
        }
        let act = t.on(ev);
        (act, t.shown)
    })
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
        match wparam as u32 {
            WM_MOUSEMOVE => {
                let (act, _) = feed(Ev::Move(info.pt.x, info.pt.y));
                if act != Act::None {
                    dispatch(act, Instant::now());
                }
            }
            WM_LBUTTONDOWN => {
                // Re-read the modifiers: a key-up that was missed must not keep the trigger on.
                let held = held_now();
                TRIG.with(|t| t.borrow_mut().held = held);
                feed(Ev::Down(info.pt.x, info.pt.y));
            }
            WM_LBUTTONUP => {
                let (act, _) = feed(Ev::Up);
                dispatch(act, Instant::now());
            }
            WM_MOUSEWHEEL => {
                let (act, _) = feed(Ev::Toggle);
                if act == Act::Mode {
                    dispatch(act, Instant::now());
                    return 1; // the wheel belongs to the menu while it is visible
                }
            }
            _ => {}
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

unsafe extern "system" fn key_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        let down = matches!(wparam as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        if let Some(bit) = key_bit(info.vkCode) {
            let (act, _) = feed(Ev::Key { bit, down });
            dispatch(act, Instant::now());
        } else if down && info.vkCode == VK_ESCAPE as u32 {
            let (act, _) = feed(Ev::Esc);
            dispatch(act, Instant::now());
        } else if info.vkCode == VK_TAB as u32 {
            let shown = TRIG.with(|t| t.borrow().shown);
            if shown {
                if down {
                    let (act, _) = feed(Ev::Toggle);
                    dispatch(act, Instant::now());
                }
                return 1; // Tab belongs to the menu while it is visible
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

/// Starts the hook thread. Returns the thread id (to stop it with `WM_QUIT`) once the hooks are installed.
pub fn start(tx: Sender<HookMsg>, groups: u8) -> Option<u32> {
    let _ = TX.set(tx);
    set_groups(groups);
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("formora-hooks".into())
        .spawn(move || unsafe {
            let hmod = GetModuleHandleW(std::ptr::null());
            let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), hmod, 0);
            let keys = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_proc), hmod, 0);
            let ok = !mouse.is_null() && !keys.is_null();
            TRIG.with(|t| t.borrow_mut().held = held_now());
            let _ = ready_tx.send(if ok { Some(GetCurrentThreadId()) } else { None });
            if !ok {
                return;
            }
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            UnhookWindowsHookEx(mouse);
            UnhookWindowsHookEx(keys);
        })
        .ok()?;
    ready_rx.recv().ok().flatten()
}

pub fn stop(thread_id: u32) {
    unsafe {
        PostThreadMessageW(thread_id, WM_QUIT, 0, 0);
    }
}

// ───────────────────────────── foreground checks ─────────────────────────────

/// Lower-case file name of the program that owns the window in front (`photoshop.exe`).
pub fn foreground_exe() -> Option<String> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit(['\\', '/']).next().map(|s| s.to_lowercase())
    }
}

/// True when the window in front covers a whole monitor and is not the desktop (a game, a video player, a slideshow).
pub fn foreground_fullscreen() -> bool {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return false;
        }
        let mut class = [0u16; 64];
        let n = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        let class = String::from_utf16_lossy(&class[..n.max(0) as usize]);
        if matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
            return false;
        }
        let mut r: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut r) == 0 {
            return false;
        }
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut mi) == 0 {
            return false;
        }
        let m = mi.rcMonitor;
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
    }
}
