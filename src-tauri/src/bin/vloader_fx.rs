#![windows_subsystem = "windows"]

use std::ffi::c_void;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWINDOWATTRIBUTE,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EndPaint,
    InvalidateRect, ScreenToClient, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::Graphics::GdiPlus::{
    GdipAddPathArc, GdipAddPathString, GdipClosePathFigure, GdipCreateFont,
    GdipCreateFontFamilyFromName, GdipCreateFromHDC, GdipCreatePath, GdipCreatePen1,
    GdipCreateSolidFill, GdipDeleteBrush, GdipDeleteFont, GdipDeleteFontFamily,
    GdipDeleteGraphics, GdipDeletePath, GdipDeletePen, GdipDrawEllipse, GdipDrawLine,
    GdipDrawPath, GdipDrawString, GdipFillEllipse, GdipFillPath, GdipFillPolygon,
    GdipGetPathPoints, GdipGetPointCount, GdipSetPathFillMode, GdipSetPenEndCap,
    GdipSetPenLineJoin, GdipSetPenStartCap, GdipSetSmoothingMode, GdiplusShutdown, GdiplusStartup,
    GdiplusStartupInput, FillModeWinding, FontStyleBold, FontStyleItalic, FontStyleRegular,
    GpBrush, GpFont, GpFontFamily, GpGraphics, GpPath, GpPen, LineCapRound, LineJoinRound,
    PointF, RectF, SmoothingModeAntiAlias, UnitPixel,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
    GetSystemMetrics, GetWindowLongW, PeekMessageW, PostQuitMessage, RegisterClassW,
    SendMessageW, SetLayeredWindowAttributes, SetWindowLongW, SetWindowPos, TranslateMessage,
    GWL_EXSTYLE, HTCAPTION, HWND_TOPMOST, LWA_ALPHA, MSG, PM_REMOVE, SM_CXSCREEN, SM_CYSCREEN,
    SWP_SHOWWINDOW, WM_DESTROY, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_NCLBUTTONDOWN, WM_PAINT, WNDCLASSW, WS_EX_LAYERED, WS_EX_TOPMOST, WS_POPUP,
};

const WIN_W: i32 = 560;
const WIN_H: i32 = 380;

const PLATFORMS_50: [&str; 50] = [
    "YouTube", "YT Music", "TikTok", "Instagram", "X / Twitter", "Twitch", "Vimeo", "Reddit",
    "SoundCloud", "Facebook", "Dailymotion", "Bilibili", "Bandcamp", "Mixcloud", "Kick", "Rumble",
    "Odysee", "BitChute", "PeerTube", "Niconico", "Crunchyroll", "TED", "Khan Acad", "Coursera",
    "Udemy", "LinkedIn", "Pinterest", "Tumblr", "Flickr", "Imgur", "9GAG", "Coub", "Streamable",
    "Loom", "Wistia", "Brightcove", "CNN", "BBC", "Arte", "PBS", "ESPN", "NBA", "MLB", "Steam",
    "Patreon", "Substack", "Archive", "VK", "Rutube", "+1000 More",
];

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Welcome,
    Ripple,
    Installing,
    Done,
    ThankYou,
}

#[derive(Clone, Copy)]
enum ActionKind {
    InstallOrUpdate,
    Uninstall,
}

struct AppState {
    setup_exe: String,
    inst_dir: String,
    already_installed: bool,
    stage: Stage,
    action: ActionKind,
    stage_start: Instant,
    ripple_origin: (f32, f32),
    worker_done: Arc<AtomicBool>,
    worker_started: bool,
    hover_btn: Option<usize>, // 0 = primary, 1 = uninstall, 2 = close, 3 = done
    mouse_pos: (i32, i32),
    should_quit: bool,
    mem_dc: HDC,
    bitmap: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u32,
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (setup_exe, mut inst_dir) = if let Some(pos) = args.iter().position(|a| a == "--wizard") {
        (
            args.get(pos + 1).cloned().unwrap_or_default(),
            args.get(pos + 2).cloned().unwrap_or_default(),
        )
    } else if args.iter().any(|a| a == "--thank-you") {
        (String::new(), String::new())
    } else {
        return;
    };

    if inst_dir.is_empty() {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            inst_dir = format!("{local}\\Vloader");
        }
    }

    let already_installed = !inst_dir.is_empty() && Path::new(&inst_dir).join("Vloader.exe").is_file();

    let mut token = 0usize;
    let input = GdiplusStartupInput {
        GdiplusVersion: 1,
        ..Default::default()
    };
    unsafe {
        if GdiplusStartup(&mut token, &input, std::ptr::null_mut())
            != windows::Win32::Graphics::GdiPlus::Ok
        {
            return;
        }
        run_wizard_window(setup_exe, inst_dir, already_installed);
        GdiplusShutdown(token);
    }
}

