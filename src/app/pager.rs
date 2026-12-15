//! ページ: アイテムの帯をページに分けた並びと、表示中の横位置。ページ送り (矢印・ホイール・スワイプ)。

use super::*;

/// ホイールでページを送った後、次の送りを受け付けるまでの間 (連続入力でページを飛ばさない)
const WHEEL_COOLDOWN: Duration = Duration::from_millis(280);
/// スワイプでページを送る距離 (ウィンドウ幅に対する割合) と、素早く払った時の距離・時間
const SWIPE_RATIO: f32 = 0.2;
const FLICK_DISTANCE: f32 = 30.0;
const FLICK_TIME: Duration = Duration::from_millis(300);
/// ページ切替のスライドの時定数 (約 180 ms で収束)
const PAGE_TAU: f32 = 0.045;

/// ページの並びと表示中の横位置。座標はコンテンツ座標。
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Pager {
    /// 1 ページの件数・ページ数・表示中のページ
    pub per_page: usize,
    pub pages: usize,
    pub page: usize,
    /// 表示列数・1 列の幅・1 列の行数・帯全体の列数 (ページの位置を決める)
    pub columns: usize,
    pub column_w: f32,
    pub rows: usize,
    pub total_columns: usize,
    /// 表示中の横位置と目標 ([`Pager::page_x`])
    pub view_x: f32,
    pub view_target: f32,
}

impl Default for Pager {
    fn default() -> Self {
        Self {
            per_page: 1,
            pages: 1,
            page: 0,
            columns: 1,
            column_w: 0.0,
            rows: 1,
            total_columns: 0,
            view_x: 0.0,
            view_target: 0.0,
        }
    }
}

impl Pager {
    /// 並びを決め直す。1 ページの件数か列数が変わったら (リサイズなど)、
    /// それまで表示中の左端にあったアイテムが見えるページへ移る。
    pub fn arrange(
        &mut self,
        count: usize,
        per_page: usize,
        pages: usize,
        columns: usize,
        column_w: f32,
    ) {
        let rows = (per_page / columns).max(1);
        let anchor = self.first_visible_index();
        let regrid = (per_page, columns) != (self.per_page, self.columns);
        self.per_page = per_page;
        self.pages = pages;
        self.columns = columns;
        self.column_w = column_w;
        self.rows = rows;
        self.total_columns = layout::total_columns(count, rows);
        self.page = if regrid {
            layout::page_of_column(anchor / rows, columns, pages)
        } else {
            self.page.min(pages - 1)
        };
    }

    /// `page` を表示する時の横位置。最後のページは残りの列の分だけ進む。
    pub fn page_x(&self, page: usize) -> f32 {
        layout::page_offset(page, self.columns, self.total_columns) as f32 * self.column_w
    }

    /// 表示中のページの左上にあるアイテムの配列上の位置。
    pub fn first_visible_index(&self) -> usize {
        if self.pages <= 1 {
            return 0;
        }
        layout::page_offset(self.page, self.columns, self.total_columns) * self.rows
    }

    /// `index` 番目のアイテムがあるページ。
    pub fn page_of_index(&self, index: usize) -> usize {
        layout::page_of_column(index / self.rows.max(1), self.columns, self.pages)
    }

    /// ページ番号を範囲に収める (範囲外は端のページ)。
    pub fn clamp(&self, page: isize) -> usize {
        page.clamp(0, self.pages as isize - 1) as usize
    }

    /// スライドが止まっているか。
    pub fn is_settled(&self) -> bool {
        (self.view_target - self.view_x).abs() <= 0.3
    }

    /// スライドを `dt` 秒進める。まだ動いていれば true。
    pub fn step(&mut self, dt: f32) -> bool {
        let dv = self.view_target - self.view_x;
        if dv.abs() > 0.3 {
            self.view_x += dv * (1.0 - (-dt / PAGE_TAU).exp());
            true
        } else {
            self.view_x = self.view_target;
            false
        }
    }
}

/// 背景を左右にドラッグしてページを切り替える操作。
pub(super) struct Swipe {
    pub start_x: f32,
    pub start_view: f32,
    pub started: Instant,
    /// しきい値を超えて動かした (超えなければ何もしない)
    pub moved: bool,
}

