//! Hi-Fi (アルミ) スキンの描画。
//!
//! - 地: 横方向のヘアラインのアルミ。ウィンドウの大きさごとに 1 回だけ計算してビットマップにする
//! - キー (アイテムボタン): 同梱のアクリルの縁の画像 (通常・ホバー用の 2 枚) を 9 分割で拡大縮小する。
//!   画像は表示する大きさに近づけて縮めてから使う (Direct2D の線形補間で大きく縮めると細い縁がちらつく)
//! - 情報エリア: 時計 (黒地にニキシー管風)・CPU・GPU (青い計器)・ドライブ (青い LED バー) の表示窓を横に並べる
//! - 光のにじみはぼかしを使わず、位置や太さを少しずつ変えた薄い重ね描きで表す

use std::cell::RefCell;
use std::f32::consts::PI;

use windows::Win32::Foundation::SYSTEMTIME;

use crate::history::{HISTORY, History};
use crate::layout::HiFiDash;
use crate::monitor::{Drive, Stats};
use crate::platform::icon::Pixels;
use crate::render::{Color, Gfx, Rect, TextFx, TextStyle};

static KEY_PNG: &[u8] = include_bytes!("../assets/hifi/key.png");
static KEY_HOVER_PNG: &[u8] = include_bytes!("../assets/hifi/key_hover.png");
/// キーの画像で、角と縁を含む部分の大きさ (画像の画素)。ここは 9 分割で伸ばさない
const KEY_CORNER_SRC: f32 = 70.0;
/// 地のアルミの明るさ (0..1)
const BASE: f32 = 0.48;
/// ヘアラインの強さ (行ごとのばらつき・長い筋・細かい筋に掛ける)
const HAIRLINE: f32 = 0.5;

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color::rgba(r, g, b, a)
}

const NIXIE: Color = rgba(255, 110, 30, 255);
const NIXIE_CORE: Color = rgba(255, 220, 160, 255);
const NIXIE_GHOST: Color = rgba(120, 50, 18, 70);
const METER_TEXT: Color = rgba(228, 238, 255, 255);
const LABEL_TEXT: Color = rgba(250, 232, 205, 255);
/// ポインターを重ねたキーの光が、枠の線から内側・外側へ広がる幅 (DIP)
const GLOW_SPREAD: f32 = 10.0;
/// ポインターを重ねたキーの縁の光 (にじみと芯)
const GLOW: Color = rgba(140, 205, 255, 255);
const GLOW_CORE: Color = rgba(215, 240, 255, 255);
const LED_ON: Color = rgba(110, 150, 255, 255);
const LED_OFF: Color = rgba(40, 52, 110, 200);
const WEEKDAYS: [&str; 7] = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];

// ───────────── 計算で作る画素 (純粋な処理) ─────────────

/// 再現できる擬似乱数 (xorshift)。
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    /// 平均 0・標準偏差 1 の正規分布 (ボックス＝ミュラー法)。
    fn normal(&mut self) -> f32 {
        let u = self.next().max(1e-7);
        let v = self.next();
        (-2.0 * u.ln()).sqrt() * (2.0 * PI * v).cos()
    }
}

