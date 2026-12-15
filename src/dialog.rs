//! メインウィンドウに所有されるダイアログウィンドウの共通部分。
//!
//! メインウィンドウは最小 200px まで縮められるので、設定画面などは別のトップレベルウィンドウとして
//! 開く (本体からはみ出す大きさにできる)。開いている間は本体を無効化し、閉じる時は本体を有効に
//! 戻してから破棄するので、活性化は本体へ戻る。中身は各ダイアログが Direct2D で描く。

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    InvalidateRect, MONITOR_DEFAULTTONEAREST, MonitorFromWindow, ValidateRect,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use crate::platform::wide::to_wide;
use crate::platform::window;
use crate::render::{Gfx, Rect};

/// ダイアログの中身。描画・大きさ・DPI・ポインターの出入りは共通の処理 ([`dispatch`]) が受け、
/// 必要な所だけ各ダイアログのメソッドを呼ぶ。それ以外のメッセージは [`Dialog::handle`] へ渡す。
pub trait Dialog {
    /// 描画先と大きさ。
    fn surface(&mut self) -> &mut Surface;
    /// 1 フレームを描く (WM_PAINT)。
    fn paint(&mut self);
    /// 大きさが変わった (描画先と [`Surface`] の幅・高さは更新済み。この後で描き直す)。
    fn on_resized(&mut self) {}
    /// DPI が変わった (描画先は更新済み。この後で推奨の位置・大きさへ移す)。
    fn on_dpi_changed(&mut self) {}
    /// ポインターがウィンドウの外へ出た (この後で描き直す)。
    fn on_mouse_leave(&mut self) {}
    /// その他のメッセージ。処理したら Some を返す。
    fn handle(&mut self, hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT>;
}

/// ダイアログ下部の帯 (OK・キャンセルなどのボタンを置く) の高さ (DIP)。
pub const FOOTER: f32 = 60.0;

/// Direct2D で描くダイアログの描画先と、クライアント領域の大きさ (DIP)。
pub struct Surface {
    hwnd: HWND,
    /// 描画先 (作れなかった時は None で、何も描かない)
    pub gfx: Option<Gfx>,
    pub width: f32,
    pub height: f32,
    /// ウィンドウ外へ出た通知 (WM_MOUSELEAVE) を要求済みか
    tracking_leave: bool,
}

impl Surface {
    /// `hwnd` のいまのクライアント領域の大きさで作る。
    pub fn new(hwnd: HWND) -> Self {
        let s = window::scale(hwnd);
        let mut rc = RECT::default();
        // SAFETY: 自分のウィンドウのクライアント領域の取得
        unsafe {
            let _ = GetClientRect(hwnd, &mut rc);
        }
        Self {
            hwnd,
            gfx: Gfx::new().ok(),
            width: (rc.right - rc.left) as f32 / s,
            height: (rc.bottom - rc.top) as f32 / s,
            tracking_leave: false,
        }
    }

    /// 下部の帯の範囲。
    pub fn footer(&self) -> Rect {
        Rect::new(0.0, self.height - FOOTER, self.width, FOOTER)
    }

    /// 下部の帯に置く高さ `h` のボタンの上端 (帯の中で上下中央)。
    pub fn footer_button_y(&self, h: f32) -> f32 {
        self.height - FOOTER + (FOOTER - h) / 2.0
    }

    /// 下部の帯の地を塗る。
    pub fn fill_footer(&self, gfx: &Gfx) {
        gfx.fill_rect(self.footer(), crate::ui::pal().panel);
    }

