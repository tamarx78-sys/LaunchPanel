//! 複数列レイアウトの計算。列数は「幅 / 列幅」を四捨五入して決める。
//! スナップ後の幅は列幅のちょうど整数倍になり、列数が切り替わる閾値 (x.5 倍) から
//! 最も遠いので、DPI や小数座標の丸め誤差で列数が増減しない。

use crate::config::MIN_INNER_SIZE;

/// 現在のウィンドウ幅から表示列数を決める。`item_count` が 1 以上なら列数の上限になる。
pub fn column_count(window_width: f64, column_width: f64, item_count: usize) -> usize {
    if !window_width.is_finite() || !column_width.is_finite() || column_width <= 0.0 {
        return 1;
    }
    let columns = ((window_width / column_width + 0.5).floor() as usize).max(1);
    if item_count >= 1 {
        columns.min(item_count)
    } else {
        columns
    }
}

/// 列数に対応するウィンドウ幅 (スナップ先)。
pub fn snapped_width(columns: usize, column_width: f64) -> f64 {
    (columns.max(1) as f64 * column_width).max(MIN_INNER_SIZE)
}

/// 1列の幅を変更した時の新しいウィンドウ幅。現在の列数を維持する。
pub fn width_for_column_width_change(
    current: f64,
    old_column: f64,
    new_column: f64,
    item_count: usize,
) -> f64 {
    snapped_width(column_count(current, old_column, item_count), new_column)
}

/// 各列に割り当てる件数。割り切れない分は左の列から1件ずつ多く割り当てる。
pub fn column_sizes(item_count: usize, columns: usize) -> Vec<usize> {
    let columns = columns.max(1);
    (0..columns)
        .map(|c| item_count / columns + usize::from(c < item_count % columns))
        .collect()
}

/// 配列上の位置から (列, 行) を求める。左列の上から下へ、次に右の列へ並べる。
pub fn cells(item_count: usize, columns: usize) -> Vec<(usize, usize)> {
    column_sizes(item_count, columns)
        .into_iter()
        .enumerate()
        .flat_map(|(c, n)| (0..n).map(move |r| (c, r)))
        .collect()
}

/// 高さ `area_h` に収まる行数 (最低 1)。`row_h` は行の間隔、`last_h` は最後の行に要る高さ
/// (行の間の余白を除いたボタンの下端まで)。
pub fn rows_fit(area_h: f32, row_h: f32, last_h: f32) -> usize {
    if !area_h.is_finite() || row_h <= 0.0 || area_h < last_h {
        return 1;
    }
    // 小数座標の丸めで 1 行減らないよう、わずかに余裕を見る
    ((area_h - last_h + 0.01) / row_h).floor() as usize + 1
}

/// ページ分割。全件が `full_h` に収まれば 1 ページ、収まらなければページ切替の表示分を
/// 除いた `paged_h` で 1 ページの件数を決める。戻り値は (1 ページの件数, ページ数)。
/// `paged_h` ≤ `full_h` なので、分割するかどうかの判定はページ切替の表示の有無で揺れない。
pub fn paginate(
    item_count: usize,
    columns: usize,
    full_h: f32,
    paged_h: f32,
    row_h: f32,
    last_h: f32,
) -> (usize, usize) {
    let columns = columns.max(1);
    let full = columns * rows_fit(full_h, row_h, last_h);
    if item_count <= full {
        return (full, 1);
    }
    let per_page = columns * rows_fit(paged_h, row_h, last_h);
    (per_page, item_count.div_ceil(per_page))
}

/// 配列上の位置から (列, 行) を求める。1 ページに収まる時は [`cells`] と同じ (各列の件数を均等にする)。
/// 複数ページの時は全アイテムを 1 本の帯として、各列を `rows` 行まで上から埋めてから右の列へ進む
/// (どのページも列数・ボタンの大きさは同じ)。
pub fn strip_cells(
    item_count: usize,
    columns: usize,
    rows: usize,
    paged: bool,
) -> Vec<(usize, usize)> {
    if !paged {
        return cells(item_count, columns);
    }
    let rows = rows.max(1);
    (0..item_count).map(|i| (i / rows, i % rows)).collect()
}

/// 帯全体の列数。
pub fn total_columns(item_count: usize, rows: usize) -> usize {
    item_count.div_ceil(rows.max(1))
}

/// `page` を表示する時の左端の列。ページは表示列数ずつ進むが、最後のページは
/// 帯の右端が表示の右端に揃う所までしか進めない (残りの列の分だけ動く)。
pub fn page_offset(page: usize, columns: usize, total_columns: usize) -> usize {
    (page * columns).min(total_columns.saturating_sub(columns))
}

