//! アイテムのドラッグでの並び替え。左右端で止まると隣のページへ送る。

use super::*;

/// 左右端で止まってからページを送るまで (止まり続ける間は繰り返す)
const DWELL_MS: u32 = 450;
/// ドラッグ中にページを送るアイテム領域の左右端の幅
const DWELL_MARGIN: f32 = 24.0;

/// `(x, y)` がアイテム領域 `area` の左右端 (ページを送る所) にあるか。
/// -1 = 左端、1 = 右端、0 = どちらでもない (1 ページだけの時・領域の上下の外も 0)。
fn dwell_edge(area: Rect, x: f32, y: f32, paged: bool) -> i32 {
    if !paged || y < area.y || y >= area.y + area.h {
        0
    } else if x < area.x + DWELL_MARGIN {
        -1
    } else if x >= area.x + area.w - DWELL_MARGIN {
        1
    } else {
        0
    }
}

impl App {
    pub(super) fn update_drag(&mut self, x: f32, y: f32) {
        let area = self.item_area();
        let Some(drag) = &mut self.pointer.drag else {
            return;
        };
        drag.pointer = (x, y);

        // アイテム領域の左右端でしばらく止まると隣のページへ送る
        let edge = dwell_edge(area, x, y, self.pager.pages > 1);
        if edge != self.pointer.dwell {
            self.pointer.dwell = edge;
            if edge == 0 {
                self.kill_timer(TIMER_DWELL);
            } else {
                self.set_timer(TIMER_DWELL, DWELL_MS);
            }
        }

        // 対象ボタンの上半分なら前、下半分なら後へ挿入 (スライド中も行き先のページで判定する)
        if !area.contains(x, y) {
            self.invalidate();
            return;
        }
        let (cx, cy) = (x + self.pager.view_target, y - self.items_top());
        if let Some(&(target, slot)) = self.slots.iter().find(|(_, r)| r.contains(cx, cy)) {
            let drag = self.pointer.drag.as_mut().unwrap();
            if target != drag.id {
                let after = cy >= slot.y + slot.h / 2.0;
                let order = items::reorder(&drag.order, drag.id, target, after);
                if order != drag.order {
                    drag.order = order;
                    self.relayout(true);
                }
            }
        }
        self.invalidate();
    }

    /// ドラッグ中に左右端で止まっていたら隣のページへ送り、止まり続ける間は繰り返す。
    pub(super) fn on_dwell(&mut self) {
        let Some(pointer) = self.pointer.drag.as_ref().map(|d| d.pointer) else {
            self.pointer.dwell = 0;
            return;
        };
        let target = self.pager.page as isize + self.pointer.dwell as isize;
        if self.pointer.dwell == 0 || target < 0 || target >= self.pager.pages as isize {
            return;
        }
        self.go_page(target);
        self.set_timer(TIMER_DWELL, DWELL_MS);
        self.update_drag(pointer.0, pointer.1);
    }

    /// 左ボタンを離した時点の順序を確定して保存する。掴んでいたボタンは
    /// 追従表示の位置から新しい場所へ滑らかに収まる。
    pub(super) fn finish_drag(&mut self) {
        let Some(drag) = self.pointer.drag.take() else {
            return;
        };
        self.pointer.press = None;
        self.pointer.dwell = 0;
        self.kill_timer(TIMER_DWELL);
        let changed = drag.order != self.entries.iter().map(|e| e.id).collect::<Vec<_>>();
        let floating = (
            drag.pointer.0 - drag.grab.0 + self.pager.view_x,
            drag.pointer.1 - drag.grab.1 - self.items_top(),
        );
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == drag.id) {
            e.pos = floating;
        }
        if changed {
            self.entries.sort_by_key(|e| {
                drag.order
                    .iter()
                    .position(|&id| id == e.id)
                    .unwrap_or(usize::MAX)
            });
            self.save();
        }
        self.relayout(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dwell_edge_detects_left_and_right_margins() {
        let area = Rect::new(0.0, 40.0, 300.0, 200.0);
        assert_eq!(dwell_edge(area, 10.0, 100.0, true), -1);
        assert_eq!(dwell_edge(area, 290.0, 100.0, true), 1);
        assert_eq!(dwell_edge(area, 150.0, 100.0, true), 0);
    }

    #[test]
    fn dwell_edge_ignores_outside_rows_and_single_page() {
        let area = Rect::new(0.0, 40.0, 300.0, 200.0);
        assert_eq!(dwell_edge(area, 10.0, 30.0, true), 0);
        assert_eq!(dwell_edge(area, 10.0, 240.0, true), 0);
        assert_eq!(dwell_edge(area, 10.0, 100.0, false), 0);
    }
}
