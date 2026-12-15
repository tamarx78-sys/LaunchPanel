//! 描画: 背景、上部の帯、情報エリア、アイテム、下部の帯、ドラッグ中のボタン。
//! アニメーション (位置の移動とページのスライド) も描画のたびに進める。

use super::*;

/// 位置とスクロールのアニメーションの時定数 (秒)。約 4 倍の時間でほぼ収束する
const MOVE_TAU: f32 = 0.045;
const FOOTER_HINT: &str = "ドラッグ＆ドロップで追加できます";

impl App {
    /// 位置とスクロールを目標へ近づける。まだ動いていれば true。
    pub(super) fn step_animation(&mut self) -> bool {
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().min(0.05);
        self.last_frame = now;
        let mut moving = false;
        if self.animate_moves {
            let k = 1.0 - (-dt / MOVE_TAU).exp();
            for e in &mut self.entries {
                let (dx, dy) = (e.target.0 - e.pos.0, e.target.1 - e.pos.1);
                if dx.abs() > 0.2 || dy.abs() > 0.2 {
                    e.pos.0 += dx * k;
                    e.pos.1 += dy * k;
                    moving = true;
                } else {
                    e.pos = e.target;
                }
            }
            if !moving && self.pointer.drag.is_none() {
                self.animate_moves = false;
            }
        }
        let sliding = self.pager.step(dt);
        moving || sliding || self.pointer.drag.is_some()
    }

    /// 1 フレームを描く。アニメーション中は次のフレームを要求する。
    pub fn paint(&mut self) {
        if self.gfx.ensure_target(self.hwnd).is_err() {
            return;
        }
        let animating = self.step_animation();
        self.refresh_bitmaps();

        let full = Rect::new(0.0, 0.0, self.width, self.height);
        self.gfx.begin(self.backdrop.clear_color());
        self.draw_backdrop(full);
        crate::ui::chrome_lines(&self.gfx, self.width, TOP_BAR, self.height - FOOTER);
        self.draw_top_bar();
        self.draw_info();
        self.draw_items();
        if self.pager.pages > 1 {
            self.draw_pager();
        }
        self.draw_footer();
        self.draw_dragged();
        crate::ui::scanlines(&self.gfx, full);
        self.gfx.end();

        if animating {
            self.invalidate();
        }
    }

    /// 背景。Hi-Fi は背景の設定によらずアルミの地と上下の帯。
    fn draw_backdrop(&mut self, full: Rect) {
        if self.hifi() {
            crate::hifi::backdrop(&self.gfx, full);
            crate::hifi::chrome(
                &self.gfx,
                self.width,
                self.height,
                TOP_BAR + self.info.height,
                self.height - FOOTER,
            );
        } else {
            let look = self.look();
            self.backdrop.draw(&self.gfx, self.hwnd, &look, full);
        }
    }

    /// 上部の帯: サイズと列数、設定、ピン留め。
    fn draw_top_bar(&self) {
        let gfx = &self.gfx;
        let hifi = self.hifi();
        let overlay_text = crate::skin::palette().overlay_text;
        let status =
            layout::status_text(self.width as f64, self.height as f64, self.column_count());
        let sw = gfx.measure_small(&status) + 16.0;
        if hifi {
            crate::hifi::status_text(gfx, Rect::new(8.0, 8.0, sw, 24.0), &status);
        } else {
            crate::ui::pill(gfx, Rect::new(8.0, 8.0, sw, 24.0), false);
            gfx.text(
                &status,
                Rect::new(8.0, 8.0, sw, 24.0),
                overlay_text,
                TextStyle::Small,
            );
        }
        // Hi-Fi の丸ボタンの記号は暗い色
        let glyph_color = if hifi {
            crate::hifi::GLYPH
        } else {
            overlay_text
        };
        for (rect, hit, glyph) in [
            (self.gear_rect(), Hit::Gear, "\u{E713}"),
            (self.pin_rect(), Hit::Pin, ""),
        ] {
            if hifi {
                crate::hifi::round_button(gfx, rect, self.pointer.hover == hit);
            } else {
                crate::ui::pill(gfx, rect, self.pointer.hover == hit);
            }
            if hit == Hit::Pin {
                // 未固定は傾いたピン、固定は直立したピン (色だけに頼らず向きで状態を示す)
                let (cx, cy) = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
                if !self.pinned {
                    gfx.rotate(45.0, cx, cy);
                }
                gfx.text(
                    if self.pinned { "\u{E840}" } else { "\u{E718}" },
                    rect,
                    glyph_color,
                    TextStyle::Glyph,
                );
                gfx.reset_transform();
            } else {
                gfx.text(glyph, rect, glyph_color, TextStyle::Glyph);
            }
        }
    }

    /// 上部の情報エリア (出さない時は何もしない)。
    fn draw_info(&self) {
        if self.info.height <= 0.0 {
            return;
        }
        // SAFETY: 出力専用の呼び出し
        let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        if self.hifi() {
            crate::hifi::dashboard(
                &self.gfx,
                self.info_rect(),
                &self.info.hifi_dash,
                &self.info.stats,
                &now,
            );
        } else {
            crate::dashboard::draw(
                &self.gfx,
                self.info_rect(),
                &self.info.dash,
                &self.info.stats,
                &now,
            );
        }
    }