/// 左端が `column` 列目を含むページ (その列が見える最初のページ)。
pub fn page_of_column(column: usize, columns: usize, pages: usize) -> usize {
    (column / columns.max(1)).min(pages.saturating_sub(1))
}

/// 正方形ボタンの中身の配置 (ボタン左上からの相対座標、DIP)。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileParts {
    /// アイコンの左上と一辺
    pub icon: (f32, f32, f32),
    /// 名前の枠 (x, y, 幅, 高さ)。2 行分の高さ
    pub label: (f32, f32, f32, f32),
    pub font_size: f32,
    pub line_height: f32,
}

/// 正方形ボタンのアイコンの最大の一辺 (DIP)。アイコンはこの大きさで取得する
pub const TILE_ICON_MAX: f32 = 48.0;
const TILE_ICON_MIN: f32 = 16.0;

/// 正方形ボタン (`w`×`h`) の中で、アイコンを上部中央、名前 (最大 2 行) を下部中央に置く。
/// 余白・文字・アイコンの大きさはボタンの大きさに合わせて変える。
pub fn tile_parts(w: f32, h: f32) -> TileParts {
    let s = w.min(h).max(1.0);
    let pad = (s * 0.07).clamp(4.0, 10.0);
    let font_size = (s * 0.13).clamp(10.0, 13.0);
    let line_height = (font_size * 1.3).round();
    let label_h = line_height * 2.0;
    let label_y = (h - pad - label_h).max(0.0);
    let gap = (s * 0.04).clamp(2.0, 6.0);
    let area_h = (label_y - gap - pad).max(0.0);
    let icon = area_h
        .min(s * 0.5)
        .clamp(TILE_ICON_MIN, TILE_ICON_MAX)
        .floor();
    let icon_y = pad + ((area_h - icon) / 2.0).max(0.0);
    let label_pad = (pad * 0.5).max(2.0);
    TileParts {
        icon: (((w - icon) / 2.0).round(), icon_y.round(), icon),
        label: (label_pad, label_y, (w - label_pad * 2.0).max(0.0), label_h),
        font_size,
        line_height,
    }
}

// ───────────── 上部の情報エリア ─────────────

/// 情報エリアの左右の余白
pub const DASH_PAD_X: f32 = 14.0;
/// 1 段の高さ (時計・上下に重ねた CPU と GPU・縦に積んだドライブ)
pub const DASH_ROW_H: f32 = 56.0;
const DASH_TOP: f32 = 4.0;
const DASH_BOTTOM: f32 = 10.0;
/// 時計・計器・ドライブの間隔 (区切り線はこの中央)
pub const DASH_GAP: f32 = 18.0;
/// 時計の幅
pub const DASH_CLOCK_W: f32 = 100.0;
/// 計器 (CPU・GPU) の最小幅
const DASH_METER_MIN_W: f32 = 130.0;
/// ドライブの 1 列の最小幅・最大幅と、1 行の高さの範囲
const DASH_DRIVE_MIN_W: f32 = 72.0;
const DASH_DRIVE_MAX_W: f32 = 170.0;
const DASH_DRIVE_ROW_MIN: f32 = 11.0;
const DASH_DRIVE_ROW_MAX: f32 = 16.0;
/// 1 段に収まらない時に、ドライブを別の段へ並べる時の 1 つの幅
const DASH_DRIVE_GRID_W: f32 = 124.0;

/// 情報エリアの配置 (情報エリアの左上からの座標)。幅と項目数だけで決まり、
/// ボタンの大きさには依存しない。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dash {
    /// 時計の枠 (x, y, 幅)。高さは [`DASH_ROW_H`]
    pub clock: (f32, f32, f32),
    /// 計器 (CPU・GPU を上下に重ねる) の枠 (x, y, 幅)。高さは [`DASH_ROW_H`]
    pub meters: (f32, f32, f32),
    /// ドライブの枠 (x, y, 幅、高さ)。各列を上から埋めてから右の列へ
    pub drives: (f32, f32, f32, f32),
    pub drive_cols: usize,
    pub drive_rows: usize,
    /// 時計・計器・ドライブがすべて 1 段に並んでいるか (区切り線の引き方が変わる)
    pub single_row: bool,
    pub height: f32,
}