/// 横方向のヘアラインのアルミ (乗算済み BGRA、不透明)。`scale` は 1 DIP あたりの画素数。
/// 行ごとのばらつき・横に長く伸びた筋・細かい筋を重ね、横長の柔らかい光の帯を足す。
pub fn brushed(width: usize, height: usize, scale: f32) -> Pixels {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut data = vec![0u8; width * height * 4];
    let streak_px = (12.0 * scale).max(4.0);
    let fine_px = (2.0 * scale).max(1.0);
    let streak_n = (width as f32 / streak_px) as usize + 2;
    let fine_n = (width as f32 / fine_px) as usize + 2;
    // 横方向の明暗 (中央がわずかに明るい) は列ごとに先に求める
    let column: Vec<f32> = (0..width)
        .map(|x| 0.035 * (x as f32 / width.max(1) as f32 * PI).sin() - 0.02)
        .collect();
    let mut streak = vec![0f32; streak_n];
    let mut fine = vec![0f32; fine_n];
    for y in 0..height {
        let fy = y as f32 / height.max(1) as f32;
        let row = HAIRLINE * 0.03 * rng.normal() + 0.10 * (-((fy - 0.30) / 0.22).powi(2)).exp()
            - 0.06 * fy;
        streak.iter_mut().for_each(|v| *v = rng.normal());
        fine.iter_mut().for_each(|v| *v = rng.normal());
        let line = &mut data[y * width * 4..(y + 1) * width * 4];
        for (x, px) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let lerp = |vals: &[f32], step: f32| {
                let p = x as f32 / step;
                let i = p as usize;
                let t = p - i as f32;
                vals[i] + (vals[i + 1] - vals[i]) * t
            };
            let v = BASE
                + row
                + HAIRLINE * 0.02 * lerp(&streak, streak_px)
                + HAIRLINE * 0.012 * lerp(&fine, fine_px)
                + column[x];
            let to = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
            px[0] = to(v * 1.02);
            px[1] = to(v * 0.995);
            px[2] = to(v * 0.985);
            px[3] = 255;
        }
    }
    Pixels {
        width: width as i32,
        height: height as i32,
        data,
    }
}

/// 画素を面積平均で縮める (乗算済みのまま平均してよい)。拡大はしない。
pub fn downscale(p: &Pixels, width: usize, height: usize) -> Pixels {
    let (sw, sh) = (p.width as usize, p.height as usize);
    let (width, height) = (width.clamp(1, sw), height.clamp(1, sh));
    let mut data = vec![0u8; width * height * 4];
    for y in 0..height {
        let (y0, y1) = (
            y * sh / height,
            ((y + 1) * sh / height).max(y * sh / height + 1),
        );
        for x in 0..width {
            let (x0, x1) = (
                x * sw / width,
                ((x + 1) * sw / width).max(x * sw / width + 1),
            );
            let mut sum = [0u32; 4];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let i = (sy * sw + sx) * 4;
                    for (acc, v) in sum.iter_mut().zip(&p.data[i..i + 4]) {
                        *acc += *v as u32;
                    }
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            let o = (y * width + x) * 4;
            for (out, acc) in data[o..o + 4].iter_mut().zip(sum) {
                *out = ((acc + n / 2) / n) as u8;
            }
        }
    }
    Pixels {
        width: width as i32,
        height: height as i32,
        data,
    }
}

// ───────────── 地と上下の帯 ─────────────

/// 地のアルミを `full` (ウィンドウ全体) に描く。大きさが変わった時だけ作り直す。
pub fn backdrop(gfx: &Gfx, full: Rect) {
    let s = gfx.scale();
    let (w, h) = (
        (full.w * s).round().max(1.0) as usize,
        (full.h * s).round().max(1.0) as usize,
    );
    let key = 0x4831_0000_0000_0000 | (w as u64) << 24 | h as u64;
    match gfx.generated(key, || Some(brushed(w, h, s))) {
        Some(b) => gfx.bitmap(&b, full, 1.0),
        None => gfx.fill_rect(full, crate::skin::palette().solid),
    }
}

/// 上下の帯 (少し暗いアルミ)、彫り込みの区切り線、下部の四隅のビス。
/// `top_h` は上部の帯と情報エリアの高さ、`footer_y` は下部の帯の上端。
pub fn chrome(gfx: &Gfx, width: f32, height: f32, top_h: f32, footer_y: f32) {
    let shade = rgba(0, 0, 0, 24);
    gfx.fill_rect(Rect::new(0.0, 0.0, width, top_h), shade);
    gfx.fill_rect(Rect::new(0.0, footer_y, width, height - footer_y), shade);
    for y in [top_h, footer_y] {
        groove(gfx, 0.0, width, y);
    }
    if height - footer_y >= 28.0 {
        for (x, y) in [
            (10.0, footer_y + 10.0),
            (width - 10.0, footer_y + 10.0),
            (10.0, height - 10.0),
            (width - 10.0, height - 10.0),
        ] {
            screw(gfx, x, y);
        }
    }
}

