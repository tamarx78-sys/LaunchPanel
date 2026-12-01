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
/// 時計・CPU・GPU の 1 段の高さ
pub const DASH_METER_H: f32 = 62.0;
/// ドライブの 1 行の高さ
pub const DASH_DRIVE_H: f32 = 18.0;
const DASH_TOP: f32 = 2.0;
const DASH_GAP: f32 = 8.0;
const DASH_BOTTOM: f32 = 12.0;
/// 時計・計器 1 つの最小幅と、ドライブ 1 つの最小幅
const DASH_BLOCK_MIN_W: f32 = 132.0;
const DASH_DRIVE_MIN_W: f32 = 124.0;

/// 情報エリアの配置。幅と項目数だけで決まり、ボタンの大きさには依存しない。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dash {
    /// 時計と計器 (CPU・GPU) を並べる列数・段数
    pub block_cols: usize,
    pub block_rows: usize,
    /// ドライブを並べる列数・行数
    pub drive_cols: usize,
    pub drive_rows: usize,
    /// 時計・計器の段の上端と、ドライブの行の上端 (情報エリアの上端から)
    pub blocks_y: f32,
    pub drives_y: f32,
    pub height: f32,
}

/// 幅 `width` に、時計 + 計器 `meters` 個とドライブ `drives` 個を並べる。
/// 狭い時は段を増やす (横にはみ出さない)。
pub fn dashboard(width: f32, meters: usize, drives: usize) -> Dash {
    let inner = (width - DASH_PAD_X * 2.0).max(1.0);
    let blocks = 1 + meters;
    let block_cols = ((inner / DASH_BLOCK_MIN_W) as usize).clamp(1, blocks);
    let block_rows = blocks.div_ceil(block_cols);
    let drive_cols = ((inner / DASH_DRIVE_MIN_W) as usize).clamp(1, drives.max(1));
    let drive_rows = drives.div_ceil(drive_cols);
    let blocks_y = DASH_TOP;
    let drives_y = blocks_y + block_rows as f32 * DASH_METER_H + DASH_GAP;
    let height = if drives > 0 {
        drives_y + drive_rows as f32 * DASH_DRIVE_H + DASH_BOTTOM
    } else {
        blocks_y + block_rows as f32 * DASH_METER_H + DASH_BOTTOM
    };
    Dash {
        block_cols,
        block_rows,
        drive_cols,
        drive_rows,
        blocks_y,
        drives_y,
        height,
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
    fn dashboard_wraps_when_narrow() {
        // 十分な幅: 時計・CPU・GPU が 1 段、ドライブ 5 個は 3 列 × 2 行
        let d = dashboard(468.0, 2, 5);
        assert_eq!((d.block_cols, d.block_rows), (3, 1));
        assert_eq!((d.drive_cols, d.drive_rows), (3, 2));
        assert_eq!(d.height, 2.0 + 62.0 + 8.0 + 36.0 + 12.0);
        // 狭い: 段を増やす
        let d = dashboard(234.0, 2, 2);
        assert_eq!((d.block_cols, d.block_rows), (1, 3));
        assert_eq!((d.drive_cols, d.drive_rows), (1, 2));
        // GPU なし・ドライブなし
        let d = dashboard(468.0, 1, 0);
        assert_eq!((d.block_cols, d.block_rows, d.drive_rows), (2, 1, 0));
        assert_eq!(d.height, 2.0 + 62.0 + 12.0);
        // 幅が変わらなければ高さも変わらない (ボタンの大きさに依存しない)
        assert_eq!(dashboard(700.0, 2, 3), dashboard(700.0, 2, 3));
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
