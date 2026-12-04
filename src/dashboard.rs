//! 上部の情報エリアの描画 (時計・CPU・GPU・ドライブ)。
//!
//! オーディオ機器のフロントパネルに見立て、カードやボタンで囲まずにウィンドウの下地へ直接描く。
//! 見出しは刻印風 (1 段下に影を落とした小さな字間の広い文字)、計器は表示灯・細い折れ線・目盛り、
//! 区切りは彫り込んだような 2 本線 (暗い線と明るい線)。配置は [`crate::layout::dashboard`] が決める。
//! なるべく 1 段に収めるため、CPU と GPU は上下に重ね、ドライブは縦に積む。

use windows::Win32::Foundation::SYSTEMTIME;

use crate::history::{HISTORY, History};
use crate::layout::{DASH_GAP, DASH_ROW_H, Dash, dash_drive_row_h};
use crate::monitor::{Drive, Stats};
use crate::render::{Color, Gfx, Rect, TextFx, TextStyle};

const WEEKDAYS: [&str; 7] = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];
/// 計器の表示灯が黄・赤になる使用率
const LOAD_WARN: f32 = 0.7;
const LOAD_ALERT: f32 = 0.9;
/// ドライブのバーが黄・赤になる空きの割合
const FREE_WARN: f32 = 0.10;
const FREE_ALERT: f32 = 0.05;
/// ドライブを複数列に積む時の列の間隔
const DRIVE_COL_GAP: f32 = 12.0;
/// ドライブの空き容量の数字を添える最小の幅 (狭ければバーだけ)
const DRIVE_NUMBER_MIN_W: f32 = 130.0;

pub fn draw(gfx: &Gfx, area: Rect, dash: &Dash, stats: &Stats, now: &SYSTEMTIME) {
    let p = crate::skin::palette();
    let ink = Ink {
        text: p.overlay_text,
        label: p.overlay_text.with_alpha(0.5),
        faint: p.overlay_text.with_alpha(0.13),
        meter: p.meter,
        warn: p.meter_warn,
        alert: p.meter_alert,
    };
    let at = |(x, y, w): (f32, f32, f32)| Rect::new(area.x + x, area.y + y, w, DASH_ROW_H);
    let (clock_r, meters_r) = (at(dash.clock), at(dash.meters));
    let (dx, dy, dw, dh) = dash.drives;
    let drives_r = Rect::new(area.x + dx, area.y + dy, dw, dh);

    clock(gfx, clock_r, now, &ink);
    // 計器: CPU と (取れれば) GPU を上下に重ねる
    let mut meters: Vec<(&str, &History)> = vec![("CPU", &stats.cpu)];
    if let Some(gpu) = &stats.gpu {
        meters.push(("GPU", gpu));
    }
    let row_h = DASH_ROW_H / meters.len() as f32;
    for (i, (name, history)) in meters.iter().enumerate() {
        let r = Rect::new(meters_r.x, meters_r.y + i as f32 * row_h, meters_r.w, row_h);
        meter(gfx, r, name, history, &ink);
    }
    if stats.drive_slots > 0 {
        drives(gfx, drives_r, dash, &stats.drives, &ink);
    }

    // 区切り線 (同じ段で隣り合う所は縦、段が変わる所は横)
    let groove = |a: Rect, b: Rect| {
        if (a.y - b.y).abs() < 1.0 {
            groove_v(gfx, b.x - DASH_GAP / 2.0, b.y + 3.0, b.y + DASH_ROW_H - 5.0);
        } else {
            groove_h(gfx, area.x + 14.0, area.x + area.w - 14.0, b.y - 5.0);
        }
    };
    groove(clock_r, meters_r);
    if stats.drive_slots > 0 {
        groove(meters_r, drives_r);
    }
    // ランチャーとの境目
    groove_h(
        gfx,
        area.x + 14.0,
        area.x + area.w - 14.0,
        area.y + area.h - 4.0,
    );
}