impl App {
    /// `page` へ切り替える (範囲外は端のページ)。スライドは描画のたびに進める。
    pub(super) fn go_page(&mut self, page: isize) {
        if self.pager.is_settled() && !self.animate_moves {
            // 止まっていた所から動き始める。前回の描画からの経過時間で 1 フレーム目が
            // 大きく跳ばないよう、時刻を取り直す
            self.last_frame = Instant::now();
        }
        self.pager.page = self.pager.clamp(page);
        self.pager.view_target = self.pager.page_x(self.pager.page);
        self.invalidate();
    }

    /// `index` 番目のアイテムがあるページへ切り替える。
    pub(super) fn go_page_of(&mut self, index: usize) {
        if self.pager.pages > 1 {
            self.go_page(self.pager.page_of_index(index) as isize);
        }
    }

    /// ページ切替の帯の部品 (前へ・次へ・各ページの点)。点が収まらない時は点を省き、番号を描く。
    pub(super) fn pager_parts(&self) -> (Rect, Rect, Option<Vec<Rect>>) {
        let bar = self.pager_rect();
        let (arrow_w, dot_w) = (30.0, 14.0);
        let dots_w = self.pager.pages as f32 * dot_w;
        let fits = dots_w + (arrow_w + 8.0) * 2.0 <= bar.w - 16.0;
        let middle_w = if fits { dots_w } else { 64.0 };
        let left = (bar.w - middle_w) / 2.0;
        let prev = Rect::new(left - 8.0 - arrow_w, bar.y + 2.0, arrow_w, bar.h - 4.0);
        let next = Rect::new(left + middle_w + 8.0, bar.y + 2.0, arrow_w, bar.h - 4.0);
        let dots = fits.then(|| {
            (0..self.pager.pages)
                .map(|i| Rect::new(left + i as f32 * dot_w, bar.y, dot_w, bar.h))
                .collect()
        });
        (prev, next, dots)
    }

    pub(super) fn pager_rect(&self) -> Rect {
        Rect::new(
            0.0,
            self.items_top() + self.body_height() - PAGER_H,
            self.width,
            PAGER_H,
        )
    }

    /// ホイール 1 ノッチで 1 ページ送る。`forward` が正なら次のページ (下・右回し)。
    /// 細かい量で届く入力 (タッチパッド) は 1 ノッチ分たまってから送り、送った直後の入力は捨てる。
    pub(super) fn on_wheel(&mut self, forward: i32) {
        if self.pager.pages <= 1 || self.pointer.drag.is_some() || self.pointer.swipe.is_some() {
            return;
        }
        if self.pointer.last_flip.elapsed() < WHEEL_COOLDOWN {
            self.pointer.wheel_acc = 0;
            return;
        }
        self.pointer.wheel_acc += forward;
        if self.pointer.wheel_acc.abs() >= 120 {
            let step = self.pointer.wheel_acc.signum() as isize;
            self.pointer.wheel_acc = 0;
            self.pointer.last_flip = Instant::now();
            self.go_page(self.pager.page as isize + step);
        }
    }

    pub(super) fn update_swipe(&mut self, x: f32) {
        let max = self.pager.page_x(self.pager.pages - 1);
        let Some(s) = &mut self.pointer.swipe else {
            return;
        };
        let dx = x - s.start_x;
        if !s.moved && dx.abs() < DRAG_THRESHOLD {
            return;
        }
        s.moved = true;
        let mut v = s.start_view - dx;
        // 最初と最後のページの外は抵抗を付けて少しだけ動かす
        if v < 0.0 {
            v *= 0.3;
        } else if v > max {
            v = max + (v - max) * 0.3;
        }
        self.pager.view_x = v;
        self.pager.view_target = v;
        self.invalidate();
    }

    /// 指を離した時、十分動かしたか素早く払っていれば隣のページへ、そうでなければ元のページへ戻す。
    pub(super) fn finish_swipe(&mut self, x: f32) {
        let Some(s) = self.pointer.swipe.take() else {
            return;
        };
        if !s.moved {
            return;
        }
        let dx = x - s.start_x;
        let flick = s.started.elapsed() < FLICK_TIME && dx.abs() >= FLICK_DISTANCE;
        let step = if flick || dx.abs() >= self.width * SWIPE_RATIO {
            -dx.signum() as isize
        } else {
            0
        };
        self.go_page(self.pager.page as isize + step);
    }

