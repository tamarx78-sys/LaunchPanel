//! 色の選択パネル: 彩度・明度の平面、色相の帯、色見本。色見本 (ボタンの色・テキスト色) を押すと
//! その近くに開き、パネルの外を押すか「閉じる」で閉じる。選んだ色はその場で編集中の設定へ入る。

use super::*;

const PICKER_W: f32 = 268.0;
/// 彩度・明度の平面の高さ
const SV_H: f32 = 150.0;
/// 色相の帯の高さ
const HUE_H: f32 = 16.0;
/// 色見本の 1 行の数
const PRESET_COLUMNS: usize = 6;

/// どの色を選んでいるか。
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum ColorTarget {
    /// ボタンの背景色 (色番号)
    Button(usize),
    Text,
}

pub(super) struct Picker {
    pub target: ColorTarget,
    pub hsv: Hsv,
    /// 色見本の位置 (クライアント座標)。パネルはこの近くに開く
    anchor: Rect,
    /// 彩度・明度の平面 (レンダーターゲットの世代と色相ごと) と色相の帯の画像
    sv: Option<(u64, f32, ID2D1Bitmap)>,
    hue: Option<(u64, ID2D1Bitmap)>,
}

impl Picker {
    /// `current` を選んだ状態で、`anchor` の近くに開くパネル。
    pub fn new(target: ColorTarget, current: Rgb, anchor: Rect) -> Self {
        Self {
            target,
            hsv: color::to_hsv(current),
            anchor,
            sv: None,
            hue: None,
        }
    }

    /// パネルと部品の位置 (クライアント座標)。`width`×`height` はダイアログのクライアント領域。
    /// 先頭はパネル全体 ([`T::PickPanel`])、最後は「閉じる」。
    /// 色見本の下に収まれば下へ、収まらなければ上へ開き、左右はダイアログの中に収める。
    pub fn rects(&self, width: f32, height: f32) -> Vec<(T, Rect)> {
        let h = 12.0 + SV_H + 10.0 + HUE_H + 12.0 + 24.0 * 2.0 + 8.0 + 12.0 + 32.0 + 12.0;
        let a = self.anchor;
        let mut x = (a.x + a.w - PICKER_W).max(8.0);
        x = x.min(width - PICKER_W - 8.0).max(8.0);
        let below = a.y + a.h + 6.0;
        let y = if below + h <= height - 8.0 {
            below
        } else {
            (a.y - 6.0 - h).max(8.0)
        };
        let inner = PICKER_W - 24.0;
        let mut v = vec![(T::PickPanel, Rect::new(x, y, PICKER_W, h))];
        v.push((T::PickSv, Rect::new(x + 12.0, y + 12.0, inner, SV_H)));
        v.push((
            T::PickHue,
            Rect::new(x + 12.0, y + 22.0 + SV_H, inner, HUE_H),
        ));
        let gap = 8.0;
        let cell = (inner - (PRESET_COLUMNS - 1) as f32 * gap) / PRESET_COLUMNS as f32;
        let py = y + 22.0 + SV_H + HUE_H + 12.0;
        for i in 0..color::PRESETS.len() {
            let (c, r) = (i % PRESET_COLUMNS, i / PRESET_COLUMNS);
            v.push((
                T::Preset(i),
                Rect::new(
                    x + 12.0 + c as f32 * (cell + gap),
                    py + r as f32 * 32.0,
                    cell,
                    24.0,
                ),
            ));
        }
        v.push((
            T::PickClose,
            Rect::new(x + PICKER_W - 12.0 - 90.0, y + h - 12.0 - 32.0, 90.0, 32.0),
        ));
        v
    }

    /// 彩度・明度の平面か色相の帯 (位置 `r`) の上の `(x, y)` が表す色。範囲の外は端の値。
    pub fn hsv_at(&self, t: T, r: Rect, x: f32, y: f32) -> Option<Hsv> {
        let mut hsv = self.hsv;
        match t {
            T::PickSv => {
                hsv.s = ((x - r.x) / r.w).clamp(0.0, 1.0);
                hsv.v = 1.0 - ((y - r.y) / r.h).clamp(0.0, 1.0);
            }
            T::PickHue => hsv.h = ((x - r.x) / r.w).clamp(0.0, 0.9999) * 360.0,
            _ => return None,
        }
        Some(hsv)
    }

    /// 色見本などで選んだ `c` の HSV。無彩色は色相を保つ (平面の色が変わらないように)。
    pub fn hsv_of(&self, c: Rgb) -> Hsv {
        let mut h = color::to_hsv(c);
        if h.s == 0.0 {
            h.h = self.hsv.h;
        }
        h
    }