    /// 描き直しを要求する。
    pub fn invalidate(&self) {
        // SAFETY: 再描画要求
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    /// ポインターがウィンドウの外へ出た時に WM_MOUSELEAVE が届くようにする (要求済みなら何もしない)。
    pub fn track_leave(&mut self) {
        if !self.tracking_leave {
            self.tracking_leave = window::track_leave(self.hwnd);
        }
    }
}

/// ダイアログ共通のメッセージを処理し、残りを [`Dialog::handle`] へ渡す。
fn dispatch(
    dialog: &mut dyn Dialog,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    match msg {
        WM_PAINT => {
            dialog.paint();
            // SAFETY: 描画済みとして領域を確定する
            unsafe {
                let _ = ValidateRect(Some(hwnd), None);
            }
        }
        WM_ERASEBKGND => return Some(LRESULT(1)),
        WM_SIZE => {
            let (w, h) = window::client_size(lparam);
            let s = window::scale(hwnd);
            let surface = dialog.surface();
            if let Some(g) = &surface.gfx {
                g.resize(w, h);
            }
            surface.width = w as f32 / s;
            surface.height = h as f32 / s;
            dialog.on_resized();
            dialog.surface().invalidate();
        }
        WM_DPICHANGED => {
            if let Some(g) = &dialog.surface().gfx {
                g.set_dpi((wparam.0 & 0xFFFF) as u32);
            }
            dialog.on_dpi_changed();
            // SAFETY: WM_DPICHANGED の lParam
            unsafe { window::apply_suggested_rect(hwnd, lparam) };
        }
        WM_MOUSELEAVE => {
            dialog.surface().tracking_leave = false;
            dialog.on_mouse_leave();
            dialog.surface().invalidate();
        }
        _ => return dialog.handle(hwnd, msg, wparam, lparam),
    }
    Some(LRESULT(0))
}

const CLASS: PCWSTR = w!("LaunchPanelDialog");

/// `owner` に所有されるダイアログを開く。`width`×`height` はクライアント領域の DIP。
/// 画面の作業領域の 9 割を超えないよう縮め、本体の中央に重ねて置く。
pub fn open(
    owner: HWND,
    title: &str,
    width: f64,
    height: f64,
    make: impl FnOnce(HWND) -> Box<dyn Dialog>,
) -> Option<HWND> {
    // SAFETY: ウィンドウクラスの登録とウィンドウの生成・配置
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hIcon: LoadIconW(Some(instance.into()), PCWSTR(1 as _)).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc); // 2回目以降は登録済みで失敗するが問題ない

        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;
        let ex_style = WS_EX_DLGMODALFRAME | WS_EX_ACCEPTFILES;
        let title = to_wide(title);
        let hwnd = CreateWindowExW(
            ex_style,
            CLASS,
            PCWSTR(title.as_ptr()),
            style,
            0,
            0,
            100,
            100,
            Some(owner),
            None,
            Some(instance.into()),
            None,
        )
        .ok()?;
        let dark = 1i32;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const _ as *const _,
            4,
        );

        // 本体のいるモニターの作業領域に収まる大きさで、本体の中央に重ねる
        let dpi = GetDpiForWindow(owner).max(96);
        let scale = dpi as f64 / 96.0;
        let work = window::work_area(MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST));
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: (width * scale) as i32,
            bottom: (height * scale) as i32,
        };
        let _ = AdjustWindowRectExForDpi(&mut rc, style, false, ex_style, dpi);
        let w = (rc.right - rc.left).min((work.right - work.left) * 9 / 10);
        let h = (rc.bottom - rc.top).min((work.bottom - work.top) * 9 / 10);
        let mut orc = RECT::default();
        let _ = GetWindowRect(owner, &mut orc);
        let x = (orc.left + (orc.right - orc.left - w) / 2)
            .clamp(work.left, (work.right - w).max(work.left));
        let y = (orc.top + (orc.bottom - orc.top - h) / 2)
            .clamp(work.top, (work.bottom - h).max(work.top));
        let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);

        let content: Box<Box<dyn Dialog>> = Box::new(make(hwnd));
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(content) as isize);
        let _ = EnableWindow(owner, false);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        Some(hwnd)
    }
}

/// ダイアログを閉じる。本体を先に有効へ戻すので、活性化は本体へ移る。
pub fn close(hwnd: HWND) {
    // SAFETY: 自分で開いたダイアログの破棄
    unsafe {
        if let Ok(owner) = GetWindow(hwnd, GW_OWNER) {
            let _ = EnableWindow(owner, true);
        }
        let _ = DestroyWindow(hwnd);
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: GWLP_USERDATA には open で設定した Box<Box<dyn Dialog>> だけが入る
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Box<dyn Dialog>;
        if msg == WM_NCDESTROY && !ptr.is_null() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
        } else if !ptr.is_null()
            && let Some(result) = dispatch(&mut **ptr, hwnd, msg, wparam, lparam)
        {
            return result;
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}