/// 幅 `width` に時計・計器・ドライブ `drives` 個を並べる。なるべく 1 段に収め、
/// 収まらない幅ではドライブ、さらに計器を下の段へ回す (横にはみ出さない)。
pub fn dashboard(width: f32, drives: usize) -> Dash {
    let inner = (width - DASH_PAD_X * 2.0).max(1.0);
    let x0 = DASH_PAD_X;
    let mut y = DASH_TOP;

    // 1 段に収める時のドライブの列数・行数 (1 段の高さに収まる行数で縦に積む)
    let max_rows = (DASH_ROW_H / DASH_DRIVE_ROW_MIN) as usize;
    let stack_cols = drives.div_ceil(max_rows);
    let stack_rows = if drives > 0 {
        drives.div_ceil(stack_cols)
    } else {
        0
    };
    let drives_min = if drives > 0 {
        DASH_GAP + stack_cols as f32 * DASH_DRIVE_MIN_W
    } else {
        0.0
    };
    let single_row = inner >= DASH_CLOCK_W + DASH_GAP + DASH_METER_MIN_W + drives_min;

    if single_row {
        let drives_w = if drives > 0 {
            (inner * 0.32)
                .clamp(
                    stack_cols as f32 * DASH_DRIVE_MIN_W,
                    stack_cols as f32 * DASH_DRIVE_MAX_W,
                )
                .min(inner - DASH_CLOCK_W - DASH_GAP * 2.0 - DASH_METER_MIN_W)
        } else {
            0.0
        };
        let meters_w =
            inner - DASH_CLOCK_W - DASH_GAP - if drives > 0 { DASH_GAP + drives_w } else { 0.0 };
        let meters_x = x0 + DASH_CLOCK_W + DASH_GAP;
        return Dash {
            clock: (x0, y, DASH_CLOCK_W),
            meters: (meters_x, y, meters_w),
            drives: (meters_x + meters_w + DASH_GAP, y, drives_w, DASH_ROW_H),
            drive_cols: stack_cols,
            drive_rows: stack_rows,
            single_row,
            height: y + DASH_ROW_H + DASH_BOTTOM,
        };
    }

    // 狭い時: 時計と計器が並べばその段、並ばなければ計器を次の段へ
    let clock = (x0, y, DASH_CLOCK_W.min(inner));
    let meters = if inner >= DASH_CLOCK_W + DASH_GAP + DASH_METER_MIN_W {
        (
            x0 + DASH_CLOCK_W + DASH_GAP,
            y,
            inner - DASH_CLOCK_W - DASH_GAP,
        )
    } else {
        y += DASH_ROW_H;
        (x0, y, inner)
    };
    y += DASH_ROW_H;
    // ドライブは下の段に横へ並べ、各列を上から埋める
    let (cols, rows) = if drives > 0 {
        let cols = ((inner / DASH_DRIVE_GRID_W) as usize).clamp(1, drives);
        let rows = drives.div_ceil(cols);
        (drives.div_ceil(rows), rows)
    } else {
        (0, 0)
    };
    let drives_h = rows as f32 * DASH_DRIVE_ROW_MAX;
    let drives_y = y + if drives > 0 { 8.0 } else { 0.0 };
    Dash {
        clock,
        meters,
        drives: (x0, drives_y, inner, drives_h),
        drive_cols: cols,
        drive_rows: rows,
        single_row,
        height: drives_y + drives_h + DASH_BOTTOM,
    }
}

/// ドライブの 1 行の高さ (行数が少なければ広めに、最大 16)。
pub fn dash_drive_row_h(d: &Dash) -> f32 {
    if d.drive_rows == 0 {
        return 0.0;
    }
    (d.drives.3 / d.drive_rows as f32).clamp(DASH_DRIVE_ROW_MIN, DASH_DRIVE_ROW_MAX)
}

/// Hi-Fi スキンの情報エリア: 表示窓 (時計・CPU・GPU・ドライブ) を同じ大きさで横に並べる。
/// 1 つの窓の幅が足りなければ 2 列 (さらに狭ければ 1 列) にして段を増やす。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HiFiDash {
    pub cols: usize,
    pub rows: usize,
    pub win_w: f32,
    pub win_h: f32,
    pub height: f32,
}

const HIFI_PAD_X: f32 = 12.0;
const HIFI_GAP: f32 = 10.0;
const HIFI_TOP: f32 = 6.0;
const HIFI_BOTTOM: f32 = 12.0;
const HIFI_WIN_H: f32 = 70.0;
const HIFI_WIN_MIN_W: f32 = 108.0;

