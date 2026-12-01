//! Direct2D で描くダイアログに載せる、Windows 標準の 1 行入力欄 (EDIT) の共通処理。
//! 日本語入力・コピー＆ペーストは OS に任せ、枠はダイアログ側で描く。

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, DEFAULT_CHARSET, DeleteObject, FW_NORMAL,
    HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS,
};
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

/// 描画と同じ字体・DPI に合わせたフォント。不要になったら [`delete_font`] で解放する。
pub fn font(scale: f32, family: &str) -> HFONT {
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

pub fn set_font(edit: HWND, font: HFONT) {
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

pub fn delete_font(font: HFONT) {
    if !font.is_invalid() {
        // SAFETY: 自分で作ったフォントの解放
        unsafe {
            let _ = DeleteObject(HGDIOBJ(font.0));
        }
    }
}

pub fn colorref(c: Color) -> COLORREF {
    let to = |v: f32| (v * 255.0).round() as u32;
    COLORREF(to(c.0) | (to(c.1) << 8) | (to(c.2) << 16))
}
