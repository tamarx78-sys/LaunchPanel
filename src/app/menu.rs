//! アイテムの右クリックメニュー: 編集・削除・ボタンの色・上下への移動。

use super::*;
use crate::config::color_label;

/// 右クリックメニューで選ばれた操作。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum ItemCommand {
    Edit,
    Delete,
    /// ボタンの色 (色番号)
    Color(usize),
    MoveUp,
    MoveDown,
}

/// 「ボタンの色」の最初のコマンド ID (色番号を足す)。
const COLOR_COMMAND: u32 = 100;

impl ItemCommand {
    /// メニュー項目のコマンド ID。
    fn id(self) -> u32 {
        match self {
            ItemCommand::Edit => 1,
            ItemCommand::Delete => 2,
            ItemCommand::MoveUp => 3,
            ItemCommand::MoveDown => 4,
            ItemCommand::Color(i) => COLOR_COMMAND + i as u32,
        }
    }

    /// TrackPopupMenu が返したコマンド ID の操作 (0 = 選ばずに閉じた、などは None)。
    fn from_id(id: i32) -> Option<Self> {
        let color = COLOR_COMMAND as i32..COLOR_COMMAND as i32 + BUTTON_COLORS as i32;
        match id {
            1 => Some(ItemCommand::Edit),
            2 => Some(ItemCommand::Delete),
            3 => Some(ItemCommand::MoveUp),
            4 => Some(ItemCommand::MoveDown),
            c if color.contains(&c) => {
                Some(ItemCommand::Color((c - COLOR_COMMAND as i32) as usize))
            }
            _ => None,
        }
    }
}

impl App {
    /// アイテムの上で右クリックを離した: メニューを出し、選ばれた操作を行う。
    pub(super) fn on_right_up(&mut self, x: f32, y: f32) {
        let Hit::Item(id) = self.hit(x, y) else {
            return;
        };
        let Some(index) = self.entries.iter().position(|e| e.id == id) else {
            return;
        };
        match self.item_menu(index) {
            Some(ItemCommand::Edit) => self.open_edit(id),
            Some(ItemCommand::Delete) => self.delete_item(id),
            Some(ItemCommand::Color(color)) => {
                self.entries[index].item.color = color;
                self.save();
                self.invalidate();
            }
            Some(c @ (ItemCommand::MoveUp | ItemCommand::MoveDown)) => {
                let step = if c == ItemCommand::MoveUp { -1 } else { 1 };
                if items::move_by(&mut self.entries, index, step) {
                    self.save();
                    self.relayout(true);
                }
            }
            None => {}
        }
    }

