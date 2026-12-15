//! 下部のオーディオ出力の切り替え: 出力先の監視、表示用の状態、切り替え。

use super::*;
use crate::platform::audio::Audio;

/// 出力先の切り替えの状態。
#[derive(Default)]
pub(super) struct OutputSwitch {
    /// 出力先の監視 (表示しない設定なら None)
    pub audio: Option<Audio>,
    /// いまの既定の出力先の ID
    pub current: Option<String>,
    /// 切り替え先 A・B の接続状態と表示名
    pub available: [bool; 2],
    pub names: [String; 2],
}

impl App {
    /// 設定に合わせて出力先の監視を始める・止める。
    pub(super) fn apply_audio(&mut self) {
        let enabled = self.settings.audio.enabled;
        if enabled && self.output.audio.is_none() {
            self.output.audio = Audio::new(self.hwnd, WM_APP_AUDIO);
            if self.output.audio.is_none() {
                crate::log::write("オーディオ出力の一覧を取得できません");
            }
        } else if !enabled {
            self.output.audio = None;
        }
        self.refresh_audio();
    }

    /// いまの既定の出力先と、各切り替え先の接続状態・表示名を読み直す
    /// (Windows 側での変更・切り替えの失敗のどちらでも、表示を実際の状態に合わせる)。
    pub(super) fn refresh_audio(&mut self) {
        let Some(audio) = &self.output.audio else {
            self.output.current = None;
            return;
        };
        self.output.current = audio.default_output();
        for (i, d) in self.settings.audio.devices.iter().enumerate() {
            self.output.available[i] = audio.is_available(&d.id);
            self.output.names[i] = if !d.name.is_empty() {
                d.name.clone()
            } else {
                audio
                    .name_of(&d.id)
                    .map(|n| crate::platform::audio::short_name(&n))
                    .unwrap_or_else(|| ["出力 A", "出力 B"][i].to_owned())
            };
        }
        self.invalidate();
    }

    /// 出力先が設定されているか (どちらか一方でも)。
    pub(super) fn audio_configured(&self) -> bool {
        self.settings.audio.devices.iter().any(|d| !d.id.is_empty())
    }

    /// 下部の出力先の切り替えの配置 (「OUTPUT」の位置と、各ボタン)。表示しない時は None。
    /// 未設定の時はボタンを 1 つ (設定を開く) だけ返す。
    pub(super) fn audio_parts(&self) -> Option<(Rect, Vec<(Hit, Rect)>)> {
        if self.simple {
            return None;
        }
        self.output.audio.as_ref()?;
        let gfx = &self.gfx;
        let (h, y) = (24.0, self.height - 8.0 - 24.0);
        let label_w = 62.0;
        let names: Vec<(Hit, String)> = if self.audio_configured() {
            (0..2)
                .filter(|&i| !self.settings.audio.devices[i].id.is_empty())
                .map(|i| (Hit::Audio(i), self.output.names[i].clone()))
                .collect()
        } else {
            vec![(Hit::AudioSetup, "出力デバイスを設定...".to_owned())]
        };
        let gap = 6.0;
        let room = (self.width - 16.0 - label_w - gap * names.len() as f32).max(0.0);
        let widths: Vec<f32> = names
            .iter()
            .map(|(_, n)| (gfx.measure_small(n) + 34.0).min(room / names.len() as f32))
            .collect();
        let total = label_w + widths.iter().map(|w| w + gap).sum::<f32>() - gap;
        let mut x = ((self.width - total) / 2.0).max(8.0);
        let label = Rect::new(x, y, label_w - 8.0, h);
        x += label_w;
        let buttons = names
            .iter()
            .zip(&widths)
            .map(|((hit, _), &w)| {
                let r = Rect::new(x, y, w, h);
                x += w + gap;
                (*hit, r)
            })
            .collect();
        Some((label, buttons))
    }

    /// 出力先のボタンを押した。選ばれていない側なら切り替え、選ばれている側ならもう一方へ切り替える
    /// (どちらを押しても 1 回で切り替わる)。
    pub(super) fn switch_audio(&mut self, i: usize) {
        let Some(audio) = &self.output.audio else {
            return;
        };
        let devices = &self.settings.audio.devices;
        let current = self.output.current.as_deref();
        let other = 1 - i;
        let target = if current == Some(devices[i].id.as_str()) && !devices[other].id.is_empty() {
            other
        } else {
            i
        };
        let (id, name) = (
            devices[target].id.clone(),
            self.output.names[target].clone(),
        );
        if current == Some(id.as_str()) {
            return;
        }
        if !audio.is_available(&id) {
            self.refresh_audio();
            self.show_footer(&format!("{name} は接続されていません"));
            return;
        }
        let ok = audio.set_default(&id);
        self.refresh_audio();
        if !ok {
            self.show_footer("出力先を切り替えられませんでした (LaunchPanel.log を参照)");
        }
    }
}
