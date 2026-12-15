//! ポップアップメニュー: 生成・項目の追加・表示・破棄をまとめる。
//!
//! コマンド ID 0 は「何も選ばずに閉じた」を表すので、項目には 1 以上の ID を付ける。

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, HMENU, MENU_ITEM_FLAGS, MF_CHECKED, MF_GRAYED,
    MF_POPUP, MF_SEPARATOR, MF_STRING, TPM_RETURNCMD, TRACK_POPUP_MENU_FLAGS, TrackPopupMenu,
};
use windows::core::PCWSTR;

use super::wide::to_wide;

/// ポップアップメニュー。破棄 (`DestroyMenu`) は `Drop` で行う。
pub struct Popup(HMENU);

impl Popup {
    pub fn new() -> Option<Self> {
        // SAFETY: 空のポップアップメニューの生成。破棄は Drop
        unsafe { CreatePopupMenu().ok().map(Self) }
    }

    /// メニューのハンドル (既定の項目の指定など、ここにない操作に使う)。
    pub fn handle(&self) -> HMENU {
        self.0
    }

    /// 文字の項目を足す。`flags` は `MF_STRING` に足す (`MF_GRAYED`・`MF_MENUBARBREAK` など)。
    pub fn item_flags(&self, id: usize, text: &str, flags: MENU_ITEM_FLAGS) {
        let label = to_wide(text);
        // SAFETY: 文字列は呼び出し中有効 (メニューが写しを持つ)
        unsafe {
            let _ = AppendMenuW(self.0, MF_STRING | flags, id, PCWSTR(label.as_ptr()));
        }
    }

    /// 文字の項目を足す。`checked` ならチェックの印を付ける。
    pub fn item(&self, id: usize, text: &str, checked: bool) {
        let flags = if checked {
            MF_CHECKED
        } else {
            MENU_ITEM_FLAGS(0)
        };
        self.item_flags(id, text, flags);
    }

    /// 選べない説明の項目を足す。
    pub fn note(&self, text: &str) {
        self.item_flags(0, text, MF_GRAYED);
    }

    pub fn separator(&self) {
        // SAFETY: 区切り線の追加
        unsafe {
            let _ = AppendMenuW(self.0, MF_SEPARATOR, 0, PCWSTR::null());
        }
    }

    /// サブメニューを足す。サブメニューの破棄は親メニューの破棄に含まれる。
    pub fn submenu(&self, sub: HMENU, text: &str) {
        let label = to_wide(text);
        // SAFETY: 文字列は呼び出し中有効
        unsafe {
            let _ = AppendMenuW(self.0, MF_POPUP, sub.0 as usize, PCWSTR(label.as_ptr()));
        }
    }

    /// スクリーン座標 `pt` に出し、選ばれたコマンド ID を返す (選ばずに閉じたら 0)。
    /// `flags` には `TPM_RETURNCMD` を足す。
    pub fn track(&self, owner: HWND, pt: POINT, flags: TRACK_POPUP_MENU_FLAGS) -> usize {
        // SAFETY: owner は呼び出し側のウィンドウ。メニューは self が持つ
        unsafe {
            TrackPopupMenu(self.0, TPM_RETURNCMD | flags, pt.x, pt.y, None, owner, None).0 as usize
        }
    }
}

impl Drop for Popup {
    fn drop(&mut self) {
        // SAFETY: new で作ったメニュー。サブメニューもまとめて破棄される
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}
