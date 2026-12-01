//! 上部の情報エリアの描画 (時計・CPU・GPU・ドライブ)。
//!
//! オーディオ機器のフロントパネルに見立て、カードやボタンで囲まずにウィンドウの下地へ直接描く。
//! 見出しは刻印風 (1 段下に影を落とした小さな字間の広い文字)、計器は表示灯・細い折れ線・目盛り、
//! 区切りは彫り込んだような 2 本線 (暗い線と明るい線)。配置は [`crate::layout::dashboard`] が決める。

use windows::Win32::Foundation::SYSTEMTIME;

use crate::history::HISTORY;
use crate::layout::{DASH_DRIVE_H, DASH_METER_H, DASH_PAD_X, Dash};
use crate::monitor::{Drive, Stats};
use crate::render::{Color, Gfx, Rect, TextFx, TextStyle};

const WEEKDAYS: [&str; 7] = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];
/// 時計・計器の間隔 (区切り線はこの中央)
const BLOCK_GAP: f32 = 18.0;
const DRIVE_GAP: f32 = 18.0;
/// 計器の表示灯が黄・赤になる使用率
const LOAD_WARN: f32 = 0.7;
const LOAD_ALERT: f32 = 0.9;
/// ドライブのバーが黄・赤になる空きの割合
const FREE_WARN: f32 = 0.10;
const FREE_ALERT: f32 = 0.05;

/// 表示する計器 (時計の右に並ぶ)。
enum Block<'a> {
    Clock,
    Meter(&'a str, &'a crate::history::History),
}

/// 計器の数 (時計を除く)。GPU が取れない環境では CPU だけ。
pub fn meter_count(stats: &Stats) -> usize {
    1 + stats.gpu.is_some() as usize
}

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
    let x0 = area.x + DASH_PAD_X;
    let inner = (area.w - DASH_PAD_X * 2.0).max(1.0);

    // 時計と計器
    let mut blocks = vec![Block::Clock, Block::Meter("CPU", &stats.cpu)];
    if let Some(gpu) = &stats.gpu {
        blocks.push(Block::Meter("GPU", gpu));
    }
    let bw = inner / dash.block_cols as f32;
    for (i, block) in blocks.iter().enumerate() {
        let (col, row) = (i % dash.block_cols, i / dash.block_cols);
        let bx = x0 + col as f32 * bw;
        let by = area.y + dash.blocks_y + row as f32 * DASH_METER_H;
        let last = col + 1 == dash.block_cols || i + 1 == blocks.len();
        let r = Rect::new(
            bx,
            by,
            bw - if last { 0.0 } else { BLOCK_GAP },
            DASH_METER_H - 8.0,
        );
        if col > 0 {
            groove_v(
                gfx,
                bx - BLOCK_GAP / 2.0,
                by + 4.0,
                by + DASH_METER_H - 12.0,
            );
        }
        match block {
            Block::Clock => clock(gfx, r, now, &ink),
            Block::Meter(name, history) => meter(gfx, r, name, history, &ink),
        }
    }

    // ドライブ
    if stats.drive_slots > 0 {
        let y = area.y + dash.drives_y;
        groove_h(gfx, x0, x0 + inner, y - 6.0);
        let cw = inner / dash.drive_cols as f32;
        for (i, d) in stats.drives.iter().enumerate() {
            let (col, row) = (i % dash.drive_cols, i / dash.drive_cols);
            let last = col + 1 == dash.drive_cols;
            let r = Rect::new(
                x0 + col as f32 * cw,
                y + row as f32 * DASH_DRIVE_H,
                cw - if last { 0.0 } else { DRIVE_GAP },
                DASH_DRIVE_H,
            );
            drive(gfx, r, d, &ink);
        }
    }

    // ランチャーとの境目
    groove_h(gfx, x0, x0 + inner, area.y + area.h - 4.0);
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
fn engraved(gfx: &Gfx, s: &str, r: Rect, color: Color, style: TextStyle, fx: TextFx) {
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
fn led(gfx: &Gfx, cx: f32, cy: f32, color: Color) {
    for (d, a) in [(12.0, 0.12), (8.0, 0.25), (5.0, 1.0)] {
        gfx.fill_round(
            Rect::new(cx - d / 2.0, cy - d / 2.0, d, d),
            d / 2.0,
            color.with_alpha(a),
        );
    }
}

const TABULAR: TextFx = TextFx {
    tabular: true,
    tracking: 0.0,
};

fn tracked(tracking: f32) -> TextFx {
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
        Rect::new(r.x - 1.0, r.y - 2.0, r.w, 40.0),
        ink.text,
        TextStyle::Dial,
        TABULAR,
    );
    engraved(
        gfx,
        &format!("{:02}", t.wSecond),
        Rect::new(r.x + hm_w + 3.0, r.y + 11.0, 30.0, 24.0),
        ink.meter.with_alpha(0.9),
        TextStyle::DialSmall,
        TABULAR,
    );
    let date = format!(
        "{}   {:04}.{:02}.{:02}",
        WEEKDAYS[(t.wDayOfWeek as usize).min(6)],
        t.wYear,
        t.wMonth,
        t.wDay
    );
    engraved(
        gfx,
        &date,
        Rect::new(r.x, r.y + 38.0, r.w, 14.0),
        ink.label,
        TextStyle::Engrave,
        tracked(1.2),
    );
}