struct Ink {
    text: Color,
    label: Color,
    faint: Color,
    meter: Color,
    warn: Color,
    alert: Color,
}

impl Ink {
    fn load(&self, v: f32) -> Color {
        if v >= LOAD_ALERT {
            self.alert
        } else if v >= LOAD_WARN {
            self.warn
        } else {
            self.meter
        }
    }
}

/// 刻印風の文字 (1 段下に暗い影を落とす)。
pub fn engraved(gfx: &Gfx, s: &str, r: Rect, color: Color, style: TextStyle, fx: TextFx) {
    let shadow = Color(0.0, 0.0, 0.0, 0.55 * color.3.max(0.4));
    gfx.text_fx(s, Rect::new(r.x, r.y + 1.0, r.w, r.h), shadow, style, fx);
    gfx.text_fx(s, r, color, style, fx);
}

/// 彫り込んだような横線 (暗い線と、その下の明るい線)。
fn groove_h(gfx: &Gfx, x1: f32, x2: f32, y: f32) {
    gfx.fill_rect(Rect::new(x1, y, x2 - x1, 1.0), Color(0.0, 0.0, 0.0, 0.32));
    gfx.fill_rect(
        Rect::new(x1, y + 1.0, x2 - x1, 1.0),
        Color(1.0, 1.0, 1.0, 0.07),
    );
}

fn groove_v(gfx: &Gfx, x: f32, y1: f32, y2: f32) {
    gfx.fill_rect(Rect::new(x, y1, 1.0, y2 - y1), Color(0.0, 0.0, 0.0, 0.32));
    gfx.fill_rect(
        Rect::new(x + 1.0, y1, 1.0, y2 - y1),
        Color(1.0, 1.0, 1.0, 0.07),
    );
}

/// 表示灯 (淡い光の輪と点)。
pub fn led(gfx: &Gfx, cx: f32, cy: f32, color: Color) {
    for (d, a) in [(12.0, 0.12), (8.0, 0.25), (5.0, 1.0)] {
        gfx.fill_round(
            Rect::new(cx - d / 2.0, cy - d / 2.0, d, d),
            d / 2.0,
            color.with_alpha(color.3 * a),
        );
    }
}

/// 消えている表示灯 (光の輪を付けず、くぼんだ暗い点とかすかな縁だけ)。
pub fn led_off(gfx: &Gfx, cx: f32, cy: f32) {
    let d = 5.0;
    let r = Rect::new(cx - d / 2.0, cy - d / 2.0, d, d);
    gfx.fill_round(r, d / 2.0, Color(0.0, 0.0, 0.0, 0.45));
    gfx.stroke_round(
        r,
        d / 2.0,
        crate::skin::palette().overlay_text.with_alpha(0.08),
        0.8,
    );
}

const TABULAR: TextFx = TextFx {
    tabular: true,
    tracking: 0.0,
};

pub fn tracked(tracking: f32) -> TextFx {
    TextFx {
        tabular: true,
        tracking,
    }
}

/// 時計: 大きな時・分、添えた秒 (表示灯の色)、その下に曜日と日付。
fn clock(gfx: &Gfx, r: Rect, t: &SYSTEMTIME, ink: &Ink) {
    let hm = format!("{:02}:{:02}", t.wHour, t.wMinute);
    let hm_w = gfx.measure_fx(&hm, TextStyle::Dial, TABULAR);
    engraved(
        gfx,
        &hm,
        Rect::new(r.x - 1.0, r.y - 3.0, r.w + 1.0, 40.0),
        ink.text,
        TextStyle::Dial,
        TABULAR,
    );
    let sec_x = r.x + hm_w + 2.0;
    engraved(
        gfx,
        &format!("{:02}", t.wSecond),
        Rect::new(sec_x, r.y + 10.0, (r.x + r.w - sec_x).max(0.0), 24.0),
        ink.meter.with_alpha(0.9),
        TextStyle::DialSmall,
        TABULAR,
    );
    let date = format!(
        "{}  {:02}.{:02}",
        WEEKDAYS[(t.wDayOfWeek as usize).min(6)],
        t.wMonth,
        t.wDay
    );
    engraved(
        gfx,
        &date,
        Rect::new(r.x, r.y + 37.0, r.w, 14.0),
        ink.label,
        TextStyle::Engrave,
        tracked(1.4),
    );
}

