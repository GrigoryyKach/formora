//! Windows: the ring as a window of its own. It is a layered popup that never takes the focus, painted by `ring` into a
//! bitmap with per-pixel alpha (`UpdateLayeredWindow`), and it is the drop target of the drag (`IDropTarget`).
//!
//! The window is created once at start and stays hidden. It costs a few kilobytes: the picture and the shadow exist
//! only while the ring is shown. All the work happens on one thread, the one that owns the window.

use crate::menu::{self, Lists, Mode};
use crate::ring::{self, Renderer, Scene};
use crate::state::{self, shared};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;
use tauri::AppHandle;
use windows::core::{implement, w, Ref};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, POINTL, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::System::Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::{IDropTarget, IDropTarget_Impl, OleInitialize, RegisterDragDrop, ReleaseStgMedium, CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, KillTimer, LoadCursorW, PostMessageW, RegisterClassW, SetTimer, SetWindowPos, ShowWindow, TranslateMessage, UpdateLayeredWindow, HWND_TOPMOST, IDC_ARROW, MA_NOACTIVATE, MSG,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WM_APP, WM_LBUTTONDOWN, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

const T_ANIM: usize = 1;
const T_DWELL: usize = 2;
/// Resting on the centre this long switches Convert and Edit (a drag cannot click).
const DWELL_MS: u32 = 400;
const ANIM_MS: f32 = 120.0;

static HWND_RING: AtomicIsize = AtomicIsize::new(0);
static QUEUE: Mutex<VecDeque<Cmd>> = Mutex::new(VecDeque::new());

pub struct ShowArgs {
    /// Window position and size are in physical pixels; `raw` is the pointer inside the window in logical pixels.
    pub left: i32,
    pub top: i32,
    pub scale: f32,
    pub raw: (f32, f32),
    pub files: Vec<PathBuf>,
    pub at: Instant,
    pub dark: bool,
    pub lang: String,
}

enum Cmd {
    Show(ShowArgs),
    Hide,
    Toggle,
}

fn post(c: Cmd) {
    let h = HWND_RING.load(Ordering::SeqCst);
    if h == 0 {
        return;
    }
    QUEUE.lock().unwrap_or_else(|e| e.into_inner()).push_back(c);
    // SAFETY: the window belongs to this process; posting is thread-safe.
    unsafe {
        let _ = PostMessageW(Some(HWND(h as *mut _)), WM_APP, WPARAM(0), LPARAM(0));
    }
}

pub fn show(a: ShowArgs) {
    post(Cmd::Show(a));
}

pub fn hide() {
    post(Cmd::Hide);
}

pub fn toggle_mode() {
    post(Cmd::Toggle);
}

// ───────────────────────────── state of the window thread ─────────────────────────────

struct Dib {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    w: i32,
    h: i32,
}

impl Drop for Dib {
    fn drop(&mut self) {
        // SAFETY: the handles were created in `Dib::new` and are released once.
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

impl Dib {
    fn new(w: i32, h: i32) -> Option<Dib> {
        // SAFETY: plain GDI calls with a valid header; `bits` stays valid as long as the bitmap lives.
        unsafe {
            let dc = CreateCompatibleDC(None);
            let info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            let old = SelectObject(dc, bmp.into());
            Some(Dib { dc, bmp, old, bits: bits as *mut u8, w, h })
        }
    }
}

struct Ui {
    app: AppHandle,
    hwnd: HWND,
    renderer: Renderer,
    visible: bool,
    files: Vec<PathBuf>,
    lists: Lists,
    mode: Mode,
    active: Option<String>,
    armed: bool,
    raw: (f32, f32),
    win: (i32, i32),
    scale: f32,
    dark: bool,
    lang: String,
    scene: Scene,
    dib: Option<Dib>,
    anim: Option<Instant>,
    at: Option<Instant>,
    timed: bool,
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

fn with_ui<R>(f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    UI.with(|u| u.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

impl Ui {
    fn relayout(&mut self) {
        let n = menu::segments(&self.lists, self.mode, &self.lang).len();
        let (cx, cy) = menu::clamp_center(self.raw, n);
        self.scene = menu::scene(&self.lists, self.mode, self.active.as_deref(), &self.lang, self.dark, cx, cy);
    }

    fn refresh_scene(&mut self) {
        let (cx, cy) = (self.scene.cx, self.scene.cy);
        self.scene = menu::scene(&self.lists, self.mode, self.active.as_deref(), &self.lang, self.dark, cx, cy);
    }

    /// Paints one frame; `t` is how far the appearing animation has come (1 at rest).
    fn paint(&mut self, t: f32) {
        let Some(dib) = &self.dib else { return };
        let ease = 1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3);
        let pm = self.renderer.render(&self.scene, self.scale, 0.94 + 0.06 * ease);
        if pm.width() as i32 != dib.w || pm.height() as i32 != dib.h {
            return;
        }
        // SAFETY: `bits` points to w*h*4 bytes owned by the DIB section.
        let out = unsafe { std::slice::from_raw_parts_mut(dib.bits, (dib.w * dib.h * 4) as usize) };
        ring::to_bgra(&pm, out);
        let dst = POINT { x: self.win.0, y: self.win.1 };
        let size = SIZE { cx: dib.w, cy: dib.h };
        let src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: (ease * 255.0).round() as u8, AlphaFormat: AC_SRC_ALPHA as u8 };
        // SAFETY: valid window and memory DC of this thread.
        unsafe {
            let _ = UpdateLayeredWindow(self.hwnd, None, Some(&dst), Some(&size), Some(dib.dc), Some(&src), COLORREF(0), Some(&blend), ULW_ALPHA);
        }
        if !self.timed {
            self.timed = true;
            self.report_timing();
        }
    }

    fn rest_paint(&mut self) {
        if self.anim.is_none() {
            self.paint(1.0);
        }
    }

    fn report_timing(&self) {
        let Some(at) = self.at else { return };
        let ms = at.elapsed().as_millis();
        if let Ok(mut m) = shared(&self.app).menu.lock() {
            m.shown_ms = Some(ms);
        }
        #[cfg(any(debug_assertions, feature = "debug-menu"))]
        {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(crate::config::data_dir().join("menu-timing.log")) {
                let _ = writeln!(f, "painted_ms={ms}");
            }
        }
    }

    fn on_show(&mut self, a: ShowArgs) {
        self.files = a.files;
        self.lists = menu::lists_for(&self.files);
        self.mode = menu::start_mode(&self.lists);
        self.active = None;
        self.armed = false;
        self.raw = a.raw;
        self.win = (a.left, a.top);
        self.scale = a.scale;
        self.dark = a.dark;
        self.lang = a.lang;
        self.at = Some(a.at);
        self.timed = false;
        self.relayout();
        let (w, h) = ((ring::W * self.scale).ceil() as i32, (ring::H * self.scale).ceil() as i32);
        self.dib = Dib::new(w, h);
        self.anim = Some(Instant::now());
        // SAFETY: the window and its timers belong to this thread.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        self.visible = true;
        // The first picture goes out at once, a quarter of the way into the animation, so the ring is there at the first frame.
        self.paint(0.25);
        // SAFETY: as above.
        unsafe {
            SetTimer(Some(self.hwnd), T_ANIM, 15, None);
        }
    }

    fn on_hide(&mut self) {
        // SAFETY: as above.
        unsafe {
            let _ = KillTimer(Some(self.hwnd), T_ANIM);
            let _ = KillTimer(Some(self.hwnd), T_DWELL);
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        self.visible = false;
        self.anim = None;
        self.dib = None;
        self.renderer.release();
        self.files.clear();
        self.lists = Lists::default();
        self.active = None;
    }

    fn tick(&mut self) {
        let Some(t0) = self.anim else {
            // SAFETY: as above.
            unsafe {
                let _ = KillTimer(Some(self.hwnd), T_ANIM);
            }
            return;
        };
        let t = t0.elapsed().as_secs_f32() * 1000.0 / ANIM_MS;
        if t >= 1.0 {
            self.anim = None;
            // SAFETY: as above.
            unsafe {
                let _ = KillTimer(Some(self.hwnd), T_ANIM);
            }
            self.paint(1.0);
        } else {
            self.paint(t.max(0.25));
        }
    }

    fn set_active(&mut self, id: Option<String>) {
        if id == self.active {
            return;
        }
        self.active = id;
        // SAFETY: as above.
        unsafe {
            let _ = KillTimer(Some(self.hwnd), T_DWELL);
            if self.active.as_deref() != Some("center") {
                self.armed = true;
            } else if self.armed {
                SetTimer(Some(self.hwnd), T_DWELL, DWELL_MS, None);
            }
        }
        self.refresh_scene();
        self.rest_paint();
    }

    fn toggle(&mut self) {
        let other = if self.mode == Mode::Convert { Mode::Edit } else { Mode::Convert };
        if !menu::has_items(&self.lists, other) {
            return;
        }
        self.mode = other;
        self.active = Some("center".into());
        self.relayout();
        self.rest_paint();
    }

    /// Segment under a screen point (physical pixels).
    fn hit_screen(&self, x: i32, y: i32) -> Option<String> {
        let lx = (x - self.win.0) as f32 / self.scale;
        let ly = (y - self.win.1) as f32 / self.scale;
        ring::hit(&self.scene.segs, lx - self.scene.cx, ly - self.scene.cy)
    }

    fn set_files(&mut self, files: Vec<PathBuf>) {
        let files = menu::only_files(&files);
        self.files = files;
        self.lists = menu::lists_for(&self.files);
        self.mode = menu::start_mode(&self.lists);
        self.relayout();
    }

    /// What a click or a drop on `id` does, to be carried out after the borrow of the state is released.
    fn choose(&mut self, id: Option<String>) -> Option<Action> {
        match id.as_deref() {
            None => Some(Action::Close),
            Some("center") => {
                self.toggle();
                None
            }
            Some(seg) if !self.files.is_empty() => Some(Action::Run { mode: self.mode, id: seg.to_string(), files: self.files.clone(), app: self.app.clone() }),
            Some(_) => Some(Action::Close),
        }
    }
}

enum Action {
    Close,
    Run { mode: Mode, id: String, files: Vec<PathBuf>, app: AppHandle },
}

fn act(a: Action, app: &AppHandle) {
    match a {
        Action::Close => menu::close(app),
        Action::Run { mode, id, files, app } => {
            // Closed first, run on another thread: the drop must be answered at once, the work may take a moment.
            menu::close(&app);
            std::thread::spawn(move || match mode {
                Mode::Convert => crate::commands::do_convert(&app, files, &id),
                Mode::Edit => {
                    if crate::formats::edits_for(&files).contains(&id.as_str()) {
                        crate::windows::open_editor(&app, files, &id);
                    }
                }
            });
        }
    }
}

// ───────────────────────────── the drop target ─────────────────────────────

fn read_files(data: &IDataObject) -> Vec<PathBuf> {
    let fmt = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
    // SAFETY: the data object is alive for the call; the medium is released after the names are copied.
    unsafe {
        let Ok(mut med) = data.GetData(&fmt) else { return Vec::new() };
        let h = HDROP(med.u.hGlobal.0);
        let n = DragQueryFileW(h, u32::MAX, None);
        let mut out = Vec::new();
        for i in 0..n {
            let len = DragQueryFileW(h, i, None) as usize;
            let mut buf = vec![0u16; len + 1];
            let got = DragQueryFileW(h, i, Some(&mut buf)) as usize;
            out.push(PathBuf::from(String::from_utf16_lossy(&buf[..got])));
        }
        ReleaseStgMedium(&mut med);
        out
    }
}

#[implement(IDropTarget)]
struct RingDrop;

impl IDropTarget_Impl for RingDrop_Impl {
    fn DragEnter(&self, pdataobj: Ref<IDataObject>, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, pdweffect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let files = pdataobj.as_ref().map(read_files).unwrap_or_default();
        let effect = with_ui(|ui| {
            if !ui.visible {
                return DROPEFFECT_NONE;
            }
            ui.set_files(files);
            let id = ui.hit_screen(pt.x, pt.y);
            ui.active = None;
            ui.set_active(id);
            ui.refresh_scene();
            ui.rest_paint();
            effect_for(ui)
        })
        .unwrap_or(DROPEFFECT_NONE);
        // SAFETY: OLE passes a valid pointer.
        unsafe { *pdweffect = effect };
        Ok(())
    }

    fn DragOver(&self, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, pdweffect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let effect = with_ui(|ui| {
            let id = ui.hit_screen(pt.x, pt.y);
            ui.set_active(id);
            effect_for(ui)
        })
        .unwrap_or(DROPEFFECT_NONE);
        // SAFETY: as above.
        unsafe { *pdweffect = effect };
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        with_ui(|ui| ui.set_active(None));
        Ok(())
    }

    fn Drop(&self, pdataobj: Ref<IDataObject>, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, pdweffect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let files = pdataobj.as_ref().map(read_files).unwrap_or_default();
        let (action, app) = with_ui(|ui| {
            if !files.is_empty() {
                ui.set_files(files);
            }
            let id = ui.hit_screen(pt.x, pt.y).or_else(|| ui.active.clone());
            (ui.choose(id), ui.app.clone())
        })
        .unzip();
        let took = matches!(action, Some(Some(Action::Run { .. })));
        if let (Some(Some(a)), Some(app)) = (action, app) {
            act(a, &app);
        }
        // SAFETY: as above. Only a copy is ever offered, so the source never deletes or moves the file.
        unsafe { *pdweffect = if took { DROPEFFECT_COPY } else { DROPEFFECT_NONE } };
        Ok(())
    }
}

fn effect_for(ui: &Ui) -> DROPEFFECT {
    match ui.active.as_deref() {
        Some(id) if id != "center" && !ui.files.is_empty() => DROPEFFECT_COPY,
        _ => DROPEFFECT_NONE,
    }
}

// ───────────────────────────── the window ─────────────────────────────

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_APP => {
            loop {
                let c = QUEUE.lock().unwrap_or_else(|e| e.into_inner()).pop_front();
                let Some(c) = c else { break };
                with_ui(|ui| match c {
                    Cmd::Show(a) => ui.on_show(a),
                    Cmd::Hide => ui.on_hide(),
                    Cmd::Toggle => {
                        if ui.visible {
                            ui.toggle();
                        }
                    }
                });
            }
            LRESULT(0)
        }
        WM_TIMER => {
            match wp.0 {
                T_ANIM => {
                    with_ui(|ui| ui.tick());
                }
                T_DWELL => {
                    // SAFETY: timer of this window.
                    unsafe {
                        let _ = KillTimer(Some(hwnd), T_DWELL);
                    }
                    with_ui(|ui| {
                        if ui.active.as_deref() == Some("center") {
                            ui.toggle();
                        }
                    });
                }
                _ => {}
            }
            LRESULT(0)
        }
        // A click or a move happens only when nothing is being dragged (a test run, or a drag that ended early).
        WM_MOUSEMOVE | WM_LBUTTONDOWN => {
            let (x, y) = ((lp.0 & 0xffff) as i16 as i32, ((lp.0 >> 16) & 0xffff) as i16 as i32);
            let a = with_ui(|ui| {
                let id = ui.hit_screen(ui.win.0 + x, ui.win.1 + y);
                if msg == WM_MOUSEMOVE {
                    ui.set_active(id);
                    (None, None)
                } else {
                    (ui.choose(id), Some(ui.app.clone()))
                }
            });
            if let Some((Some(a), Some(app))) = a {
                act(a, &app);
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // SAFETY: default handling.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// Creates the window and runs its message loop on a thread of its own.
pub fn start(app: &AppHandle) {
    let app = app.clone();
    let _ = std::thread::Builder::new().name("formora-ring".into()).spawn(move || {
        // SAFETY: standard window setup on the thread that will run the loop.
        unsafe {
            if OleInitialize(None).is_err() {
                return;
            }
            let Ok(hinst) = GetModuleHandleW(None) else { return };
            let class = w!("FormoraRing");
            let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst.into(), lpszClassName: class, hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() };
            RegisterClassW(&wc);
            let Ok(hwnd) = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, class, w!("Formora ring"), WS_POPUP, -32000, -32000, 1, 1, None, None, Some(hinst.into()), None) else { return };
            let target: IDropTarget = RingDrop.into();
            let _ = RegisterDragDrop(hwnd, &target);
            let scene = menu::scene(&Lists::default(), Mode::Convert, None, "en", false, 0.0, 0.0);
            UI.with(|u| {
                *u.borrow_mut() = Some(Ui {
                    app: app.clone(),
                    hwnd,
                    renderer: Renderer::new(),
                    visible: false,
                    files: Vec::new(),
                    lists: Lists::default(),
                    mode: Mode::Convert,
                    active: None,
                    armed: false,
                    raw: (0.0, 0.0),
                    win: (0, 0),
                    scale: 1.0,
                    dark: false,
                    lang: state::lang(&app),
                    scene,
                    dib: None,
                    anim: None,
                    at: None,
                    timed: false,
                })
            });
            HWND_RING.store(hwnd.0 as isize, Ordering::SeqCst);
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    });
}