    /// ページ切替の帯 (前へ・ページの点・次へ)。点が収まらない幅では「現在 / 全体」を描く。
    pub(super) fn draw_pager(&self) {
        let gfx = &self.gfx;
        let skin = crate::skin::palette();
        let (prev, next, dots) = self.pager_parts();
        if self.hifi() {
            // Hi-Fi: 矢印と点を彫り込んだくぼみに収める
            crate::hifi::pager_well(
                gfx,
                Rect::new(
                    prev.x - 2.0,
                    prev.y - 1.0,
                    next.x + next.w - prev.x + 4.0,
                    prev.h + 2.0,
                ),
            );
        }
        for (r, hit, glyph, enabled) in [
            (prev, Hit::PagePrev, "\u{E76B}", self.pager.page > 0),
            (
                next,
                Hit::PageNext,
                "\u{E76C}",
                self.pager.page + 1 < self.pager.pages,
            ),
        ] {
            if self.pointer.hover == hit && enabled {
                crate::ui::pill(gfx, r, true);
            }
            let color = if enabled {
                skin.overlay_text
            } else {
                skin.scrollbar.with_alpha(skin.scrollbar.3 * 0.5)
            };
            gfx.text(glyph, r, color, TextStyle::Glyph);
        }
        match dots {
            Some(dots) => {
                for (i, r) in dots.iter().enumerate() {
                    let current = i == self.pager.page;
                    let d = if current || self.pointer.hover == Hit::PageDot(i) {
                        7.0
                    } else {
                        5.0
                    };
                    let dot = Rect::new(r.x + (r.w - d) / 2.0, r.y + (r.h - d) / 2.0, d, d);
                    let color = if current {
                        skin.overlay_text
                    } else {
                        skin.scrollbar
                    };
                    gfx.fill_round(dot, d / 2.0, color);
                }
            }
            None => {
                let text = format!("{} / {}", self.pager.page + 1, self.pager.pages);
                let left = prev.x + prev.w + 8.0;
                gfx.text(
                    &text,
                    Rect::new(left, prev.y, next.x - 8.0 - left, prev.h),
                    skin.overlay_text,
                    TextStyle::Small,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Pager;

    /// 10 件を 2 列 × 2 行のページに並べる (5 列の帯、3 ページ)。
    fn paged() -> Pager {
        let mut p = Pager::default();
        p.arrange(10, 4, 3, 2, 100.0);
        p
    }

    #[test]
    fn arrange_sets_grid() {
        let p = paged();
        assert_eq!((p.rows, p.total_columns, p.page), (2, 5, 0));
    }

    #[test]
    fn last_page_aligns_strip_end_to_view_end() {
        let p = paged();
        assert_eq!(p.page_x(0), 0.0);
        assert_eq!(p.page_x(1), 200.0);
        // 5 列の帯を 2 列ずつ表示するので、最後のページは 3 列目から
        assert_eq!(p.page_x(2), 300.0);
    }

    #[test]
    fn regrid_keeps_first_visible_item() {
        let mut p = paged();
        p.page = 1; // 左上は 4 番目のアイテム
        assert_eq!(p.first_visible_index(), 4);
        // 1 列 × 2 行になると、4 番目は 3 列目 = 3 ページ目
        p.arrange(10, 2, 5, 1, 100.0);
        assert_eq!(p.page, 2);
    }

    #[test]
    fn same_grid_keeps_page_within_range() {
        let mut p = paged();
        p.page = 2;
        p.arrange(6, 4, 2, 2, 100.0);
        assert_eq!(p.page, 1);
    }

    #[test]
    fn clamp_and_page_of_index() {
        let p = paged();
        assert_eq!(p.clamp(-1), 0);
        assert_eq!(p.clamp(7), 2);
        assert_eq!(p.page_of_index(0), 0);
        assert_eq!(p.page_of_index(5), 1);
        assert_eq!(p.page_of_index(9), 2);
    }

    #[test]
    fn step_converges_to_target() {
        let mut p = paged();
        p.view_target = 200.0;
        assert!(!p.is_settled());
        for _ in 0..100 {
            p.step(0.016);
        }
        assert!(!p.step(0.016));
        assert_eq!(p.view_x, 200.0);
        assert!(p.is_settled());
    }
}
