//! ウィンドウの端を掴んだリサイズ。離した時に幅を列単位へスナップして保存する。

use super::*;

/// 掴んだ時の矩形 `r` を、辺 `dir` (DIR_* の組み合わせ) でカーソルの移動量 `(dx, dy)` だけ動かした
/// 位置と大きさ `(x, y, 幅, 高さ)`。幅・高さは `min` 未満にせず、左辺・上辺を動かす時は反対の辺を固定する。
fn resized(r: RECT, dir: u8, dx: i32, dy: i32, min: i32) -> (i32, i32, i32, i32) {
    let (mut x, mut y, mut w, mut h) = (r.left, r.top, r.right - r.left, r.bottom - r.top);
    if dir & DIR_LEFT != 0 {
        w = (r.right - r.left - dx).max(min);
        x = r.right - w;
    } else if dir & DIR_RIGHT != 0 {
        w = (r.right - r.left + dx).max(min);
    }
    if dir & DIR_TOP != 0 {
        h = (r.bottom - r.top - dy).max(min);
        y = r.bottom - h;
    } else if dir & DIR_BOTTOM != 0 {
        h = (r.bottom - r.top + dy).max(min);
    }
    (x, y, w, h)
}

impl App {
    pub(super) fn update_resize(&mut self) {
        let Some(op) = &self.pointer.resize else {
            return;
        };
        let mut cursor = POINT::default();
        // SAFETY: カーソル位置の取得
        if unsafe { GetCursorPos(&mut cursor) }.is_err() {
            return;
        }
        let (dx, dy) = (cursor.x - op.cursor.x, cursor.y - op.cursor.y);
        let min = (MIN_INNER_SIZE as f32 * self.scale()).ceil() as i32;
        let (x, y, w, h) = resized(op.rect, op.dir, dx, dy, min);
        // SAFETY: 自分のウィンドウの移動・リサイズ (WM_SIZE で再レイアウトと描画が行われる)
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        self.paint();
    }

    /// 利用者のリサイズ完了時だけ、幅を列単位へスナップして内側サイズを保存する。
    pub(super) fn finish_resize(&mut self, dir: u8) {
        let scale = self.scale() as f64;
        let mut rc = RECT::default();
        // SAFETY: 自分のウィンドウ矩形の取得
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut rc);
        }
        let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
        let column = self.column_width();
        let columns = layout::column_count(w as f64 / scale, column, self.entries.len());
        let target_dip = layout::snapped_width(columns, column);
        let target_px = (target_dip * scale).round() as i32;
        if target_px != w {
            // 左辺で操作した場合は右端を固定してスナップする
            let x = if dir & DIR_LEFT != 0 {
                rc.right - target_px
            } else {
                rc.left
            };
            // SAFETY: 自分のウィンドウのリサイズ
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    x,
                    rc.top,
                    target_px,
                    h,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
        self.settings.window.inner_width = Some(target_dip);
        self.settings.window.inner_height =
            Some(((h as f64 / scale) * 100.0).round() / 100.0).map(|v| v.max(MIN_INNER_SIZE));
        self.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: RECT = RECT {
        left: 100,
        top: 50,
        right: 500,
        bottom: 350,
    };

    #[test]
    fn right_and_bottom_edges_grow_from_top_left() {
        assert_eq!(
            resized(R, DIR_RIGHT | DIR_BOTTOM, 20, 10, 200),
            (100, 50, 420, 310)
        );
    }

    #[test]
    fn left_and_top_edges_keep_opposite_side_fixed() {
        assert_eq!(
            resized(R, DIR_LEFT | DIR_TOP, 20, 10, 200),
            (120, 60, 380, 290)
        );
    }

    #[test]
    fn size_does_not_go_below_minimum() {
        // 左辺を右へ大きく動かしても幅は min で止まり、右端は動かない
        assert_eq!(resized(R, DIR_LEFT, 1000, 0, 200), (300, 50, 200, 300));
        assert_eq!(resized(R, DIR_BOTTOM, 0, -1000, 200), (100, 50, 400, 200));
    }

    #[test]
    fn side_edges_do_not_change_the_other_axis() {
        assert_eq!(resized(R, DIR_RIGHT, 30, 99, 200), (100, 50, 430, 300));
    }
}