unsafe fn enable_windows_acrylic(hwnd: HWND) {
    // Rounded corners (Windows 11 DWMWA_WINDOW_CORNER_PREFERENCE = 33, DWMWCP_ROUND = 2)
    let round_pref: u32 = 2;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWINDOWATTRIBUTE(33),
        &round_pref as *const u32 as *const c_void,
        4,
    );
    let dark: u32 = 1;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWINDOWATTRIBUTE(20),
        &dark as *const u32 as *const c_void,
        4,
    );
    let margins = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

    // ACCENT_ENABLE_ACRYLICBLURBEHIND (4) via SetWindowCompositionAttribute
    #[repr(C)]
    struct AccentPolicy {
        accent_state: u32,
        accent_flags: u32,
        gradient_color: u32,
        animation_id: u32,
    }
    #[repr(C)]
    struct WindowCompositionAttribData {
        attrib: u32,
        pv_data: *mut c_void,
        cb_data: usize,
    }

    if let Ok(user32) = LoadLibraryW(w!("user32.dll")) {
        if let Some(proc) = GetProcAddress(user32, windows::core::s!("SetWindowCompositionAttribute")) {
            let func: unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> i32 =
                std::mem::transmute(proc);
            let mut accent = AccentPolicy {
                accent_state: 4, // ACCENT_ENABLE_ACRYLICBLURBEHIND
                accent_flags: 2,
                gradient_color: 0x99060606, // Deep smoked glass tint (AABBGGRR)
                animation_id: 0,
            };
            let mut data = WindowCompositionAttribData {
                attrib: 19, // WCA_ACCENT_POLICY
                pv_data: &mut accent as *mut AccentPolicy as *mut c_void,
                cb_data: std::mem::size_of::<AccentPolicy>(),
            };
            func(hwnd, &mut data);
        }
    }
}

fn btn_primary_rect() -> (i32, i32, i32, i32) {
    (138, 286, 134, 42)
}

fn btn_uninstall_rect() -> (i32, i32, i32, i32) {
    (288, 286, 134, 42)
}

fn btn_done_rect() -> (i32, i32, i32, i32) {
    (205, 296, 150, 42)
}

fn btn_close_rect() -> (i32, i32, i32, i32) {
    (WIN_W - 44, 14, 30, 30)
}

fn pt_in(r: (i32, i32, i32, i32), x: i32, y: i32) -> bool {
    x >= r.0 && x <= r.0 + r.2 && y >= r.1 && y <= r.1 + r.3
}

unsafe fn run_wizard_window(setup_exe: String, inst_dir: String, already_installed: bool) {
    let Ok(hinstance) = GetModuleHandleW(None) else {
        return;
    };
    let class_name = w!("VloaderGlassWizardWnd");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(wizard_proc),
        hInstance: hinstance.into(),
        lpszClassName: class_name,
        ..Default::default()
    };
    RegisterClassW(&wc);

    let sx = GetSystemMetrics(SM_CXSCREEN);
    let sy = GetSystemMetrics(SM_CYSCREEN);
    let x = (sx - WIN_W) / 2;
    let y = (sy - WIN_H) / 2;

    let mem_dc = CreateCompatibleDC(None);
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: WIN_W,
            biHeight: -WIN_H,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut raw_bits: *mut c_void = std::ptr::null_mut();
    let Ok(bitmap) = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut raw_bits, None, 0) else {
        return;
    };
    let old_obj = SelectObject(mem_dc, bitmap);

    let mut state = Box::new(AppState {
        setup_exe,
        inst_dir,
        already_installed,
        stage: Stage::Welcome,
        action: ActionKind::InstallOrUpdate,
        stage_start: Instant::now(),
        ripple_origin: (205.0, 307.0),
        worker_done: Arc::new(AtomicBool::new(false)),
        worker_started: false,
        hover_btn: None,
        mouse_pos: (0, 0),
        should_quit: false,
        mem_dc,
        bitmap,
        old_obj,
        bits: raw_bits as *mut u32,
    });

    let Ok(hwnd) = CreateWindowExW(
        WS_EX_TOPMOST,
        class_name,
        w!("Vloader Setup"),
        WS_POPUP,
        x,
        y,
        WIN_W,
        WIN_H,
        None,
        None,
        hinstance,
        Some(&mut *state as *mut AppState as *const c_void),
    ) else {
        return;
    };

    enable_windows_acrylic(hwnd);
    let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, WIN_W, WIN_H, SWP_SHOWWINDOW);

    let mut layered_enabled = false;

    loop {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            if msg.message == windows::Win32::UI::WindowsAndMessaging::WM_QUIT {
                state.should_quit = true;
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if state.should_quit {
            break;
        }

        // State machine transitions
        let elapsed = state.stage_start.elapsed().as_secs_f32();
        match state.stage {
            Stage::Ripple => {
                if !state.worker_started {
                    state.worker_started = true;
                    spawn_worker(&state);
                }
                if elapsed >= 0.48 {
                    state.stage = Stage::Installing;
                    state.stage_start = Instant::now();
                }
            }
            Stage::Installing => {
                if state.worker_done.load(Ordering::Relaxed) && elapsed >= 2.6 {
                    state.stage = Stage::Done;
                    state.stage_start = Instant::now();
                }
            }
            Stage::ThankYou => {
                let total = 2.4f32;
                if elapsed >= total {
                    break;
                }
                if elapsed > 1.75 {
                    if !layered_enabled {
                        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
                        SetWindowLongW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as i32);
                        layered_enabled = true;
                    }
                    let f = ((elapsed - 1.75) / 0.65).clamp(0.0, 1.0);
                    let a = ((1.0 - f) * 255.0) as u8;
                    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), a, LWA_ALPHA);
                }
            }
            _ => {}
        }

        // Update hover cursor
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_ok() {
            let _ = ScreenToClient(hwnd, &mut pt);
            state.mouse_pos = (pt.x, pt.y);
            state.hover_btn = match state.stage {
                Stage::Welcome => {
                    if pt_in(btn_primary_rect(), pt.x, pt.y) {
                        Some(0)
                    } else if state.already_installed && pt_in(btn_uninstall_rect(), pt.x, pt.y) {
                        Some(1)
                    } else if pt_in(btn_close_rect(), pt.x, pt.y) {
                        Some(2)
                    } else {
                        None
                    }
                }
                Stage::Done => {
                    if pt_in(btn_done_rect(), pt.x, pt.y) {
                        Some(3)
                    } else {
                        None
                    }
                }
                _ => None,
            };
        }

        render_frame(&state);
        let _ = InvalidateRect(hwnd, None, false);
        std::thread::sleep(Duration::from_millis(16));
    }

    let _ = DestroyWindow(hwnd);
    SelectObject(state.mem_dc, state.old_obj);
    let _ = DeleteObject(state.bitmap);
    let _ = DeleteDC(state.mem_dc);
}