pub fn hifi_dashboard(width: f32, windows: usize) -> HiFiDash {
    let windows = windows.max(1);
    let inner = (width - HIFI_PAD_X * 2.0).max(1.0);
    let fit = |cols: usize| (inner - HIFI_GAP * (cols - 1) as f32) / cols as f32;
    let cols = (1..=windows)
        .rev()
        .find(|&c| fit(c) >= HIFI_WIN_MIN_W)
        .unwrap_or(1);
    let rows = windows.div_ceil(cols);
    HiFiDash {
        cols,
        rows,
        win_w: fit(cols),
        win_h: HIFI_WIN_H,
        height: HIFI_TOP + rows as f32 * HIFI_WIN_H + (rows - 1) as f32 * HIFI_GAP + HIFI_BOTTOM,
    }
}

impl HiFiDash {
    /// `i` 番目の表示窓の左上 (情報エリアの左上から。左上から行ごとに並べる)。
    pub fn window_origin(&self, i: usize) -> (f32, f32) {
        let (c, r) = (i % self.cols, i / self.cols);
        (
            HIFI_PAD_X + c as f32 * (self.win_w + HIFI_GAP),
            HIFI_TOP + r as f32 * (self.win_h + HIFI_GAP),
        )
    }
}

/// 上部表示用の文字列 `幅×高さ N列`。
pub fn status_text(width: f64, height: f64, columns: usize) -> String {
    format!("{}×{} {}列", width.round(), height.round(), columns)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_count_follows_width() {
        assert_eq!(column_count(280.0, 280.0, 10), 1);
        assert_eq!(column_count(560.0, 280.0, 10), 2);
        assert_eq!(column_count(419.0, 280.0, 10), 1);
        assert_eq!(column_count(421.0, 280.0, 10), 2);
        assert_eq!(column_count(200.0, 280.0, 10), 1);
        assert_eq!(column_count(2000.0, 280.0, 3), 3);
        assert_eq!(column_count(2000.0, 280.0, 0), 7);
        assert_eq!(column_count(f64::NAN, 280.0, 5), 1);
    }

    #[test]
    fn stable_around_snapped_width() {
        for w in [559.4, 560.6, 559.999999] {
            assert_eq!(column_count(w, 280.0, 10), 2);
        }
    }

    #[test]
    fn sizes_and_cells() {
        assert_eq!(column_sizes(5, 3), vec![2, 2, 1]);
        assert_eq!(column_sizes(2, 3), vec![1, 1, 0]);
        assert_eq!(cells(5, 3), vec![(0, 0), (0, 1), (1, 0), (1, 1), (2, 0)]);
    }

    #[test]
    fn rows_and_pages() {
        // 横長: 行の間隔 40、最後の行はボタンの高さ 36 だけ要る
        assert_eq!(rows_fit(36.0, 40.0, 36.0), 1);
        assert_eq!(rows_fit(75.9, 40.0, 36.0), 1);
        assert_eq!(rows_fit(76.0, 40.0, 36.0), 2);
        assert_eq!(rows_fit(10.0, 40.0, 36.0), 1);
        assert_eq!(rows_fit(f32::NAN, 40.0, 36.0), 1);

        // 3 列 × 4 行 = 12 件まで 1 ページ。超えたらページ切替の分を引いて 3 行 × 3 列 = 9 件ずつ
        assert_eq!(paginate(12, 3, 156.0, 134.0, 40.0, 36.0), (12, 1));
        assert_eq!(paginate(13, 3, 156.0, 134.0, 40.0, 36.0), (9, 2));
        assert_eq!(paginate(19, 3, 156.0, 134.0, 40.0, 36.0), (9, 3));
        assert_eq!(paginate(0, 3, 156.0, 134.0, 40.0, 36.0), (12, 1));
    }

    #[test]
    fn strip_fills_columns_then_scrolls_by_remainder() {
        // 1 ページに収まる時は従来どおり各列を均等に
        assert_eq!(strip_cells(5, 3, 4, false), cells(5, 3));
        // 31 件・4 行・表示 6 列: 列を上から埋め、7 列目に 4 件、8 列目に 3 件
        let c = strip_cells(31, 6, 4, true);
        assert_eq!(c[0..5], [(0, 0), (0, 1), (0, 2), (0, 3), (1, 0)]);
        assert_eq!(
            c[24..],
            [(6, 0), (6, 1), (6, 2), (6, 3), (7, 0), (7, 1), (7, 2)]
        );
        let total = total_columns(31, 4);
        assert_eq!(total, 8);
        // 2 ページ目は 6 列ではなく、残りの 2 列分だけ右へ
        assert_eq!(page_offset(0, 6, total), 0);
        assert_eq!(page_offset(1, 6, total), 2);
        // 3 ページ以上でも、途中は表示列数ずつ、最後だけ残りの分
        assert_eq!(page_offset(1, 6, 15), 6);
        assert_eq!(page_offset(2, 6, 15), 9);
        assert_eq!(page_of_column(7, 6, 2), 1);
        assert_eq!(page_of_column(3, 6, 2), 0);
        assert_eq!(page_of_column(99, 6, 2), 1);
    }

    #[test]
    fn tile_parts_fit_inside() {
        for size in [58.0, 70.0, 88.0, 120.0, 232.0] {
            let t = tile_parts(size, size);
            let (ix, iy, is) = t.icon;
            let (lx, ly, lw, lh) = t.label;
            // アイコンは中央、名前の上に重ならず、どちらもボタン内に収まる
            assert!((ix + is / 2.0 - size / 2.0).abs() <= 0.5, "{size}");
            assert!(iy >= 0.0 && iy + is <= ly, "{size}");
            assert!(lx >= 0.0 && lx + lw <= size && ly + lh <= size, "{size}");
            assert!((TILE_ICON_MIN..=TILE_ICON_MAX).contains(&is), "{size}");
            assert!((10.0..=13.0).contains(&t.font_size));
            assert_eq!(lh, t.line_height * 2.0);
        }
        // 大きいボタンほどアイコンと文字が大きい (上限まで)
        assert!(tile_parts(70.0, 70.0).icon.2 < tile_parts(120.0, 120.0).icon.2);
        assert!(tile_parts(70.0, 70.0).font_size < tile_parts(120.0, 120.0).font_size);
        assert_eq!(tile_parts(232.0, 232.0).icon.2, TILE_ICON_MAX);
    }

    #[test]
    fn dashboard_fits_one_row() {
        // 468px: 時計・計器・ドライブ 5 台 (縦に 1 列) が 1 段に並ぶ
        let d = dashboard(468.0, 5);
        assert!(d.single_row);
        assert_eq!((d.drive_cols, d.drive_rows), (1, 5));
        assert_eq!(d.height, 4.0 + 56.0 + 10.0);
        assert_eq!(d.clock.2, DASH_CLOCK_W);
        // 横にはみ出さない
        assert!(d.drives.0 + d.drives.2 <= 468.0 - DASH_PAD_X + 0.01);
        assert!(d.meters.2 >= 130.0);
        // 6 台以上は列を増やす (行数は均等に)
        let d = dashboard(700.0, 7);
        assert!(d.single_row);
        assert_eq!((d.drive_cols, d.drive_rows), (2, 4));
        // ドライブなし
        let d = dashboard(300.0, 0);
        assert!(d.single_row);
        assert_eq!(d.drives.2, 0.0);
        // 幅が変わらなければ同じ配置 (ボタンの大きさに依存しない)
        assert_eq!(dashboard(700.0, 3), dashboard(700.0, 3));
    }

    #[test]
    fn dashboard_wraps_when_narrow() {
        // 時計と計器は並ぶが、ドライブは下の段へ
        let d = dashboard(320.0, 3);
        assert!(!d.single_row);
        assert_eq!(d.meters.1, d.clock.1);
        assert_eq!((d.drive_cols, d.drive_rows), (2, 2));
        assert!(d.height > 4.0 + 56.0 + 10.0);
        // さらに狭いと計器も下の段へ
        let d = dashboard(234.0, 2);
        assert!(d.meters.1 > d.clock.1);
        assert!(d.drives.0 + d.drives.2 <= 234.0);
    }

    #[test]
    fn hifi_dashboard_rows() {
        // 4 つの窓が 1 段に並ぶ幅
        let d = hifi_dashboard(568.0, 4);
        assert_eq!((d.cols, d.rows), (4, 1));
        assert_eq!(d.height, 6.0 + 70.0 + 12.0);
        // 狭いと 2 列 × 2 段、さらに狭いと 1 列
        let d = hifi_dashboard(300.0, 4);
        assert_eq!((d.cols, d.rows), (2, 2));
        assert_eq!(hifi_dashboard(120.0, 3).cols, 1);
        assert!(hifi_dashboard(568.0, 3).win_w > hifi_dashboard(568.0, 4).win_w);
    }

    #[test]
    fn width_changes() {
        assert_eq!(snapped_width(3, 280.0), 840.0);
        assert_eq!(
            width_for_column_width_change(840.0, 280.0, 400.0, 10),
            1200.0
        );
        assert_eq!(status_text(560.2, 599.6, 2), "560×600 2列");
    }
}