/// 計器 1 行: 表示灯・見出し・約 60 秒の折れ線 (目盛り付き)・現在値 (%)。
fn meter(gfx: &Gfx, r: Rect, name: &str, history: &History, ink: &Ink) {
    const LABEL_W: f32 = 46.0;
    const VALUE_W: f32 = 40.0;
    let latest = history.latest();
    let cy = r.y + r.h / 2.0;
    match latest {
        Some(v) => led(gfx, r.x + 4.0, cy, ink.load(v)),
        None => led_off(gfx, r.x + 4.0, cy),
    }
    engraved(
        gfx,
        name,
        Rect::new(r.x + 13.0, r.y, LABEL_W - 13.0, r.h),
        ink.label,
        TextStyle::Engrave,
        tracked(1.6),
    );
    let value = latest.map_or("--".to_owned(), |v| format!("{:.0}", v * 100.0));
    engraved(
        gfx,
        &value,
        Rect::new(r.x + r.w - VALUE_W - 11.0, r.y - 1.0, VALUE_W, r.h),
        ink.text,
        TextStyle::Readout,
        TABULAR,
    );
    engraved(
        gfx,
        "%",
        Rect::new(r.x + r.w - 10.0, r.y + 1.0, 10.0, r.h),
        ink.label,
        TextStyle::Engrave,
        TextFx::default(),
    );

    // 折れ線と目盛り (基線と 15 秒ごとの刻み)
    let g = Rect::new(
        r.x + LABEL_W,
        r.y + 5.0,
        r.w - LABEL_W - VALUE_W - 16.0,
        (r.h - 9.0).max(6.0),
    );
    if g.w < 16.0 {
        return;
    }
    let base = g.y + g.h;
    gfx.fill_rect(Rect::new(g.x, base, g.w, 1.0), ink.faint);
    let step = g.w / (HISTORY - 1) as f32;
    for i in (0..HISTORY).step_by(15) {
        let x = g.x + g.w - i as f32 * step;
        gfx.fill_rect(Rect::new(x - 0.5, base - 2.0, 1.0, 2.0), ink.faint);
    }
    gfx.graph(
        g,
        &history.values(),
        HISTORY,
        ink.meter.with_alpha(0.95),
        ink.meter.with_alpha(0.13),
        1.2,
    );
}

/// ドライブを縦に積む (行数を超えたら右の列へ)。
fn drives(gfx: &Gfx, r: Rect, dash: &Dash, drives: &[Drive], ink: &Ink) {
    if dash.drive_cols == 0 || dash.drive_rows == 0 {
        return;
    }
    let row_h = dash_drive_row_h(dash);
    let top = r.y + ((r.h - row_h * dash.drive_rows as f32) / 2.0).max(0.0);
    let cols = dash.drive_cols as f32;
    let cw = (r.w - DRIVE_COL_GAP * (cols - 1.0)) / cols;
    for (i, d) in drives.iter().enumerate() {
        let (col, row) = (i / dash.drive_rows, i % dash.drive_rows);
        let cell = Rect::new(
            r.x + col as f32 * (cw + DRIVE_COL_GAP),
            top + row as f32 * row_h,
            cw,
            row_h,
        );
        drive(gfx, cell, d, ink);
    }
}