fn spawn_worker(state: &AppState) {
    let done = Arc::clone(&state.worker_done);
    let setup_exe = state.setup_exe.clone();
    let inst_dir = state.inst_dir.clone();
    let action = state.action;

    std::thread::spawn(move || {
        match action {
            ActionKind::InstallOrUpdate => {
                if !setup_exe.is_empty() && Path::new(&setup_exe).is_file() {
                    let mut cmd = Command::new(&setup_exe);
                    cmd.arg("/S");
                    if !inst_dir.is_empty() {
                        cmd.arg(format!("/D={inst_dir}"));
                    }
                    let _ = cmd.status();
                } else {
                    std::thread::sleep(Duration::from_millis(1500));
                }
            }
            ActionKind::Uninstall => {
                let uninst = Path::new(&inst_dir).join("uninstall.exe");
                if uninst.is_file() {
                    let _ = Command::new(&uninst).arg("/S").status();
                } else {
                    std::thread::sleep(Duration::from_millis(1200));
                }
            }
        }
        done.store(true, Ordering::Relaxed);
    });
}

unsafe extern "system" fn wizard_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == windows::Win32::UI::WindowsAndMessaging::WM_NCCREATE {
        let cs = &*(lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
        windows::Win32::UI::WindowsAndMessaging::SetWindowLongPtrW(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
            cs.lpCreateParams as isize,
        );
        return LRESULT(1);
    }

    let ptr = windows::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(
        hwnd,
        windows::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
    ) as *mut AppState;

    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *ptr;

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let _ = BitBlt(hdc, 0, 0, WIN_W, WIN_H, state.mem_dc, 0, 0, SRCCOPY);
            let _ = EndPaint(hwnd, &mut ps);
            LRESULT(0)
        }
        WM_MOUSEMOVE => LRESULT(0),
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;

            let on_btn = match state.stage {
                Stage::Welcome => {
                    pt_in(btn_primary_rect(), x, y)
                        || (state.already_installed && pt_in(btn_uninstall_rect(), x, y))
                        || pt_in(btn_close_rect(), x, y)
                }
                Stage::Done => pt_in(btn_done_rect(), x, y),
                _ => false,
            };

            if !on_btn {
                let _ = ReleaseCapture();
                SendMessageW(hwnd, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;

            match state.stage {
                Stage::Welcome => {
                    if pt_in(btn_close_rect(), x, y) {
                        state.should_quit = true;
                    } else if pt_in(btn_primary_rect(), x, y) {
                        let r = btn_primary_rect();
                        state.action = ActionKind::InstallOrUpdate;
                        state.ripple_origin = (r.0 as f32 + r.2 as f32 * 0.5, r.1 as f32 + r.3 as f32 * 0.5);
                        state.stage = Stage::Ripple;
                        state.stage_start = Instant::now();
                    } else if state.already_installed && pt_in(btn_uninstall_rect(), x, y) {
                        let r = btn_uninstall_rect();
                        state.action = ActionKind::Uninstall;
                        state.ripple_origin = (r.0 as f32 + r.2 as f32 * 0.5, r.1 as f32 + r.3 as f32 * 0.5);
                        state.stage = Stage::Ripple;
                        state.stage_start = Instant::now();
                    }
                }
                Stage::Done => {
                    if pt_in(btn_done_rect(), x, y) {
                        state.stage = Stage::ThankYou;
                        state.stage_start = Instant::now();
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn create_rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> *mut GpPath {
    let mut path: *mut GpPath = std::ptr::null_mut();
    GdipCreatePath(windows::Win32::Graphics::GdiPlus::FillModeAlternate, &mut path);
    let d = r * 2.0;
    GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
    GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(path);
    path
}

unsafe fn pick_editorial_family() -> *mut GpFontFamily {
    for name in [w!("Instrument Serif"), w!("Playfair Display"), w!("Georgia")] {
        let mut fam: *mut GpFontFamily = std::ptr::null_mut();
        if GdipCreateFontFamilyFromName(name, std::ptr::null_mut(), &mut fam)
            == windows::Win32::Graphics::GdiPlus::Ok
            && !fam.is_null()
        {
            return fam;
        }
    }
    let mut fallback: *mut GpFontFamily = std::ptr::null_mut();
    let _ = GdipCreateFontFamilyFromName(w!("Times New Roman"), std::ptr::null_mut(), &mut fallback);
    fallback
}

unsafe fn draw_pill_button(
    g: *mut GpGraphics,
    r: (i32, i32, i32, i32),
    label: &str,
    enabled: bool,
    hovered: bool,
    font: *mut GpFont,
) {
    let x = r.0 as f32;
    let y = r.1 as f32;
    let w = r.2 as f32;
    let h = r.3 as f32;

    let path = create_rounded_rect_path(x, y, w, h, h * 0.5);
    let fill_col = if !enabled {
        0x38FFFFFF
    } else if hovered {
        0xFFE8E8E8
    } else {
        0xFFFFFFFF
    };
    let mut brush: *mut GpBrush = std::ptr::null_mut();
    GdipCreateSolidFill(fill_col, std::ptr::addr_of_mut!(brush).cast());
    GdipFillPath(g, brush, path);
    GdipDeleteBrush(brush);

    let mut txt_brush: *mut GpBrush = std::ptr::null_mut();
    let txt_col = if enabled { 0xFF000000 } else { 0x77FFFFFF };
    GdipCreateSolidFill(txt_col, std::ptr::addr_of_mut!(txt_brush).cast());

    let mut fmt: *mut windows::Win32::Graphics::GdiPlus::GpStringFormat = std::ptr::null_mut();
    windows::Win32::Graphics::GdiPlus::GdipCreateStringFormat(0, 0, &mut fmt);
    windows::Win32::Graphics::GdiPlus::GdipSetStringFormatAlign(
        fmt,
        windows::Win32::Graphics::GdiPlus::StringAlignmentCenter,
    );
    windows::Win32::Graphics::GdiPlus::GdipSetStringFormatLineAlign(
        fmt,
        windows::Win32::Graphics::GdiPlus::StringAlignmentCenter,
    );

    let wlabel: Vec<u16> = format!("{label}\0").encode_utf16().collect();
    let rect = RectF {
        X: x,
        Y: y,
        Width: w,
        Height: h,
    };
    GdipDrawString(g, PCWSTR(wlabel.as_ptr()), -1, font, &rect, fmt, txt_brush);
    windows::Win32::Graphics::GdiPlus::GdipDeleteStringFormat(fmt);
    GdipDeleteBrush(txt_brush);
    GdipDeletePath(path);
}

unsafe fn render_frame(state: &AppState) {
    // Clear to transparent 0x00000000 so Windows Acrylic glass shows through
    std::ptr::write_bytes(state.bits, 0, (WIN_W * WIN_H) as usize);

    let mut g: *mut GpGraphics = std::ptr::null_mut();
    GdipCreateFromHDC(state.mem_dc, &mut g);
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);

    let mut sans_fam: *mut GpFontFamily = std::ptr::null_mut();
    GdipCreateFontFamilyFromName(w!("Segoe UI"), std::ptr::null_mut(), &mut sans_fam);
    let editorial_fam = pick_editorial_family();

    let mut micro_font: *mut GpFont = std::ptr::null_mut();
    GdipCreateFont(sans_fam, 10.5, FontStyleBold.0, UnitPixel, &mut micro_font);
    let mut sub_font: *mut GpFont = std::ptr::null_mut();
    GdipCreateFont(sans_fam, 13.0, FontStyleRegular.0, UnitPixel, &mut sub_font);
    let mut btn_font: *mut GpFont = std::ptr::null_mut();
    GdipCreateFont(sans_fam, 13.0, FontStyleBold.0, UnitPixel, &mut btn_font);
    let mut icon_font: *mut GpFont = std::ptr::null_mut();
    GdipCreateFont(sans_fam, 9.5, FontStyleRegular.0, UnitPixel, &mut icon_font);
    let mut title_font: *mut GpFont = std::ptr::null_mut();
    GdipCreateFont(editorial_fam, 44.0, FontStyleItalic.0, UnitPixel, &mut title_font);

    let elapsed = state.stage_start.elapsed().as_secs_f32();

    // If Ripple / Installing / Done / ThankYou, draw AMOLED black surface (spreading radially in Ripple!)
    match state.stage {
        Stage::Ripple => {
            let t = (elapsed / 0.48).clamp(0.0, 1.0);
            let ease = 1.0 - (1.0 - t).powi(3);
            let radius = ease * 680.0;
            let (ox, oy) = state.ripple_origin;
            let mut black_brush: *mut GpBrush = std::ptr::null_mut();
            GdipCreateSolidFill(0xFF010101, std::ptr::addr_of_mut!(black_brush).cast());
            GdipFillEllipse(g, black_brush, ox - radius, oy - radius, radius * 2.0, radius * 2.0);
            GdipDeleteBrush(black_brush);
        }
        Stage::Installing | Stage::Done | Stage::ThankYou => {
            let mut black_brush: *mut GpBrush = std::ptr::null_mut();
            GdipCreateSolidFill(0xFF010101, std::ptr::addr_of_mut!(black_brush).cast());
            let full = create_rounded_rect_path(0.0, 0.0, WIN_W as f32, WIN_H as f32, 16.0);
            GdipFillPath(g, black_brush, full);
            GdipDeletePath(full);
            GdipDeleteBrush(black_brush);
        }
        Stage::Welcome => {}
    }

    // Subtle 1px liquid-glass inner rim around the whole box
    let rim_path = create_rounded_rect_path(1.0, 1.0, (WIN_W - 2) as f32, (WIN_H - 2) as f32, 16.0);
    let mut rim_pen: *mut GpPen = std::ptr::null_mut();
    GdipCreatePen1(0x38FFFFFF, 1.2, UnitPixel, &mut rim_pen);
    GdipDrawPath(g, rim_pen, rim_path);
    GdipDeletePen(rim_pen);
    GdipDeletePath(rim_path);

    match state.stage {
        Stage::Welcome | Stage::Ripple => {
            // Close X button
            let cr = btn_close_rect();
            let close_col = if state.hover_btn == Some(2) { 0xFFFFFFFF } else { 0x88FFFFFF };
            let mut cpen: *mut GpPen = std::ptr::null_mut();
            GdipCreatePen1(close_col, 1.6, UnitPixel, &mut cpen);
            GdipSetPenStartCap(cpen, LineCapRound);
            GdipSetPenEndCap(cpen, LineCapRound);
            let cx = cr.0 as f32 + 15.0;
            let cy = cr.1 as f32 + 15.0;
            GdipDrawLine(g, cpen, cx - 5.0, cy - 5.0, cx + 5.0, cy + 5.0);
            GdipDrawLine(g, cpen, cx + 5.0, cy - 5.0, cx - 5.0, cy + 5.0);
            GdipDeletePen(cpen);

            // Centered Vloader editorial header
            let mut fmt: *mut windows::Win32::Graphics::GdiPlus::GpStringFormat = std::ptr::null_mut();
            windows::Win32::Graphics::GdiPlus::GdipCreateStringFormat(0, 0, &mut fmt);
            windows::Win32::Graphics::GdiPlus::GdipSetStringFormatAlign(
                fmt,
                windows::Win32::Graphics::GdiPlus::StringAlignmentCenter,
            );

            let mut mbrush: *mut GpBrush = std::ptr::null_mut();
            GdipCreateSolidFill(0x99FFFFFF, std::ptr::addr_of_mut!(mbrush).cast());
            let mw: Vec<u16> = "OPTICAL MEDIA ENGINE\0".encode_utf16().collect();
            let mr = RectF { X: 0.0, Y: 72.0, Width: WIN_W as f32, Height: 20.0 };
            GdipDrawString(g, PCWSTR(mw.as_ptr()), -1, micro_font, &mr, fmt, mbrush);
            GdipDeleteBrush(mbrush);

            let mut tbrush: *mut GpBrush = std::ptr::null_mut();
            GdipCreateSolidFill(0xFFFFFFFF, std::ptr::addr_of_mut!(tbrush).cast());
            let tw: Vec<u16> = "Vloader\0".encode_utf16().collect();
            let tr = RectF { X: 0.0, Y: 98.0, Width: WIN_W as f32, Height: 64.0 };
            GdipDrawString(g, PCWSTR(tw.as_ptr()), -1, title_font, &tr, fmt, tbrush);
            GdipDeleteBrush(tbrush);

            let mut sbrush: *mut GpBrush = std::ptr::null_mut();
            GdipCreateSolidFill(0xB0FFFFFF, std::ptr::addr_of_mut!(sbrush).cast());
            let sub_txt = if state.already_installed {
                "Vloader is installed on this PC. Update or remove?\0"
            } else {
                "AMOLED Liquid Glass YouTube & Web Media Downloader\0"
            };
            let sw: Vec<u16> = sub_txt.encode_utf16().collect();
            let sr = RectF { X: 40.0, Y: 174.0, Width: (WIN_W - 80) as f32, Height: 28.0 };
            GdipDrawString(g, PCWSTR(sw.as_ptr()), -1, sub_font, &sr, fmt, sbrush);
            GdipDeleteBrush(sbrush);
            windows::Win32::Graphics::GdiPlus::GdipDeleteStringFormat(fmt);

            if state.stage == Stage::Welcome {
                let primary_label = if state.already_installed { "Update" } else { "Install" };
                draw_pill_button(
                    g,
                    btn_primary_rect(),
                    primary_label,
                    true,
                    state.hover_btn == Some(0),
                    btn_font,
                );
                draw_pill_button(
                    g,
                    btn_uninstall_rect(),
                    "Uninstall",
                    state.already_installed,
                    state.hover_btn == Some(1),
                    btn_font,
                );
            }
        }
        Stage::Installing => {
            let mut fmt: *mut windows::Win32::Graphics::GdiPlus::GpStringFormat = std::ptr::null_mut();
            windows::Win32::Graphics::GdiPlus::GdipCreateStringFormat(0, 0, &mut fmt);
            windows::Win32::Graphics::GdiPlus::GdipSetStringFormatAlign(
                fmt,
                windows::Win32::Graphics::GdiPlus::StringAlignmentCenter,
            );

            let fade_in = (elapsed / 0.35).clamp(0.0, 1.0);
            let hdr_a = (fade_in * 210.0) as u32;
            let mut mbrush: *mut GpBrush = std::ptr::null_mut();
            GdipCreateSolidFill((hdr_a << 24) | 0x00FFFFFF, std::ptr::addr_of_mut!(mbrush).cast());
            let header_text = match state.action {
                ActionKind::InstallOrUpdate => "DOWNLOAD MEDIA FROM ANYWHERE · 50+ SUPPORTED PLATFORMS\0",
                ActionKind::Uninstall => "REMOVING VLOADER...\0",
            };
            let mw: Vec<u16> = header_text.encode_utf16().collect();
            let mr = RectF { X: 20.0, Y: 26.0, Width: (WIN_W - 40) as f32, Height: 20.0 };
            GdipDrawString(g, PCWSTR(mw.as_ptr()), -1, micro_font, &mr, fmt, mbrush);
            GdipDeleteBrush(mbrush);

            // 3 staggered rows of all 50 yt-dlp supported site icons
            let rows = [(0..17, 66.0f32, 46.0f32), (17..34, 140.0f32, -38.0f32), (34..50, 214.0f32, 52.0f32)];
            for (row_idx, (range, ry, speed)) in rows.into_iter().enumerate() {
                let count = range.len() as f32;
                let spacing = 92.0f32;
                let total_w = count * spacing;
                let offset = (elapsed * speed).rem_euclid(total_w);

                for (i, plat_idx) in range.enumerate() {
                    let mut cx = i as f32 * spacing - offset;
                    if speed < 0.0 {
                        cx = i as f32 * spacing + (elapsed * (-speed)).rem_euclid(total_w) - total_w;
                    }
                    while cx < -88.0 {
                        cx += total_w;
                    }
                    while cx > WIN_W as f32 + 12.0 {
                        cx -= total_w;
                    }
                    if cx < -84.0 || cx > WIN_W as f32 + 4.0 {
                        continue;
                    }

                    let center_dist = ((cx + 40.0) - WIN_W as f32 * 0.5).abs() / (WIN_W as f32 * 0.5);
                    let focus = (1.0 - center_dist).clamp(0.0, 1.0);
                    let p_alpha = ((16.0 + focus * 32.0) * fade_in) as u32;
                    let b_alpha = ((28.0 + focus * 85.0) * fade_in) as u32;

                    let pill = create_rounded_rect_path(cx, ry, 80.0, 62.0, 14.0);
                    let mut pbrush: *mut GpBrush = std::ptr::null_mut();
                    GdipCreateSolidFill((p_alpha << 24) | 0x00FFFFFF, std::ptr::addr_of_mut!(pbrush).cast());
                    GdipFillPath(g, pbrush, pill);
                    GdipDeleteBrush(pbrush);

                    let mut ppen: *mut GpPen = std::ptr::null_mut();
                    GdipCreatePen1((b_alpha << 24) | 0x00FFFFFF, 1.0, UnitPixel, &mut ppen);
                    GdipDrawPath(g, ppen, pill);
                    GdipDeletePen(ppen);
                    GdipDeletePath(pill);

                    let g_alpha = ((150.0 + focus * 105.0) * fade_in) as u32;
                    draw_platform_glyph(g, plat_idx + row_idx, cx + 40.0, ry + 22.0, g_alpha);

                    let mut nbrush: *mut GpBrush = std::ptr::null_mut();
                    GdipCreateSolidFill((g_alpha << 24) | 0x00FFFFFF, std::ptr::addr_of_mut!(nbrush).cast());
                    let nw: Vec<u16> = format!("{}\0", PLATFORMS_50[plat_idx]).encode_utf16().collect();
                    let nr = RectF { X: cx + 2.0, Y: ry + 41.0, Width: 76.0, Height: 16.0 };
                    GdipDrawString(g, PCWSTR(nw.as_ptr()), -1, icon_font, &nr, fmt, nbrush);
                    GdipDeleteBrush(nbrush);
                }
            }

            // Sleek bottom progress shimmer
            let bar_track = create_rounded_rect_path(110.0, 322.0, 340.0, 4.0, 2.0);
            let mut tr_brush: *mut GpBrush = std::ptr::null_mut();
            GdipCreateSolidFill(0x28FFFFFF, std::ptr::addr_of_mut!(tr_brush).cast());
            GdipFillPath(g, tr_brush, bar_track);
            GdipDeleteBrush(tr_brush);
            GdipDeletePath(bar_track);

            let slide = ((elapsed * 1.1) % 1.0) * 240.0;
            let bar_fill = create_rounded_rect_path(110.0 + slide, 322.0, 100.0, 4.0, 2.0);
            let mut fl_brush: *mut GpBrush = std::ptr::null_mut();
            GdipCreateSolidFill(0xEEFFFFFF, std::ptr::addr_of_mut!(fl_brush).cast());
            GdipFillPath(g, fl_brush, bar_fill);
            GdipDeleteBrush(fl_brush);
            GdipDeletePath(bar_fill);

            windows::Win32::Graphics::GdiPlus::GdipDeleteStringFormat(fmt);
        }
        Stage::Done => {
            let mut fmt: *mut windows::Win32::Graphics::GdiPlus::GpStringFormat = std::ptr::null_mut();
            windows::Win32::Graphics::GdiPlus::GdipCreateStringFormat(0, 0, &mut fmt);
            windows::Win32::Graphics::GdiPlus::GdipSetStringFormatAlign(
                fmt,
                windows::Win32::Graphics::GdiPlus::StringAlignmentCenter,
            );

            let mut tbrush: *mut GpBrush = std::ptr::null_mut();
            GdipCreateSolidFill(0xFFFFFFFF, std::ptr::addr_of_mut!(tbrush).cast());
            let heading = match state.action {
                ActionKind::InstallOrUpdate => "Ready\0",
                ActionKind::Uninstall => "Removed\0",
            };
            let tw: Vec<u16> = heading.encode_utf16().collect();
            let tr = RectF { X: 0.0, Y: 108.0, Width: WIN_W as f32, Height: 64.0 };
            GdipDrawString(g, PCWSTR(tw.as_ptr()), -1, title_font, &tr, fmt, tbrush);
            GdipDeleteBrush(tbrush);

            let mut sbrush: *mut GpBrush = std::ptr::null_mut();
            GdipCreateSolidFill(0xA8FFFFFF, std::ptr::addr_of_mut!(sbrush).cast());
            let sub = match state.action {
                ActionKind::InstallOrUpdate => "Vloader has been installed successfully.\0",
                ActionKind::Uninstall => "Vloader has been uninstalled from your PC.\0",
            };
            let sw: Vec<u16> = sub.encode_utf16().collect();
            let sr = RectF { X: 40.0, Y: 184.0, Width: (WIN_W - 80) as f32, Height: 28.0 };
            GdipDrawString(g, PCWSTR(sw.as_ptr()), -1, sub_font, &sr, fmt, sbrush);
            GdipDeleteBrush(sbrush);
            windows::Win32::Graphics::GdiPlus::GdipDeleteStringFormat(fmt);

            draw_pill_button(
                g,
                btn_done_rect(),
                "Done",
                true,
                state.hover_btn == Some(3),
                btn_font,
            );
        }
        Stage::ThankYou => {
            // Draw-stroke "Thank You" in the EXACT Vloader Downloads header font (Editorial Serif Italic)
            let draw_p = (elapsed / 1.25).clamp(0.0, 1.0);

            let mut ty_path: *mut GpPath = std::ptr::null_mut();
            GdipCreatePath(FillModeWinding, &mut ty_path);
            let mut fmt: *mut windows::Win32::Graphics::GdiPlus::GpStringFormat = std::ptr::null_mut();
            windows::Win32::Graphics::GdiPlus::GdipCreateStringFormat(0, 0, &mut fmt);
            windows::Win32::Graphics::GdiPlus::GdipSetStringFormatAlign(
                fmt,
                windows::Win32::Graphics::GdiPlus::StringAlignmentCenter,
            );
            windows::Win32::Graphics::GdiPlus::GdipSetStringFormatLineAlign(
                fmt,
                windows::Win32::Graphics::GdiPlus::StringAlignmentCenter,
            );

            let ty_w: Vec<u16> = "Thank You\0".encode_utf16().collect();
            let rect = RectF {
                X: 0.0,
                Y: 0.0,
                Width: WIN_W as f32,
                Height: WIN_H as f32,
            };
            GdipAddPathString(
                ty_path,
                PCWSTR(ty_w.as_ptr()),
                -1,
                editorial_fam,
                FontStyleItalic.0,
                76.0,
                &rect,
                fmt,
            );
            GdipSetPathFillMode(ty_path, FillModeWinding);

            // Progressive stroke draw across path points
            let mut count = 0i32;
            GdipGetPointCount(ty_path, &mut count);
            if count > 1 {
                let mut pts = vec![PointF::default(); count as usize];
                GdipGetPathPoints(ty_path, pts.as_mut_ptr(), count);
                let limit = ((count as f32) * draw_p).ceil() as usize;

                let mut pen: *mut GpPen = std::ptr::null_mut();
                GdipCreatePen1(0xFFFFFFFF, 1.8, UnitPixel, &mut pen);
                GdipSetPenStartCap(pen, LineCapRound);
                GdipSetPenEndCap(pen, LineCapRound);
                GdipSetPenLineJoin(pen, LineJoinRound);

                let mut partial: *mut GpPath = std::ptr::null_mut();
                GdipCreatePath(FillModeWinding, &mut partial);
                for w in pts[..limit.min(pts.len())].windows(2) {
                    let dx = w[1].X - w[0].X;
                    let dy = w[1].Y - w[0].Y;
                    if dx * dx + dy * dy < 900.0 {
                        GdipAddPathLine(partial, w[0].X, w[0].Y, w[1].X, w[1].Y);
                    }
                }
                GdipDrawPath(g, pen, partial);
                GdipDeletePath(partial);
                GdipDeletePen(pen);
            }

            // Soft white fill bloom as stroke completes
            let fill_a = (((draw_p - 0.55) / 0.45).clamp(0.0, 1.0) * 255.0) as u32;
            if fill_a > 0 {
                let mut fbrush: *mut GpBrush = std::ptr::null_mut();
                GdipCreateSolidFill((fill_a << 24) | 0x00FFFFFF, std::ptr::addr_of_mut!(fbrush).cast());
                GdipFillPath(g, fbrush, ty_path);
                GdipDeleteBrush(fbrush);
            }

            windows::Win32::Graphics::GdiPlus::GdipDeleteStringFormat(fmt);
            GdipDeletePath(ty_path);
        }
    }

    GdipDeleteFont(micro_font);
    GdipDeleteFont(sub_font);
    GdipDeleteFont(btn_font);
    GdipDeleteFont(icon_font);
    GdipDeleteFont(title_font);
    GdipDeleteFontFamily(sans_fam);
    GdipDeleteFontFamily(editorial_fam);
    GdipDeleteGraphics(g);
}

use windows::Win32::Graphics::GdiPlus::GdipAddPathLine;

unsafe fn draw_platform_glyph(g: *mut GpGraphics, idx: usize, cx: f32, cy: f32, alpha: u32) {
    let color = (alpha << 24) | 0x00FFFFFF;
    let mut pen: *mut GpPen = std::ptr::null_mut();
    GdipCreatePen1(color, 1.5, UnitPixel, &mut pen);
    GdipSetPenStartCap(pen, LineCapRound);
    GdipSetPenEndCap(pen, LineCapRound);
    GdipSetPenLineJoin(pen, LineJoinRound);

    let mut brush: *mut GpBrush = std::ptr::null_mut();
    GdipCreateSolidFill(color, std::ptr::addr_of_mut!(brush).cast());

    match idx % 10 {
        0 => {
            let p = create_rounded_rect_path(cx - 11.0, cy - 8.0, 22.0, 16.0, 4.0);
            GdipDrawPath(g, pen, p);
            GdipDeletePath(p);
            let tri = [
                PointF { X: cx - 3.0, Y: cy - 3.5 },
                PointF { X: cx + 4.5, Y: cy },
                PointF { X: cx - 3.0, Y: cy + 3.5 },
            ];
            GdipFillPolygon(g, brush, tri.as_ptr(), 3, FillModeWinding);
        }
        1 => {
            GdipDrawEllipse(g, pen, cx - 6.0, cy + 1.0, 6.5, 6.5);
            GdipDrawLine(g, pen, cx + 0.5, cy + 4.0, cx + 0.5, cy - 7.5);
            GdipDrawLine(g, pen, cx + 0.5, cy - 7.5, cx + 6.0, cy - 4.0);
        }
        2 => {
            let p = create_rounded_rect_path(cx - 8.5, cy - 8.5, 17.0, 17.0, 4.5);
            GdipDrawPath(g, pen, p);
            GdipDeletePath(p);
            GdipDrawEllipse(g, pen, cx - 4.0, cy - 4.0, 8.0, 8.0);
        }
        3 => {
            GdipDrawLine(g, pen, cx - 7.0, cy - 7.0, cx + 7.0, cy + 7.0);
            GdipDrawLine(g, pen, cx + 7.0, cy - 7.0, cx - 7.0, cy + 7.0);
        }
        4 => {
            let p = create_rounded_rect_path(cx - 8.5, cy - 8.5, 17.0, 14.0, 3.0);
            GdipDrawPath(g, pen, p);
            GdipDeletePath(p);
            GdipDrawLine(g, pen, cx - 3.0, cy - 3.5, cx - 3.0, cy + 1.0);
            GdipDrawLine(g, pen, cx + 3.0, cy - 3.5, cx + 3.0, cy + 1.0);
        }
        5 => {
            GdipDrawLine(g, pen, cx - 7.5, cy - 5.5, cx - 1.0, cy + 6.5);
            GdipDrawLine(g, pen, cx - 1.0, cy + 6.5, cx + 7.5, cy - 6.5);
        }
        6 => {
            GdipDrawEllipse(g, pen, cx - 8.5, cy - 3.5, 17.0, 11.0);
            GdipDrawLine(g, pen, cx, cy - 3.5, cx + 3.0, cy - 8.5);
            GdipFillEllipse(g, brush, cx + 2.0, cy - 10.0, 3.5, 3.5);
        }
        7 => {
            for (b, h) in [(-7.0, 5.5), (-3.5, 10.0), (0.0, 13.0), (3.5, 8.5), (7.0, 5.0)] {
                GdipDrawLine(g, pen, cx + b, cy + 6.5 - h, cx + b, cy + 6.5);
            }
        }
        8 => {
            GdipDrawEllipse(g, pen, cx - 8.5, cy - 8.5, 17.0, 17.0);
            GdipDrawLine(g, pen, cx + 1.0, cy + 7.5, cx + 1.0, cy - 3.5);
            GdipDrawLine(g, pen, cx - 2.5, cy, cx + 3.5, cy);
        }
        _ => {
            GdipDrawEllipse(g, pen, cx - 8.5, cy - 8.5, 17.0, 17.0);
            GdipDrawEllipse(g, pen, cx - 4.0, cy - 8.5, 8.0, 17.0);
            GdipDrawLine(g, pen, cx - 8.5, cy, cx + 8.5, cy);
        }
    }

    GdipDeleteBrush(brush);
    GdipDeletePen(pen);
}
