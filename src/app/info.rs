//! 上部の情報エリア (時計・CPU・GPU・ドライブ): 収集の開始・停止、配置、毎秒の更新。

use super::*;
use crate::config::DashboardSettings;
use crate::monitor::{Monitor, Stats};

/// 情報エリアを置いてもアイテム領域にこれだけ残らない高さでは、情報エリアを出さない
const MIN_LAUNCHER_H: f32 = 56.0;

/// 情報エリアの状態。
pub(super) struct InfoArea {
    /// 収集 (表示しない設定なら None) と、描画に使う最新の写し
    pub monitor: Option<Monitor>,
    pub stats: Stats,
    pub dash: layout::Dash,
    /// Hi-Fi スキンの情報エリアの配置
    pub hifi_dash: layout::HiFiDash,
    /// 情報エリアの高さ (出さない時は 0)
    pub height: f32,
}

impl InfoArea {
    pub fn new(monitor: Option<Monitor>) -> Self {
        Self {
            monitor,
            stats: Stats::default(),
            dash: layout::dashboard(0.0, 0),
            hifi_dash: layout::hifi_dashboard(0.0, 1),
            height: 0.0,
        }
    }

    /// 設定に合わせて収集を始める・止める・表示するドライブを変える。
    pub fn apply_settings(&mut self, d: &DashboardSettings) {
        match (&self.monitor, d.enabled) {
            (None, true) => self.monitor = Some(Monitor::start(d.drives.clone())),
            (Some(_), false) => {
                self.monitor = None;
                self.stats = Stats::default();
            }
            (Some(m), true) => m.set_drives(d.drives.clone()),
            (None, false) => {}
        }
    }

    /// 幅 `width` と、上下の帯を除いた高さ `room` から配置と高さを決める。
    /// アイテム領域が残らなければ出さない (高さ 0)。
    pub fn arrange(&mut self, width: f32, room: f32, hifi: bool) {
        let height = if hifi {
            // Hi-Fi: 時計・CPU・GPU (取れれば)・ドライブ (あれば) の表示窓を横に並べる
            let windows =
                2 + self.stats.gpu.is_some() as usize + (self.stats.drive_slots > 0) as usize;
            self.hifi_dash = layout::hifi_dashboard(width, windows);
            self.hifi_dash.height
        } else {
            self.dash = layout::dashboard(width, self.stats.drive_slots);
            self.dash.height
        };
        self.height = if room - height >= MIN_LAUNCHER_H {
            height
        } else {
            0.0
        };
    }

    /// 最新の値を取り直す。項目数 (ドライブの増減・GPU の有無) が変わったら true。
    pub fn refresh(&mut self) -> bool {
        let Some(monitor) = &self.monitor else {
            return false;
        };
        let stats = monitor.snapshot();
        let shape_changed = stats.drive_slots != self.stats.drive_slots
            || stats.gpu.is_some() != self.stats.gpu.is_some();
        self.stats = stats;
        shape_changed
    }
}

impl App {
    /// 情報エリアの位置 (上部の帯の下)。
    pub(super) fn info_rect(&self) -> Rect {
        Rect::new(0.0, TOP_BAR, self.width, self.info.height)
    }

    /// 情報エリアの配置と高さを、幅・項目数から決める。高さが足りなければ出さない。
    pub(super) fn update_dash(&mut self) {
        if self.info.monitor.is_none() || self.simple {
            self.info.height = 0.0;
            return;
        }
        let hifi = self.hifi();
        self.info
            .arrange(self.width, self.height - TOP_BAR - FOOTER, hifi);
    }

    /// 情報エリアの値を取り直して描き、次の秒の変わり目に再び呼ばれるようにする。
    /// 項目数 (ドライブの増減・GPU の有無) が変われば並べ直す。
    pub(super) fn tick_dashboard(&mut self) {
        // シンプルモードでは描かない (収集は続けるので、元の表示に戻すとすぐ履歴が見える)
        if self.simple || self.info.monitor.is_none() {
            self.kill_timer(TIMER_CLOCK);
            return;
        }
        if self.info.refresh() {
            self.relayout(self.pointer.drag.is_some());
        }
        // SAFETY: 出力専用の呼び出し
        let ms = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() }.wMilliseconds;
        self.set_timer(TIMER_CLOCK, 1000 - ms.min(999) as u32 + 15);
        self.invalidate();
    }
}