/// 彫り込んだ横線 (暗い線と、その下の明るい線)。
fn groove(gfx: &Gfx, x1: f32, x2: f32, y: f32) {
    gfx.fill_rect(Rect::new(x1, y, x2 - x1, 1.0), rgba(30, 32, 36, 160));
    gfx.fill_rect(
        Rect::new(x1, y + 1.0, x2 - x1, 1.0),
        rgba(255, 255, 255, 60),
    );
}

/// 皿ビス (金属の円と、斜めのすり割り)。
fn screw(gfx: &Gfx, cx: f32, cy: f32) {
    gfx.fill_circle(cx, cy, 5.0, rgba(60, 62, 66, 255));
    let r = Rect::new(cx - 4.0, cy - 4.0, 8.0, 8.0);
    gfx.fill_round_vgrad(r, 4.0, rgba(225, 227, 230, 255), rgba(140, 142, 147, 255));
    gfx.rotate(-45.0, cx, cy);
    gfx.fill_rect(
        Rect::new(cx - 3.5, cy - 0.6, 7.0, 1.2),
        rgba(60, 62, 66, 255),
    );
    gfx.reset_transform();
}

/// 上部の帯の状態表示 (刻印風の明るい文字)。
pub fn status_text(gfx: &Gfx, r: Rect, text: &str) {
    gfx.text(
        text,
        Rect::new(r.x, r.y + 1.0, r.w, r.h),
        rgba(0, 0, 0, 150),
        TextStyle::Small,
    );
    gfx.text(text, r, rgba(222, 225, 232, 255), TextStyle::Small);
}

/// 金属の丸ボタン (設定・ピン留め)。記号は呼び出し側が暗い色で描く。
pub fn round_button(gfx: &Gfx, r: Rect, hovered: bool) {
    let d = r.w.min(r.h);
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let outer = Rect::new(cx - d / 2.0, cy - d / 2.0, d, d);
    gfx.fill_circle(cx, cy + 1.5, d / 2.0, rgba(0, 0, 0, 70));
    gfx.fill_round_vgrad(
        outer,
        d / 2.0,
        rgba(242, 244, 247, 255),
        rgba(140, 142, 147, 255),
    );
    let inner = outer.inset(d * 0.12, d * 0.12);
    let (top, bottom) = if hovered {
        (rgba(205, 225, 245, 255), rgba(245, 250, 255, 255))
    } else {
        (rgba(170, 172, 177, 255), rgba(232, 234, 237, 255))
    };
    gfx.fill_round_vgrad(inner, inner.w / 2.0, top, bottom);
}

/// 丸ボタンの記号の色。
pub const GLYPH: Color = rgba(52, 54, 60, 255);

/// ページ切替の帯の、矢印と点を囲むくぼみ。
pub fn pager_well(gfx: &Gfx, r: Rect) {
    gfx.fill_round(r, r.h / 2.0, rgba(40, 42, 48, 230));
    gfx.stroke_round(r, r.h / 2.0, rgba(255, 255, 255, 110), 1.0);
}

// ───────────── キー (アイテムボタン) ─────────────

thread_local! {
    /// 読み込んだキーの画像 (通常・ホバー)。読めなければ None
    static KEY_SOURCES: RefCell<Option<[Option<Pixels>; 2]>> = const { RefCell::new(None) };
}