    /// レンダーターゲットの世代や色相が変わった画像を作り直す。
    pub fn refresh_bitmaps(&mut self, gfx: &Gfx) {
        let generation = gfx.generation;
        let s = 2; // 高 DPI でも滑らかに見えるよう 2 倍の解像度で作る
        let w = (PICKER_W as usize - 24) * s;
        if self
            .sv
            .as_ref()
            .is_none_or(|(g, h, _)| *g != generation || *h != self.hsv.h)
        {
            let h = SV_H as usize * s;
            let pixels = Pixels {
                width: w as i32,
                height: h as i32,
                data: color::sv_plane(self.hsv.h, w, h),
            };
            self.sv = gfx
                .create_bitmap(&pixels)
                .map(|b| (generation, self.hsv.h, b));
        }
        if self.hue.as_ref().is_none_or(|(g, _)| *g != generation) {
            let h = HUE_H as usize * s;
            let pixels = Pixels {
                width: w as i32,
                height: h as i32,
                data: color::hue_strip(w, h),
            };
            self.hue = gfx.create_bitmap(&pixels).map(|b| (generation, b));
        }
    }

    /// パネルを描く。`rects` は [`Picker::rects`]、`current` はいまの色、`state` は部品の状態。
    fn draw(&self, gfx: &Gfx, rects: &[(T, Rect)], current: Rgb, state: impl Fn(T) -> State) {
        let panel = rects[0].1;
        gfx.fill_round(
            Rect::new(panel.x + 2.0, panel.y + 4.0, panel.w, panel.h),
            ui::rad(10.0),
            Color::rgba(0, 0, 0, 0x60),
        );
        gfx.fill_round(panel, ui::rad(10.0), ui::pal().panel);
        gfx.stroke_round(panel, ui::rad(10.0), ui::pal().border, 1.0);
        let mut close = panel;
        for &(t, r) in &rects[1..] {
            match t {
                T::PickSv => {
                    if let Some((_, _, b)) = &self.sv {
                        gfx.bitmap(b, r, 1.0);
                    }
                    let (cx, cy) = (r.x + self.hsv.s * r.w, r.y + (1.0 - self.hsv.v) * r.h);
                    gfx.stroke_round(
                        Rect::new(cx - 7.0, cy - 7.0, 14.0, 14.0),
                        7.0,
                        Color::rgba(0, 0, 0, 0xA0),
                        3.0,
                    );
                    gfx.stroke_round(
                        Rect::new(cx - 6.0, cy - 6.0, 12.0, 12.0),
                        6.0,
                        Color::rgba(255, 255, 255, 0xFF),
                        2.0,
                    );
                }
                T::PickHue => {
                    if let Some((_, b)) = &self.hue {
                        gfx.bitmap(b, r, 1.0);
                    }
                    let cx = r.x + self.hsv.h / 360.0 * r.w;
                    gfx.stroke_round(
                        Rect::new(cx - 3.0, r.y - 3.0, 6.0, r.h + 6.0),
                        3.0,
                        Color::rgba(255, 255, 255, 0xFF),
                        2.0,
                    );
                }
                T::Preset(i) => {
                    let c = color::PRESETS[i];
                    ui::swatch(gfx, r, Color::rgba(c.0, c.1, c.2, 255), state(t));
                }
                T::PickClose => {
                    ui::button(gfx, r, "閉じる", false, state(t));
                    close = r;
                }
                _ => {}
            }
        }
        // いまの色の見本と RGB 値 (「閉じる」の左)
        let c = current;
        gfx.fill_round(
            Rect::new(panel.x + 12.0, close.y + 4.0, 24.0, 24.0),
            ui::rad(5.0),
            Color::rgba(c.0, c.1, c.2, 255),
        );
        gfx.text(
            &format!("R {}  G {}  B {}", c.0, c.1, c.2),
            Rect::new(panel.x + 44.0, close.y, close.x - panel.x - 50.0, close.h),
            ui::pal().muted,
            TextStyle::Label,
        );
    }
}

impl SettingsDialog {
    /// 開いている色の選択パネルの部品の位置。開いていなければ None。
    pub(super) fn picker_rects(&self) -> Option<Vec<(T, Rect)>> {
        let p = self.picker.as_ref()?;
        Some(p.rects(self.surface.width, self.surface.height))
    }

    /// 編集中の設定での `target` の色。
    pub(super) fn target_color(&self, target: ColorTarget) -> Rgb {
        match target {
            ColorTarget::Button(i) => self.draft.item_button.color(i),
            ColorTarget::Text => self.draft.item_button.text_color,
        }
    }

