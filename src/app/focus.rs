//! 表示中の前面化と自動非表示: 前面化に失敗した時のやり直し・最前面化、フォーカス喪失と見張り。

use super::*;

const RETRY_INTERVAL_MS: u32 = 120;
const MAX_RETRIES: u32 = 3;
/// 復帰直後のフォーカス遷移を「フォーカス喪失」と誤判定しないための猶予
const RESTORE_GRACE: Duration = Duration::from_millis(400);

/// 表示してからの前面化の経過。
pub(super) struct Focus {
    pub shown_at: Instant,
    /// 復帰直後の猶予中に前面を奪われた。猶予の終わりに取り戻す
    pub reclaim_focus: bool,
    /// 表示してから一度でもアクティブになったか
    pub activated: bool,
    /// 前面化に失敗した時の前面ウィンドウ。アクティブになるまでは、前面がこれのままなら隠さない
    /// (管理者権限のアプリが前面の時など。出た瞬間に消えないように)
    pub fg_baseline: isize,
    pub retries: u32,
    /// 前面化に失敗したので最前面に置いている
    pub topmost: bool,
}

impl Default for Focus {
    fn default() -> Self {
        Self {
            shown_at: Instant::now(),
            reclaim_focus: false,
            activated: false,
            fg_baseline: 0,
            retries: 0,
            topmost: false,
        }
    }
}

impl App {
    /// 前面化できなかった。最前面に置いて見えるようにし、何回かやり直す。
    /// `baseline` が前面のままの間は見張りでも隠さない (クリックすれば普通に使える)。
    pub(super) fn foreground_failed(&mut self, baseline: HWND) {
        self.focus.activated = false;
        self.focus.fg_baseline = baseline.0 as isize;
        self.focus.retries = 0;
        self.set_topmost(true);
        self.set_timer(TIMER_RETRY, RETRY_INTERVAL_MS);
    }

    pub(super) fn retry_foreground(&mut self) {
        if self.focus.activated || !self.is_visible() {
            return;
        }
        self.focus.retries += 1;
        if foreground::force_foreground(self.hwnd) {
            crate::log::write(&format!(
                "前面化をやり直して成功 ({} 回目)",
                self.focus.retries
            ));
            self.set_topmost(false);
        } else if self.focus.retries < MAX_RETRIES {
            self.set_timer(TIMER_RETRY, RETRY_INTERVAL_MS);
        } else {
            crate::log::write(&format!(
                "前面化できないため、最前面に表示してクリックを待つ (前面={})",
                // SAFETY: 前面ウィンドウの参照
                window_label(unsafe { GetForegroundWindow() })
            ));
        }
    }

    /// 前面化に失敗した間だけ最前面に置く (自分のウィンドウの Z 順は前面化の制限を受けない)。
    pub(super) fn set_topmost(&mut self, on: bool) {
        if self.focus.topmost == on {
            return;
        }
        self.focus.topmost = on;
        // SAFETY: 自分のウィンドウの Z 順の変更
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(if on { HWND_TOPMOST } else { HWND_NOTOPMOST }),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    /// 表示中の見張り。前面が他のアプリになっていれば隠す。
    /// フォーカス喪失の通知 (WM_ACTIVATE) を、メニューやダイアログの表示中・リサイズ中・
    /// 前面化の失敗などで取りこぼしても、ここで回収する。
    pub(super) fn watch(&mut self) {
        if self.exiting || !self.is_visible() {
            self.kill_timer(TIMER_WATCH);
            return;
        }
        if self.keeps_shown()
            || self.pointer.press.is_some()
            || self.pointer.drag.is_some()
            || self.focus.reclaim_focus
            || self.focus.shown_at.elapsed() < RESTORE_GRACE * 2
        {
            return;
        }
        // SAFETY: 前面ウィンドウの参照
        let fg = unsafe { GetForegroundWindow() };
        // 切り替えの途中 (前面なし) と、自分のプロセスの窓 (ダイアログ・メニュー) は除く
        if fg.is_invalid() || is_own_window(fg) {
            return;
        }
        if !self.focus.activated && fg.0 as isize == self.focus.fg_baseline {
            return;
        }
        self.hide(&format!("見張り: 前面が他のアプリ ({})", window_label(fg)));
    }

    /// ピン留め中・ダイアログ表示中でなく、前面でもなければ非表示にする。
    pub(super) fn auto_hide(&mut self) {
        if self.keeps_shown() || !self.is_visible() {
            return;
        }
        let elapsed = self.focus.shown_at.elapsed();
        if elapsed < RESTORE_GRACE {
            // 復帰直後のフォーカス遷移 (デスクトップのダブルクリックを Explorer が後から処理して
            // 前面を取り返す等) はフォーカス喪失と見なさない。猶予の終わりに前面を取り戻す
            crate::log::debug(&format!(
                "復帰直後に非アクティブ化 ({} ms)。猶予後に前面を取り戻す",
                elapsed.as_millis()
            ));
            self.focus.reclaim_focus = true;
            self.set_timer(
                TIMER_GRACE,
                (RESTORE_GRACE - elapsed).as_millis() as u32 + 1,
            );
            return;
        }
        if std::mem::take(&mut self.focus.reclaim_focus) {
            // SAFETY: 前面ウィンドウの参照と前面化
            unsafe {
                let fg = GetForegroundWindow();
                if fg != self.hwnd {
                    let ok = foreground::force_foreground(self.hwnd);
                    crate::log::write(&format!(
                        "復帰直後に前面を奪われたので取り戻す: {} (前面={})",
                        if ok { "成功" } else { "失敗" },
                        window_label(fg)
                    ));
                    if !ok {
                        self.foreground_failed(fg);
                    }
                }
            }
            return;
        }
        // SAFETY: 前面ウィンドウの参照
        let fg = unsafe { GetForegroundWindow() };
        if fg == self.hwnd {
            return;
        }
        self.hide(&format!("フォーカス喪失 (前面={})", window_label(fg)));
    }
}