/// 計器: 表示灯・見出し・現在値 (%)、その下に約 60 秒の折れ線と目盛り。
fn meter(gfx: &Gfx, r: Rect, name: &str, history: &crate::history::History, ink: &Ink) {
    let latest = history.latest();
    let color = ink.load(latest.unwrap_or(0.0));
    led(
        gfx,
        r.x + 4.0,
        r.y + 9.0,
        if latest.is_some() { color } else { ink.faint },
    );
    engraved(
        gfx,
        name,
        Rect::new(r.x + 13.0, r.y + 2.0, 60.0, 14.0),
        ink.label,
        TextStyle::Engrave,
        tracked(1.8),
    );
    let value = latest.map_or("--".to_owned(), |v| format!("{:.0}", v * 100.0));
    engraved(
        gfx,
        &value,
        Rect::new(r.x, r.y - 4.0, r.w - 13.0, 26.0),
        ink.text,
        TextStyle::Readout,
        TABULAR,
    );
    engraved(
        gfx,
        "%",
        Rect::new(r.x + r.w - 11.0, r.y + 4.0, 12.0, 14.0),
        ink.label,
        TextStyle::Engrave,
        TextFx::default(),
    );

    // 折れ線と目盛り (基線・50% の補助線・15 秒ごとの刻み)
    let g = Rect::new(r.x, r.y + 24.0, r.w, (r.h - 26.0).max(8.0));
    let base = g.y + g.h;
    gfx.fill_rect(Rect::new(g.x, base, g.w, 1.0), ink.faint);
    gfx.fill_rect(
        Rect::new(g.x, g.y + g.h / 2.0, g.w, 1.0),
        ink.faint.with_alpha(ink.faint.3 * 0.45),
    );
    let step = g.w / (HISTORY - 1) as f32;
    for i in (0..HISTORY).step_by(15) {
        let x = g.x + g.w - i as f32 * step;
        gfx.fill_rect(Rect::new(x - 0.5, base - 3.0, 1.0, 3.0), ink.faint);
    }
    let values = history.values();
    gfx.graph(
        g,
        &values,
        HISTORY,
        ink.meter.with_alpha(0.95),
        ink.meter.with_alpha(0.13),
        1.25,
    );
}

/// ドライブ: 刻印風のドライブ文字、使用率の細いバー、空き容量。
fn drive(gfx: &Gfx, r: Rect, d: &Drive, ink: &Ink) {
    const LETTER_W: f32 = 24.0;
    const FREE_W: f32 = 62.0;
    engraved(
        gfx,
        &format!("{}:", d.letter),
        Rect::new(r.x, r.y, LETTER_W, r.h),
        ink.label,
        TextStyle::Engrave,
        tracked(1.0),
    );
    let free_ratio = 1.0 - d.used_ratio();
    let color = if free_ratio < FREE_ALERT {
        ink.alert
    } else if free_ratio < FREE_WARN {
        ink.warn
    } else {
        ink.meter
    };
    let bar = Rect::new(
        r.x + LETTER_W,
        r.y + r.h / 2.0 - 1.5,
        (r.w - LETTER_W - FREE_W - 6.0).max(0.0),
        3.0,
    );
    gfx.fill_round(bar, 1.5, ink.faint);
    gfx.fill_round(
        Rect::new(bar.x, bar.y, bar.w * d.used_ratio(), bar.h),
        1.5,
        color.with_alpha(0.9),
    );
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
