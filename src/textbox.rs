//! Direct2D で描くダイアログに載せる、Windows 標準の 1 行入力欄 (EDIT) の共通処理。
//! 日本語入力・コピー＆ペーストは OS に任せ、枠はダイアログ側で描く。

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, CreateSolidBrush, DEFAULT_CHARSET,
    DeleteObject, FW_NORMAL, HBRUSH, HDC, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS, SetBkColor,
    SetTextColor,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use crate::platform::wide::to_wide;
use crate::render::{Color, Rect};

/// 入力欄の高さ (DIP)
pub const EDIT_H: f32 = 20.0;

/// `parent` の子として入力欄を作る。`cue` は空欄の時に薄く出す案内。
pub fn create(parent: HWND, id: usize, text: &str, cue: &str) -> HWND {
    let text = to_wide(text);
    let cue = to_wide(cue);
    // SAFETY: 子ウィンドウの生成と設定 (文字列は呼び出し中有効)
    unsafe {
        let edit = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            PCWSTR(text.as_ptr()),
            WS_CHILD | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
            0,
            0,
            10,
            10,
            Some(parent),
            Some(HMENU(id as *mut _)),
            None,
            None,
        )
        .unwrap_or_default();
        // EM_SETCUEBANNER
        SendMessageW(
            edit,
            0x1501,
            Some(WPARAM(1)),
            Some(LPARAM(cue.as_ptr() as isize)),
        );
        edit
    }
}

/// 入力欄の文字 (前後の空白を除く)。
pub fn text(edit: HWND) -> String {
    // SAFETY: 自分の子ウィンドウの文字の取得
    unsafe {
        let len = GetWindowTextLengthW(edit).max(0) as usize;
        let mut buf = vec![0u16; len + 1];
        let n = GetWindowTextW(edit, &mut buf).max(0) as usize;
        String::from_utf16_lossy(&buf[..n]).trim().to_owned()
    }
}

pub fn set_text(edit: HWND, text: &str) {
    let text = to_wide(text);
    // SAFETY: 自分の子ウィンドウの文字の設定
    unsafe {
        let _ = SetWindowTextW(edit, PCWSTR(text.as_ptr()));
    }
}

/// 入力欄を `frame` (クライアント座標の DIP) の内側、縦中央に置く。`visible` でなければ隠す。
pub fn place(edit: HWND, frame: Rect, scale: f32, visible: bool) {
    // SAFETY: 子ウィンドウの移動・表示切り替え
    unsafe {
        if !visible {
            let _ = ShowWindow(edit, SW_HIDE);
            return;
        }
        let (x, y, w, h) = (
            frame.x + 10.0,
            frame.y + (frame.h - EDIT_H) / 2.0,
            frame.w - 20.0,
            EDIT_H,
        );
        let _ = SetWindowPos(
            edit,
            None,
            (x * scale) as i32,
            (y * scale) as i32,
            (w * scale) as i32,
            (h * scale) as i32,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

/// 入力欄で押された Enter / Esc を、親ウィンドウの WM_KEYDOWN へ回す
/// (入力欄にフォーカスがあってもダイアログの保存・キャンセルが効くように)。
pub fn forward_enter_esc(edit: HWND, parent: HWND) {
    // SAFETY: 自分の子ウィンドウのサブクラス化 (入力欄と一緒に外れる)
    unsafe {
        let _ = SetWindowSubclass(edit, Some(enter_esc_proc), 1, parent.0 as usize);
    }
}

unsafe extern "system" fn enter_esc_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    parent: usize,
) -> LRESULT {
    let key = wparam.0 as u16;
    let is_action = key == VK_RETURN.0 || key == VK_ESCAPE.0;
    // SAFETY: 親ウィンドウへの転送と既定処理
    unsafe {
        match msg {
            WM_KEYDOWN if is_action => {
                let _ = PostMessageW(Some(HWND(parent as *mut _)), WM_KEYDOWN, wparam, LPARAM(0));
                LRESULT(0)
            }
            // 対応する WM_CHAR ('\r' と Esc) は捨てて、警告音を鳴らさない
            WM_CHAR if wparam.0 == 0x0D || wparam.0 == 0x1B => LRESULT(0),
            _ => DefSubclassProc(hwnd, msg, wparam, lparam),
        }
    }
}

/// 入力欄の字体と背景の色。ダイアログが 1 つ持ち、閉じる時に [`EditStyle::release`] で解放する。
pub struct EditStyle {
    font: HFONT,
    brush: HBRUSH,
}

impl EditStyle {
    /// いまのスキンの配色で作る (字体は [`EditStyle::update_font`] で設定する)。
    pub fn new() -> Self {
        // SAFETY: 入力欄の背景のブラシの生成 (release で解放する)
        let brush = unsafe { CreateSolidBrush(colorref(crate::ui::pal().control)) };
        Self {
            font: HFONT::default(),
            brush,
        }
    }

    /// 描画と同じ字体・DPI のフォントを作り直し、`edits` に設定する (古いものは解放する)。
    pub fn update_font(&mut self, edits: &[HWND], scale: f32, family: &str) {
        let new = font(scale, family);
        for &e in edits {
            set_font(e, new);
        }
        delete_font(std::mem::replace(&mut self.font, new));
    }

    /// WM_CTLCOLOREDIT への応答。入力欄を画面の配色にし、背景のブラシを返す。
    pub fn on_ctl_color(&self, wparam: WPARAM) -> LRESULT {
        let hdc = HDC(wparam.0 as *mut _);
        // SAFETY: 渡された DC への色設定
        unsafe {
            SetTextColor(hdc, colorref(crate::ui::pal().text));
            SetBkColor(hdc, colorref(crate::ui::pal().control));
        }
        LRESULT(self.brush.0 as isize)
    }

    /// 字体と背景のブラシを解放する。入力欄を破棄した後に呼ぶ (2 回目以降は何もしない)。
    pub fn release(&mut self) {
        delete_font(std::mem::take(&mut self.font));
        let brush = std::mem::take(&mut self.brush);
        if !brush.is_invalid() {
            // SAFETY: 自分で作ったブラシの解放
            unsafe {
                let _ = DeleteObject(HGDIOBJ(brush.0));
            }
        }
    }
}

/// 描画と同じ字体・DPI に合わせたフォント。不要になったら [`delete_font`] で解放する。
fn font(scale: f32, family: &str) -> HFONT {
    let family = to_wide(family);
    // SAFETY: フォントの生成
    unsafe {
        CreateFontW(
            -(13.0 * scale).round() as i32,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            PCWSTR(family.as_ptr()),
        )
    }
}

fn set_font(edit: HWND, font: HFONT) {
    // SAFETY: 自分の子ウィンドウへのフォント設定
    unsafe {
        SendMessageW(
            edit,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        );
    }
}

fn delete_font(font: HFONT) {
    if !font.is_invalid() {
        // SAFETY: 自分で作ったフォントの解放
        unsafe {
            let _ = DeleteObject(HGDIOBJ(font.0));
        }
    }
}

fn colorref(c: Color) -> COLORREF {
    let to = |v: f32| (v * 255.0).round() as u32;
    COLORREF(to(c.0) | (to(c.1) << 8) | (to(c.2) << 16))
}