/// ドライブ 1 行: 刻印風のドライブ文字、使用率の細いバー、幅があれば空き容量。
fn drive(gfx: &Gfx, r: Rect, d: &Drive, ink: &Ink) {
    const LETTER_W: f32 = 20.0;
    const FREE_W: f32 = 52.0;
    engraved(
        gfx,
        &format!("{}:", d.letter),
        Rect::new(r.x, r.y, LETTER_W, r.h),
        ink.label,
        TextStyle::Engrave,
        tracked(0.8),
    );
    let free_ratio = 1.0 - d.used_ratio();
    let color = if free_ratio < FREE_ALERT {
        ink.alert
    } else if free_ratio < FREE_WARN {
        ink.warn
    } else {
        ink.meter
    };
    let number = r.w >= DRIVE_NUMBER_MIN_W;
    let bar_h = if r.h >= 14.0 { 4.0 } else { 3.0 };
    let bar = Rect::new(
        r.x + LETTER_W,
        r.y + (r.h - bar_h) / 2.0,
        (r.w - LETTER_W - if number { FREE_W + 4.0 } else { 0.0 }).max(0.0),
        bar_h,
    );
    gfx.fill_round(bar, bar_h / 2.0, ink.faint);
    gfx.fill_round(
        Rect::new(bar.x, bar.y, bar.w * d.used_ratio(), bar.h),
        bar_h / 2.0,
        color.with_alpha(0.9),
    );
    if number {
        engraved(
            gfx,
            &format_bytes(d.free),
            Rect::new(r.x + r.w - FREE_W, r.y, FREE_W, r.h),
            if free_ratio < FREE_WARN {
                color
            } else {
                ink.text.with_alpha(0.85)
            },
            TextStyle::ReadoutSmall,
            TABULAR,
        );
    }
}

/// 下部の出力先の切り替え 1 つ分。
pub struct OutputButton<'a> {
    pub rect: Rect,
    pub name: &'a str,
    /// いまの出力先 (表示灯が点く)
    pub current: bool,
    /// 接続されていて選べる
    pub available: bool,
    pub hovered: bool,
}

/// 下部の出力先の切り替え: 刻印風の「OUTPUT」と、表示灯付きの小さなボタン。
/// オーディオ機器の入出力セレクターのように、選ばれている側だけ表示灯が点く。
pub fn output_selector(gfx: &Gfx, label: Rect, buttons: &[OutputButton]) {
    let p = crate::skin::palette();
    if p.style == crate::skin::Style::HiFi {
        // Hi-Fi: 明るい刻印と、青く光る押しボタン
        crate::hifi::output_label(gfx, label);
        for b in buttons {
            crate::hifi::output_button(gfx, b.rect, b.name, b.current, b.available, b.hovered);
        }
        return;
    }
    let dim = p.overlay_text.with_alpha(0.5);
    engraved(gfx, "OUTPUT", label, dim, TextStyle::Engrave, tracked(1.8));
    for b in buttons {
        crate::ui::pill(gfx, b.rect, b.hovered && b.available);
        let cy = b.rect.y + b.rect.h / 2.0;
        if b.current {
            led(gfx, b.rect.x + 11.0, cy, p.meter);
        } else {
            led_off(gfx, b.rect.x + 11.0, cy);
        }
        let text = Rect::new(
            b.rect.x + 20.0,
            b.rect.y,
            (b.rect.w - 26.0).max(0.0),
            b.rect.h,
        );
        let color = if !b.available {
            p.overlay_text.with_alpha(0.35)
        } else if b.current {
            p.overlay_text
        } else {
            p.overlay_text.with_alpha(0.72)
        };
        gfx.text(b.name, text, color, TextStyle::Small);
    }
}

/// 容量の表示 (エクスプローラーと同じく 1024 単位)。
pub fn format_bytes(bytes: u64) -> String {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let gb = bytes as f64 / GB;
    if gb >= 1000.0 {
        format!("{:.1} TB", gb / 1024.0)
    } else if gb >= 10.0 {
        format!("{gb:.0} GB")
    } else {
        format!("{gb:.1} GB")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes() {
        const G: u64 = 1024 * 1024 * 1024;
        assert_eq!(format_bytes(5 * G / 2), "2.5 GB");
        assert_eq!(format_bytes(123 * G), "123 GB");
        assert_eq!(format_bytes(1536 * G), "1.5 TB");
    }
}
