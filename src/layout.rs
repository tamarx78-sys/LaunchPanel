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

/// 配列上の位置から (ページ, 列, 行) を求める。各ページの中は [`cells`] と同じく
/// 左列の上から下へ、次に右の列へ並べる。最後のページも列数は変えない (ボタンの大きさを保つ)。
pub fn page_cells(
    item_count: usize,
    per_page: usize,
    columns: usize,
) -> Vec<(usize, usize, usize)> {
    let per_page = per_page.max(1);
    (0..item_count.div_ceil(per_page))
        .flat_map(|p| {
            let n = per_page.min(item_count - p * per_page);
            cells(n, columns).into_iter().map(move |(c, r)| (p, c, r))
        })
        .collect()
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
    fn page_cells_keep_columns() {
        // 1 ページ 4 件 (2 列 × 2 行)、5 件目は次のページの左上
        assert_eq!(
            page_cells(5, 4, 2),
            vec![(0, 0, 0), (0, 0, 1), (0, 1, 0), (0, 1, 1), (1, 0, 0)]
        );
        // 最後のページの件数が少なくても列数は同じで、各ページ内は縦方向に並べる
        assert_eq!(page_cells(7, 4, 2)[4..], [(1, 0, 0), (1, 0, 1), (1, 1, 0)]);
        assert!(page_cells(0, 4, 2).is_empty());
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
    fn width_changes() {
        assert_eq!(snapped_width(3, 280.0), 840.0);
        assert_eq!(
            width_for_column_width_change(840.0, 280.0, 400.0, 10),
            1200.0
        );
        assert_eq!(status_text(560.2, 599.6, 2), "560×600 2列");
    }
}