    /// `index` 番目のアイテムのメニューをカーソル位置に出し、選ばれた操作を返す。
    /// 出している間は自動非表示しない。
    fn item_menu(&mut self, index: usize) -> Option<ItemCommand> {
        let last = self.entries.len() - 1;
        let current_color = self.entries[index].item.color;
        let mut pt = POINT::default();
        let mut swatches = Vec::new();
        let append = |menu: HMENU, flags: MENU_ITEM_FLAGS, command: ItemCommand, text: PCWSTR| {
            // SAFETY: 関数内で作ったメニューへの項目の追加
            unsafe {
                let _ = AppendMenuW(menu, MF_STRING | flags, command.id() as usize, text);
            }
        };
        // SAFETY: メニューと色見本のビットマップは関数内で生成・破棄する
        let cmd = unsafe {
            let menu = CreatePopupMenu().ok()?;
            append(menu, MF_ENABLED, ItemCommand::Edit, w!("編集..."));
            append(menu, MF_ENABLED, ItemCommand::Delete, w!("削除"));
            // ボタンの色 (標準 + グループの色)
            if let Some(colors) = self.color_submenu(current_color, &mut swatches) {
                let _ = AppendMenuW(menu, MF_POPUP, colors.0 as usize, w!("ボタンの色"));
            }
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let enabled = |on: bool| if on { MF_ENABLED } else { MF_GRAYED };
            append(
                menu,
                enabled(index > 0),
                ItemCommand::MoveUp,
                w!("上へ移動"),
            );
            append(
                menu,
                enabled(index < last),
                ItemCommand::MoveDown,
                w!("下へ移動"),
            );
            let _ = GetCursorPos(&mut pt);
            self.modal += 1;
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                None,
                self.hwnd,
                None,
            );
            self.modal -= 1;
            let _ = DestroyMenu(menu);
            for b in swatches {
                let _ = DeleteObject(HGDIOBJ(b.0));
            }
            cmd.0
        };
        ItemCommand::from_id(cmd)
    }

    /// 「ボタンの色」のサブメニュー。色見本付きで、`current` の色に印を付ける。
    /// 作った色見本のビットマップは `swatches` へ足す (メニューを閉じた後で呼び出し側が破棄する)。
    fn color_submenu(&self, current: usize, swatches: &mut Vec<HBITMAP>) -> Option<HMENU> {
        let swatch_px = (16.0 * self.scale()).round() as i32;
        // SAFETY: サブメニューの生成と項目の追加 (文字列は呼び出し中有効)
        unsafe {
            let colors = CreatePopupMenu().ok()?;
            for i in 0..BUTTON_COLORS {
                // 色見本が印の欄に描かれてチェックが見えないので、今の色は名前に印を付ける
                let label = to_wide(&if i == current {
                    format!("{}  ✓", color_label(i))
                } else {
                    color_label(i)
                });
                let bitmap = menu_swatch(self.settings.item_button.color(i), swatch_px);
                swatches.extend(bitmap);
                let info = MENUITEMINFOW {
                    cbSize: size_of::<MENUITEMINFOW>() as u32,
                    fMask: MIIM_ID | MIIM_STRING | MIIM_FTYPE | MIIM_STATE | MIIM_BITMAP,
                    fType: MFT_RADIOCHECK,
                    fState: if i == current {
                        MFS_CHECKED
                    } else {
                        MFS_UNCHECKED
                    },
                    wID: ItemCommand::Color(i).id(),
                    dwTypeData: windows::core::PWSTR(label.as_ptr() as *mut _),
                    hbmpItem: bitmap.unwrap_or_default(),
                    ..Default::default()
                };
                let _ = InsertMenuItemW(colors, i as u32, true, &info);
            }
            Some(colors)
        }
    }
}

/// メニュー用の色見本 (角を丸めた四角、枠付き、32bpp のアルファ付き)。破棄は呼び出し側。
fn menu_swatch(c: Rgb, size: i32) -> Option<HBITMAP> {
    let size = size.max(8);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    // SAFETY: 大きさを指定した DIB を作り、確保された画素バッファにだけ書く
    unsafe {
        let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        if bits.is_null() {
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            return None;
        }
        let px = std::slice::from_raw_parts_mut(bits as *mut [u8; 4], (size * size) as usize);
        let last = size - 1;
        for y in 0..size {
            for x in 0..size {
                let edge = x == 0 || y == 0 || x == last || y == last;
                let corner = (x == 0 || x == last) && (y == 0 || y == last);
                // 事前乗算済みの BGRA。角は透明、外周は暗い枠
                px[(y * size + x) as usize] = if corner {
                    [0, 0, 0, 0]
                } else if edge {
                    [0x50, 0x50, 0x50, 0xFF]
                } else {
                    [c.2, c.1, c.0, 0xFF]
                };
            }
        }
        Some(bitmap)
    }
}

#[cfg(test)]
mod tests {
    use super::ItemCommand;

    #[test]
    fn command_ids_round_trip() {
        let all = [
            ItemCommand::Edit,
            ItemCommand::Delete,
            ItemCommand::MoveUp,
            ItemCommand::MoveDown,
            ItemCommand::Color(0),
            ItemCommand::Color(super::BUTTON_COLORS - 1),
        ];
        for c in all {
            assert_eq!(ItemCommand::from_id(c.id() as i32), Some(c));
        }
    }

    #[test]
    fn unknown_ids_are_none() {
        // 0 はメニューを選ばずに閉じた時
        assert_eq!(ItemCommand::from_id(0), None);
        assert_eq!(ItemCommand::from_id(5), None);
        assert_eq!(
            ItemCommand::from_id((super::COLOR_COMMAND as usize + super::BUTTON_COLORS) as i32),
            None
        );
    }
}