/// アクリルのキーを `r` に描く (9 分割)。グループの色は中を薄く染めて示す。
pub fn key(gfx: &Gfx, r: Rect, hovered: bool, group: Option<Color>, opacity: f32) {
    let corner = (r.w.min(r.h) * 0.17).clamp(6.0, 40.0);
    if let Some(c) = group {
        gfx.fill_round(
            r.inset(3.0, 3.0),
            corner * 0.8,
            c.with_alpha(0.22 * opacity),
        );
    }
    if hovered {
        glow(gfx, r, corner, opacity);
    }
    let index = hovered as usize;
    let bitmap = KEY_SOURCES.with(|cell| {
        let mut cell = cell.borrow_mut();
        let sources = cell
            .get_or_insert_with(|| [gfx.decode_image(KEY_PNG), gfx.decode_image(KEY_HOVER_PNG)]);
        let src = sources[index].as_ref()?;
        // 角の部分が表示する画素数にほぼ一致する大きさへ縮めて使う
        let f = (corner * gfx.scale() / KEY_CORNER_SRC).min(1.0);
        let (w, h) = (
            (src.width as f32 * f).round().max(8.0) as usize,
            (src.height as f32 * f).round().max(8.0) as usize,
        );
        let k = 0x4B45_5900_0000_0000 | (index as u64) << 40 | (w as u64) << 20 | h as u64;
        gfx.generated(k, || Some(downscale(src, w, h)))
            .map(|b| (b, f, w as f32, h as f32))
    });
    let Some((bitmap, f, bw, bh)) = bitmap else {
        // 画像が使えない時は線で縁だけ描く
        gfx.stroke_round(r, corner, rgba(255, 255, 255, 170), 1.5);
        return;
    };
    // ビットマップは 96 DPI で作るので、画素の数がそのまま大きさ (bw, bh)
    let c = KEY_CORNER_SRC * f;
    let xs = [0.0, c, bw - c, bw];
    let ys = [0.0, c, bh - c, bh];
    let xd = [r.x, r.x + corner, r.x + r.w - corner, r.x + r.w];
    let yd = [r.y, r.y + corner, r.y + r.h - corner, r.y + r.h];
    for i in 0..3 {
        for j in 0..3 {
            let dest = Rect::new(xd[i], yd[j], xd[i + 1] - xd[i], yd[j + 1] - yd[j]);
            if dest.w <= 0.0 || dest.h <= 0.0 {
                continue;
            }
            gfx.bitmap_part_alpha(
                &bitmap,
                dest,
                (xs[i], ys[j], xs[i + 1] - xs[i], ys[j + 1] - ys[j]),
                opacity,
            );
        }
    }
    if hovered {
        // 縁そのものも明るく光らせる
        gfx.stroke_round(r, corner, GLOW_CORE.with_alpha(0.9 * opacity), 1.5);
    }
}

/// ポインターを重ねたキーの光: 枠の線から内側と外側へ、それぞれ [`GLOW_SPREAD`] DIP まで
/// 1 DIP ごとの帯を重ね、離れるほど薄くする (素材の光る縁は小さく縮めると細くなるので補う)。
fn glow(gfx: &Gfx, r: Rect, corner: f32, opacity: f32) {
    let steps = GLOW_SPREAD as usize;
    for k in 0..steps {
        // 離れるほど一定の割合で薄く (2 乗で落とすと端まで届いて見えない)
        let fade = 1.0 - k as f32 / GLOW_SPREAD;
        let d = k as f32;
        // 外側の帯 (枠から d..d+1 外)
        gfx.stroke_round(
            r.inset(-(d + 1.0), -(d + 1.0)),
            corner + d + 1.0,
            GLOW.with_alpha(0.30 * fade * opacity),
            1.0,
        );
        // 内側の帯 (枠から d..d+1 内)
        let inner = r.inset(d, d);
        if inner.w > 2.0 && inner.h > 2.0 {
            gfx.stroke_round(
                inner,
                (corner - d).max(1.0),
                GLOW.with_alpha(0.22 * fade * opacity),
                1.0,
            );
        }
    }
}

/// キーの名前の色 (暖かい白)。読みやすいよう、呼び出し側で 1 段下に影を描く。
pub fn label_color(opacity: f32) -> Color {
    LABEL_TEXT.with_alpha(opacity)
}

// ───────────── 情報エリア ─────────────

/// 表示窓の種類。
#[derive(Clone, Copy)]
enum Display<'a> {
    Clock,
    Meter(&'a str, &'a History),
    Drives,
}