    /// アイテム領域のボタン (表示中の横位置の分ずらし、見えないものは描かない)。
    /// ドラッグ中のボタンは元の場所に薄く描く。
    fn draw_items(&self) {
        let area = self.item_area();
        self.gfx.push_clip(area);
        let dragging = self.pointer.drag.as_ref().map(|d| d.id);
        for e in &self.entries {
            let r = Rect::new(
                e.pos.0 - self.pager.view_x,
                area.y + e.pos.1,
                e.width,
                self.cell.button_h,
            );
            if r.x + r.w < area.x || r.x > area.x + area.w {
                continue;
            }
            let faded = dragging == Some(e.id);
            let hovered = self.pointer.hover == Hit::Item(e.id) && !faded;
            self.draw_button(e, r, hovered, if faded { 0.35 } else { 1.0 });
        }
        self.gfx.pop_clip();
    }

    /// 下部: 一時的なお知らせ、出力先の切り替え、または (切り替えを使わない時は従来どおり) 案内。
    /// 出力先の切り替えを使う時は、案内はアイテムが無い時だけアイテム領域の中央に出す。
    fn draw_footer(&self) {
        let selector = self.audio_parts();
        let message = match (&self.footer, &selector) {
            (Some(m), _) => Some(m.as_str()),
            (None, None) => Some(FOOTER_HINT),
            (None, Some(_)) => None,
        };
        if let Some(text) = message {
            self.draw_notice(text, self.height - 8.0 - 24.0);
        } else if let Some((label, buttons)) = &selector {
            let ids = &self.settings.audio.devices;
            let parts: Vec<crate::dashboard::OutputButton> = buttons
                .iter()
                .map(|(hit, r)| {
                    let (name, current, available) = match *hit {
                        Hit::Audio(i) => (
                            self.output.names[i].as_str(),
                            self.output.current.as_deref() == Some(ids[i].id.as_str()),
                            self.output.available[i],
                        ),
                        _ => ("出力デバイスを設定...", false, true),
                    };
                    crate::dashboard::OutputButton {
                        rect: *r,
                        name,
                        current,
                        available,
                        hovered: self.pointer.hover == *hit,
                    }
                })
                .collect();
            crate::dashboard::output_selector(&self.gfx, *label, &parts);
        }
        if selector.is_some() && self.entries.is_empty() {
            let area = self.item_area();
            self.draw_notice(FOOTER_HINT, area.y + (area.h - 24.0) / 2.0);
        }
    }

    /// 横中央の `y` に、文字の幅に合わせた丸い札で `text` を出す。
    fn draw_notice(&self, text: &str, y: f32) {
        let gfx = &self.gfx;
        let fw = (gfx.measure_small(text) + 16.0).min(self.width - 16.0);
        let fr = Rect::new((self.width - fw) / 2.0, y, fw, 24.0);
        crate::ui::pill(gfx, fr, false);
        gfx.text(
            text,
            fr.inset(6.0, 0.0),
            crate::skin::palette().overlay_text,
            TextStyle::Small,
        );
    }

    /// ドラッグ中のボタン (掴んだ位置関係を保ってカーソルへ追従)。
    fn draw_dragged(&self) {
        if let Some(d) = &self.pointer.drag
            && let Some(e) = self.entry(d.id)
        {
            let r = Rect::new(
                d.pointer.0 - d.grab.0,
                d.pointer.1 - d.grab.1,
                e.width,
                self.cell.button_h,
            );
            self.draw_button(e, r, true, 0.92);
        }
    }

    fn draw_button(&self, e: &Entry, r: Rect, hovered: bool, opacity: f32) {
        // アイコンが取れなかったアイテムは LaunchPanel のアイコンで代用する
        let icon = e
            .bitmap
            .as_ref()
            .map(|(_, b)| b)
            .or(if e.icon_failed || e.icon.is_none() {
                self.fallback_bitmap.as_ref().map(|(_, b)| b)
            } else {
                None
            });
        let draw = match self.shape() {
            ButtonShape::Wide => crate::ui::item_button,
            ButtonShape::Square => crate::ui::item_tile,
        };
        let face = crate::ui::ItemFace {
            name: &e.item.name,
            icon,
            settings: &self.settings.item_button,
            color: e.item.color,
            hovered,
            opacity,
        };
        draw(&self.gfx, r, &face);
    }

    /// レンダーターゲットの世代が変わったビットマップを作り直す。
    pub(super) fn refresh_bitmaps(&mut self) {
        for e in &mut self.entries {
            self.gfx.refresh_bitmap(&mut e.bitmap, e.icon.as_ref());
        }
        self.gfx
            .refresh_bitmap(&mut self.fallback_bitmap, self.fallback.as_ref());
    }

    /// 現在の背景の描き方 (設定画面の試し表示中は編集中の値)。
    pub(super) fn look(&self) -> crate::appearance::Look {
        self.preview_look
            .clone()
            .unwrap_or_else(|| crate::appearance::Look::of(&self.settings))
    }

    /// アクリルの有無を背景の設定に合わせ、描き直す。
    pub(super) fn apply_look(&mut self) {
        let look = self.look();
        self.backdrop.update_mode(self.hwnd, &look);
        self.invalidate();
    }
}