    pub(super) fn open_picker(&mut self, target: ColorTarget, anchor: Rect) {
        self.picker = Some(Picker::new(target, self.target_color(target), anchor));
    }

    /// 選んだ色を編集中の設定へ入れる。`hsv` が None なら `c` から求める。
    pub(super) fn set_picked(&mut self, c: Rgb, hsv: Option<Hsv>) {
        let Some(p) = &mut self.picker else { return };
        p.hsv = hsv.unwrap_or_else(|| p.hsv_of(c));
        match p.target {
            ColorTarget::Button(i) => self.draft.item_button.set_color(i, c),
            ColorTarget::Text => self.draft.item_button.text_color = c,
        }
    }

    /// 彩度・明度の平面か色相の帯をドラッグした位置の色にする。
    pub(super) fn drag_picker(&mut self, t: T, x: f32, y: f32) {
        let Some(rects) = self.picker_rects() else {
            return;
        };
        let Some(r) = rects.iter().find(|(c, _)| *c == t).map(|(_, r)| *r) else {
            return;
        };
        let Some(hsv) = self.picker.as_ref().and_then(|p| p.hsv_at(t, r, x, y)) else {
            return;
        };
        self.set_picked(color::to_rgb(hsv), Some(hsv));
    }

    pub(super) fn draw_picker(&self) {
        let (Some(rects), Some(p), Some(gfx)) =
            (self.picker_rects(), &self.picker, &self.surface.gfx)
        else {
            return;
        };
        p.draw(gfx, &rects, self.target_color(p.target), |t| self.state(t));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picker(anchor: Rect) -> Picker {
        Picker {
            target: ColorTarget::Text,
            hsv: Hsv {
                h: 120.0,
                s: 0.5,
                v: 0.5,
            },
            anchor,
            sv: None,
            hue: None,
        }
    }

    fn rect_of(rects: &[(T, Rect)], t: T) -> Rect {
        rects.iter().find(|(c, _)| *c == t).unwrap().1
    }

    #[test]
    fn opens_below_anchor_aligned_to_its_right_edge() {
        let rects = picker(Rect::new(400.0, 100.0, 48.0, 28.0)).rects(520.0, 700.0);
        let panel = rect_of(&rects, T::PickPanel);
        assert_eq!(panel.x + panel.w, 448.0);
        assert_eq!(panel.y, 134.0);
        assert_eq!(rects.first().unwrap().0, T::PickPanel);
        assert_eq!(rects.last().unwrap().0, T::PickClose);
        assert_eq!(rects.len(), 3 + color::PRESETS.len() + 1);
    }

    #[test]
    fn opens_above_when_no_room_below() {
        let anchor = Rect::new(400.0, 600.0, 48.0, 28.0);
        let panel = rect_of(&picker(anchor).rects(520.0, 700.0), T::PickPanel);
        assert_eq!(panel.y + panel.h, 594.0);
    }

    #[test]
    fn stays_inside_dialog_horizontally() {
        let left = rect_of(
            &picker(Rect::new(10.0, 100.0, 48.0, 28.0)).rects(520.0, 700.0),
            T::PickPanel,
        );
        assert_eq!(left.x, 8.0);
        let right = rect_of(
            &picker(Rect::new(600.0, 100.0, 48.0, 28.0)).rects(520.0, 700.0),
            T::PickPanel,
        );
        assert_eq!(right.x + right.w, 512.0);
    }

    #[test]
    fn hsv_at_maps_position_and_clamps() {
        let p = picker(Rect::new(0.0, 0.0, 1.0, 1.0));
        let r = Rect::new(10.0, 20.0, 200.0, 100.0);
        let sv = p.hsv_at(T::PickSv, r, 60.0, 45.0).unwrap();
        assert_eq!((sv.h, sv.s, sv.v), (120.0, 0.25, 0.75));
        let corner = p.hsv_at(T::PickSv, r, -50.0, 500.0).unwrap();
        assert_eq!((corner.s, corner.v), (0.0, 0.0));
        let hue = p.hsv_at(T::PickHue, r, 60.0, 0.0).unwrap();
        assert_eq!((hue.h, hue.s, hue.v), (90.0, 0.5, 0.5));
        assert!(p.hsv_at(T::PickClose, r, 60.0, 45.0).is_none());
    }

    #[test]
    fn gray_keeps_current_hue() {
        let p = picker(Rect::new(0.0, 0.0, 1.0, 1.0));
        assert_eq!(p.hsv_of(Rgb(128, 128, 128)).h, 120.0);
        assert_eq!(p.hsv_of(Rgb(255, 0, 0)).h, 0.0);
    }
}