/// 情報エリア: 時計・CPU・GPU (取れれば)・ドライブ (あれば) の表示窓を並べる。
pub fn dashboard(gfx: &Gfx, area: Rect, dash: &HiFiDash, stats: &Stats, now: &SYSTEMTIME) {
    let mut windows = vec![Display::Clock, Display::Meter("CPU", &stats.cpu)];
    if let Some(g) = &stats.gpu {
        windows.push(Display::Meter("GPU", g));
    }
    if stats.drive_slots > 0 {
        windows.push(Display::Drives);
    }
    for (i, kind) in windows.iter().enumerate() {
        let (ox, oy) = dash.window_origin(i);
        let r = Rect::new(area.x + ox, area.y + oy, dash.win_w, dash.win_h);
        match kind {
            Display::Clock => {
                window(gfx, r, rgba(16, 13, 12, 255), rgba(4, 4, 6, 255));
                clock(gfx, r, now);
            }
            Display::Meter(name, h) => {
                window(gfx, r, rgba(48, 88, 200, 255), rgba(18, 34, 110, 255));
                meter(gfx, r, name, h);
            }
            Display::Drives => {
                window(gfx, r, rgba(14, 18, 44, 255), rgba(6, 8, 22, 255));
                drives(gfx, r, &stats.drives);
            }
        }
    }
}

/// はめ込んだガラスの表示窓 (外側の暗い縁・下側の明るい縁・中のグラデーション・上半分の映り込み)。
fn window(gfx: &Gfx, r: Rect, top: Color, bottom: Color) {
    gfx.fill_round(r.inset(-2.0, -2.0), 7.0, rgba(30, 32, 36, 255));
    gfx.stroke_round(
        Rect::new(r.x - 2.0, r.y - 1.0, r.w + 4.0, r.h + 3.0),
        7.0,
        rgba(255, 255, 255, 90),
        1.0,
    );
    gfx.fill_round_vgrad(r, 5.0, top, bottom);
    gfx.fill_round_vgrad(
        Rect::new(r.x + 2.0, r.y + 2.0, r.w - 4.0, r.h * 0.45),
        4.0,
        rgba(255, 255, 255, 24),
        rgba(255, 255, 255, 0),
    );
}

/// 光る文字: 周りに薄く 2 重のにじみを重ねてから芯を描く。
fn glowing(gfx: &Gfx, s: &str, r: Rect, glow: Color, core: Color, style: TextStyle, size: f32) {
    for (radius, alpha) in [(2.6, 0.07), (1.4, 0.16)] {
        for k in 0..8 {
            let a = k as f32 * PI / 4.0;
            let (dx, dy) = (radius * a.cos(), radius * a.sin());
            gfx.text_size(
                s,
                Rect::new(r.x + dx, r.y + dy, r.w, r.h),
                glow.with_alpha(alpha),
                style,
                size,
            );
        }
    }
    gfx.text_size(s, r, core, style, size);
}

/// ニキシー管風の時計。数字は 1 桁ずつ同じ幅の枠 (管) に置き、各管に消えた「8」を薄く見せる。
fn clock(gfx: &Gfx, r: Rect, t: &SYSTEMTIME) {
    // 管の奥の網目
    mesh(gfx, r.inset(2.0, 2.0));

    // 大きさ: 時・分 4 桁 + コロン + 秒 2 桁 (半分の大きさ) が収まるように
    let units = 4.0 * 0.62 + 0.30 + 2.0 * 0.62 * 0.5 + 0.06;
    let size = (r.h * 0.62).min((r.w - 16.0) / units).max(10.0);
    let small = size * 0.5;
    let line_h = size * 1.2;
    let bottom = r.y + 6.0 + line_h;
    let mut x = r.x + (r.w - units * size) / 2.0;
    let hm = format!("{:02}:{:02}", t.wHour, t.wMinute);
    let sec = format!("{:02}", t.wSecond);
    let mut cells: Vec<(Rect, char, f32)> = Vec::new();
    for ch in hm.chars() {
        let w = if ch == ':' { size * 0.30 } else { size * 0.62 };
        cells.push((Rect::new(x, bottom - line_h, w, line_h), ch, size));
        x += w;
    }
    x += size * 0.06;
    for ch in sec.chars() {
        let w = small * 0.62;
        cells.push((Rect::new(x, bottom - line_h, w, line_h), ch, small));
        x += w;
    }
    for (cell, ch, sz) in &cells {
        if *ch != ':' {
            gfx.text_size("8", *cell, NIXIE_GHOST, TextStyle::Clock, *sz);
        }
    }
    for (cell, ch, sz) in &cells {
        glowing(
            gfx,
            &ch.to_string(),
            *cell,
            NIXIE,
            NIXIE_CORE,
            TextStyle::Clock,
            *sz,
        );
    }
    let date = format!(
        "{}  {:02}.{:02}",
        WEEKDAYS[(t.wDayOfWeek as usize).min(6)],
        t.wMonth,
        t.wDay
    );
    gfx.text_fx(
        &date,
        Rect::new(r.x + 10.0, r.y + r.h - 18.0, r.w - 20.0, 14.0),
        rgba(90, 130, 255, 230),
        TextStyle::Engrave,
        TextFx {
            tabular: true,
            tracking: 1.2,
        },
    );
}

/// ニキシー管の奥の細かい網目 (斜めの格子)。
fn mesh(gfx: &Gfx, r: Rect) {
    gfx.push_clip(r);
    let color = rgba(120, 60, 30, 22);
    let mut x = r.x - r.h;
    while x < r.x + r.w {
        for dir in [1.0f32, -1.0] {
            gfx.rotate(45.0 * dir, x, r.y);
            gfx.fill_rect(Rect::new(x, r.y, r.h * 1.5, 0.6), color);
            gfx.reset_transform();
        }
        x += 4.0;
    }
    gfx.pop_clip();
}

/// 青い計器: 見出し、約 60 秒の折れ線 (青白く光る)、現在値。
fn meter(gfx: &Gfx, r: Rect, name: &str, h: &History) {
    gfx.text(
        name,
        Rect::new(r.x, r.y + 3.0, r.w, 16.0),
        METER_TEXT,
        TextStyle::Small,
    );
    let g = Rect::new(r.x + 8.0, r.y + 20.0, r.w - 16.0, (r.h - 40.0).max(8.0));
    let base = g.y + g.h;
    gfx.fill_rect(Rect::new(g.x, base, g.w, 1.0), rgba(200, 220, 255, 90));
    for k in 0..5 {
        let x = g.x + g.w * k as f32 / 4.0;
        gfx.fill_rect(
            Rect::new(x - 0.5, base - 2.0, 1.0, 2.0),
            rgba(200, 220, 255, 110),
        );
    }
    let values = h.values();
    gfx.graph(
        g,
        &values,
        HISTORY,
        rgba(170, 215, 255, 70),
        rgba(0, 0, 0, 0),
        3.5,
    );
    gfx.graph(
        g,
        &values,
        HISTORY,
        rgba(235, 245, 255, 255),
        rgba(150, 200, 255, 90),
        1.3,
    );
    let value = h
        .latest()
        .map_or("--".to_owned(), |v| format!("{:.0}%", v * 100.0));
    let vr = Rect::new(r.x, r.y + r.h - 19.0, r.w, 17.0);
    glowing(
        gfx,
        &value,
        vr,
        rgba(170, 215, 255, 255),
        METER_TEXT,
        TextStyle::Value,
        13.0,
    );
}

/// ドライブ: 刻印のドライブ文字と、区切りの付いた青い LED バー (使用率)。
/// 空きが少ないドライブは橙、さらに少なければ赤。5 台を超えたら列を増やす。
fn drives(gfx: &Gfx, r: Rect, drives: &[Drive]) {
    if drives.is_empty() {
        return;
    }
    let cols = drives.len().div_ceil(5);
    let rows = drives.len().div_ceil(cols);
    let inner = r.inset(8.0, 6.0);
    let cw = inner.w / cols as f32;
    let rh = (inner.h / rows as f32).min(13.0);
    let top = inner.y + (inner.h - rh * rows as f32) / 2.0;
    let p = crate::skin::palette();
    for (i, d) in drives.iter().enumerate() {
        let (col, row) = (i / rows, i % rows);
        let x = inner.x + col as f32 * cw;
        let y = top + row as f32 * rh;
        gfx.text_fx(
            &format!("{}:", d.letter),
            Rect::new(x, y, 18.0, rh),
            rgba(170, 190, 240, 230),
            TextStyle::Engrave,
            TextFx::default(),
        );
        let free = 1.0 - d.used_ratio();
        let lit_color = if free < 0.05 {
            p.meter_alert
        } else if free < 0.10 {
            p.meter_warn
        } else {
            LED_ON
        };
        let bar_x = x + 18.0;
        let bar_w = (cw - 18.0 - if cols > 1 { 8.0 } else { 0.0 }).max(10.0);
        let segments = ((bar_w / 5.0) as usize).clamp(6, 30);
        let seg_w = bar_w / segments as f32;
        let lit = (d.used_ratio() * segments as f32).round() as usize;
        for k in 0..segments {
            gfx.fill_rect(
                Rect::new(
                    bar_x + k as f32 * seg_w,
                    y + rh / 2.0 - 3.0,
                    (seg_w - 1.2).max(1.0),
                    6.0,
                ),
                if k < lit { lit_color } else { LED_OFF },
            );
        }
    }
}

/// 下部の出力先のボタン (青く光る押しボタン)。選ばれている側は明るく、表示灯が白く光る。
pub fn output_button(
    gfx: &Gfx,
    r: Rect,
    name: &str,
    current: bool,
    available: bool,
    hovered: bool,
) {
    let (top, bottom) = match (current, hovered && available) {
        (true, _) => (rgba(72, 124, 238, 255), rgba(26, 52, 150, 255)),
        (false, true) => (rgba(64, 96, 190, 255), rgba(28, 44, 112, 255)),
        (false, false) => (rgba(54, 80, 160, 255), rgba(24, 36, 90, 255)),
    };
    gfx.fill_round_vgrad(r, 6.0, top, bottom);
    gfx.stroke_round(r, 6.0, rgba(190, 215, 255, 190), 1.0);
    let (cx, cy) = (r.x + 12.0, r.y + r.h / 2.0);
    if current {
        gfx.fill_circle(cx, cy, 6.0, rgba(180, 230, 255, 60));
        gfx.fill_circle(cx, cy, 3.5, rgba(230, 248, 255, 255));
    } else {
        gfx.fill_circle(cx, cy, 3.0, rgba(20, 28, 64, 255));
    }
    let color = match (available, current) {
        (false, _) => rgba(150, 165, 200, 120),
        (true, true) => rgba(240, 246, 255, 255),
        (true, false) => rgba(175, 190, 225, 255),
    };
    gfx.text(
        name,
        Rect::new(r.x + 20.0, r.y, (r.w - 26.0).max(0.0), r.h),
        color,
        TextStyle::Small,
    );
}

/// 下部の「OUTPUT」の刻印 (暗い地に明るい文字、影は上)。
pub fn output_label(gfx: &Gfx, r: Rect) {
    let fx = TextFx {
        tabular: false,
        tracking: 1.8,
    };
    gfx.text_fx(
        "OUTPUT",
        Rect::new(r.x, r.y - 1.0, r.w, r.h),
        rgba(0, 0, 0, 150),
        TextStyle::Engrave,
        fx,
    );
    gfx.text_fx(
        "OUTPUT",
        r,
        rgba(205, 208, 216, 255),
        TextStyle::Engrave,
        fx,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brushed_is_opaque_and_mid_gray() {
        let p = brushed(120, 80, 1.5);
        assert_eq!(p.data.len(), 120 * 80 * 4);
        assert!(p.data.as_chunks::<4>().0.iter().all(|c| c[3] == 255));
        let mean = p
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| c[1] as f32)
            .sum::<f32>()
            / (120.0 * 80.0);
        assert!((90.0..150.0).contains(&mean), "{mean}");
    }

    #[test]
    fn downscale_averages() {
        // 2x2 の白黒の市松模様を 1x1 にすると灰色
        let p = Pixels {
            width: 2,
            height: 2,
            data: vec![
                255, 255, 255, 255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, 255,
            ],
        };
        let d = downscale(&p, 1, 1);
        assert_eq!(d.data, vec![128, 128, 128, 255]);
        // 拡大はしない
        assert_eq!(downscale(&p, 10, 10).width, 2);
    }
}
