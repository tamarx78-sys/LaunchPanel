//! メインウィンドウ。状態・レイアウト・描画・入力処理・アニメーション。
//!
//! 座標は特記しない限りクライアント領域の DIP。アイテムの位置は「コンテンツ座標」
//! (1 ページ目のアイテム領域の左上原点。複数ページの時はアイテムを横に長い 1 本の帯として並べる) で持ち、
//! 描画時に表示中の横位置 (`view_x`) を引く。
//! アニメーションは描画のたびに目標値へ指数的に近づけ、動いている間だけ次のフレームを要求する。

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateDIBSection, DIB_RGB_COLORS, DeleteObject, HBITMAP,
    HGDIOBJ, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MonitorFromRect,
    ValidateRect,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::Shell::HDROP;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use crate::config::{
    BUTTON_COLORS, ButtonShape, Config, Item, MIN_INNER_SIZE, Rgb, Settings, Store,
};
use crate::platform::icon::Pixels;
use crate::platform::shell::{self, ShellEvent};
use crate::platform::wide::to_wide;
use crate::platform::{desktop, foreground, shadow, window};
use crate::render::{CachedBitmap, Gfx, Rect, TextStyle};
use crate::services::IconLoader;
use crate::{items, layout};

// ───────────── 定数 ─────────────

pub const WM_APP_SHOW: u32 = WM_APP + 10;
pub const WM_APP_SHELL: u32 = WM_APP + 11;
pub const WM_APP_ICON: u32 = WM_APP + 12;
pub const WM_APP_DESKTOP: u32 = WM_APP + 13;
/// Ctrl を押しながらのデスクトップのダブルクリック (シンプルモードで表示)
pub const WM_APP_DESKTOP_SIMPLE: u32 = WM_APP + 18;
/// オーディオ出力の変更通知 (既定の出力先・接続状態)
pub const WM_APP_AUDIO: u32 = WM_APP + 17;

const TIMER_GRACE: usize = 1;
const TIMER_FOOTER: usize = 2;
/// 表示中だけ動かす見張り (フォーカス喪失の通知を取りこぼしても隠せるように)
const TIMER_WATCH: usize = 3;
/// 前面化に失敗した時のやり直し
const TIMER_RETRY: usize = 4;
/// ドラッグ中にアイテム領域の左右端で止まった時のページ送り
const TIMER_DWELL: usize = 5;
const DWELL_MS: u32 = 450;
/// 情報エリアの更新 (表示中だけ、毎秒ちょうどに)
const TIMER_CLOCK: usize = 6;
/// 情報エリアを置いてもアイテム領域にこれだけ残らない高さでは、情報エリアを出さない
const MIN_LAUNCHER_H: f32 = 56.0;
const WATCH_INTERVAL_MS: u32 = 500;
const RETRY_INTERVAL_MS: u32 = 120;
const MAX_RETRIES: u32 = 3;

const TOP_BAR: f32 = 40.0;
const FOOTER: f32 = 40.0;
const PAD: f32 = 6.0;
const BUTTON_H: f32 = 36.0;
const ROW_H: f32 = BUTTON_H + 4.0;
const ICON: f32 = 20.0;
/// 正方形ボタンの周りの余白 (ボタンどうしの間隔はこの 2 倍)
const TILE_PAD: f32 = 4.0;
const EDGE: f32 = 6.0;
const CORNER: f32 = 28.0;
const DRAG_THRESHOLD: f32 = 6.0;
/// ドラッグ中にページを送るアイテム領域の左右端の幅
const DWELL_MARGIN: f32 = 24.0;
/// ページ切替 (矢印・ページの点) の帯の高さ。複数ページの時だけアイテム領域の下に置く
const PAGER_H: f32 = 24.0;
/// スワイプでページを送る距離 (ウィンドウ幅に対する割合) と、素早く払った時の距離・時間
const SWIPE_RATIO: f32 = 0.2;
const FLICK_DISTANCE: f32 = 30.0;
const FLICK_TIME: Duration = Duration::from_millis(300);
/// ホイールでページを送った後、次の送りを受け付けるまでの間 (連続入力でページを飛ばさない)
const WHEEL_COOLDOWN: Duration = Duration::from_millis(280);
/// 復帰直後のフォーカス遷移を「フォーカス喪失」と誤判定しないための猶予
const RESTORE_GRACE: Duration = Duration::from_millis(400);
/// 位置とスクロールのアニメーションの時定数 (秒)。約 4 倍の時間でほぼ収束する
const MOVE_TAU: f32 = 0.045;
/// ページ切替のスライドの時定数 (約 180 ms で収束)
const PAGE_TAU: f32 = 0.045;
const FALLBACK_ICON_ID: u64 = 0;
const FOOTER_HINT: &str = "ドラッグ＆ドロップで追加できます";

const DIR_LEFT: u8 = 1;
const DIR_TOP: u8 = 2;
const DIR_RIGHT: u8 = 4;
const DIR_BOTTOM: u8 = 8;

// ───────────── 状態 ─────────────

struct Entry {
    id: u64,
    item: Item,
    icon: Option<Pixels>,
    icon_failed: bool,
    bitmap: CachedBitmap,
    /// 現在の描画位置と目標位置 (コンテンツ座標)
    pos: (f32, f32),
    target: (f32, f32),
    width: f32,
}

#[derive(Clone, Copy, PartialEq)]
enum Hit {
    None,
    Resize(u8),
    Caption,
    Gear,
    Pin,
    Item(u64),
    /// 上部の情報エリア (左右のドラッグでページ切替)
    Info,
    /// 下部の出力先の切り替え (0 = A、1 = B)
    Audio(usize),
    /// 出力先が未設定の時の「設定する」
    AudioSetup,
    /// アイテム領域のアイテムがない所 (左右のドラッグでページ切替)
    Background,
    PagePrev,
    PageNext,
    PageDot(usize),
}

/// 背景を左右にドラッグしてページを切り替える操作。
struct Swipe {
    start_x: f32,
    start_view: f32,
    started: Instant,
    /// しきい値を超えて動かした (超えなければ何もしない)
    moved: bool,
}

struct Press {
    id: u64,
    start: (f32, f32),
    /// ボタン内で掴んだ位置
    grab: (f32, f32),
}

struct Drag {
    id: u64,
    order: Vec<u64>,
    pointer: (f32, f32),
    grab: (f32, f32),
}

/// 1 マスの寸法 (ボタンの形と列幅で決まる)。
#[derive(Clone, Copy)]
struct Cell {
    /// マスの左上からボタンの左上まで
    pad_x: f32,
    pad_y: f32,
    button_h: f32,
    row_h: f32,
}

impl Cell {
    /// 横長ボタン (従来の寸法)
    const WIDE: Self = Self {
        pad_x: PAD,
        pad_y: 0.0,
        button_h: BUTTON_H,
        row_h: ROW_H,
    };

    /// 列幅 `column_w` に対するマスの寸法。正方形はボタンの高さを幅に揃える。
    fn of(shape: ButtonShape, column_w: f32) -> Self {
        match shape {
            ButtonShape::Wide => Self::WIDE,
            ButtonShape::Square => {
                let side = (column_w - TILE_PAD * 2.0).max(1.0);
                Self {
                    pad_x: TILE_PAD,
                    pad_y: TILE_PAD,
                    button_h: side,
                    row_h: side + TILE_PAD * 2.0,
                }
            }
        }
    }
}

struct ResizeOp {
    dir: u8,
    cursor: POINT,
    rect: RECT,
}

pub struct App {
    hwnd: HWND,
    store: Store,
    settings: Settings,
    entries: Vec<Entry>,
    next_id: u64,
    gfx: Gfx,
    icons: IconLoader,
    fallback: Option<Pixels>,
    fallback_bitmap: CachedBitmap,
    backdrop: crate::appearance::BackdropView,
    /// 設定画面で試し表示中の背景 (無ければ保存済みの設定)
    preview_look: Option<crate::appearance::Look>,

    width: f32,
    height: f32,
    slots: Vec<(u64, Rect)>,
    cell: Cell,
    /// 1 ページの件数・ページ数・表示中のページ
    per_page: usize,
    pages: usize,
    page: usize,
    /// 表示列数・1 列の幅・1 列の行数・帯全体の列数 (ページの位置を決める)
    columns: usize,
    column_w: f32,
    rows: usize,
    total_columns: usize,
    /// 表示中の横位置 (コンテンツ座標) と目標 ([`App::page_x`])
    view_x: f32,
    view_target: f32,
    swipe: Option<Swipe>,
    wheel_acc: i32,
    last_flip: Instant,
    /// ドラッグ中に止まっている端 (-1 = 左、1 = 右、0 = なし)
    dwell: i32,
    animate_moves: bool,
    last_frame: Instant,

    hover: Hit,
    tracking_leave: bool,
    press: Option<Press>,
    drag: Option<Drag>,
    resize: Option<ResizeOp>,

    pinned: bool,
    modal: u32,
    settings_open: bool,
    shown_at: Instant,
    /// 復帰直後の猶予中に前面を奪われた。猶予の終わりに取り戻す
    reclaim_focus: bool,
    /// 表示してから一度でもアクティブになったか
    activated: bool,
    /// 前面化に失敗した時の前面ウィンドウ。アクティブになるまでは、前面がこれのままなら隠さない
    /// (管理者権限のアプリが前面の時など。出た瞬間に消えないように)
    fg_baseline: isize,
    retries: u32,
    /// 前面化に失敗したので最前面に置いている
    topmost: bool,
    exiting: bool,
    footer: Option<String>,
    /// アイコンを取得している画素サイズ (ボタンの形と DPI で決まる)
    icon_px: i32,
    /// 起動時に要求したアイコンのうち、まだ届いていない件数 (揃ったら所要時間をログへ書いて None)
    startup_icons: Option<usize>,
    /// 情報エリアの収集 (表示しない設定なら None) と、描画に使う最新の写し
    monitor: Option<crate::monitor::Monitor>,
    stats: crate::monitor::Stats,
    dash: layout::Dash,
    /// Hi-Fi スキンの情報エリアの配置
    hifi_dash: layout::HiFiDash,
    /// 情報エリアの高さ (出さない時は 0)
    info_h: f32,
    /// オーディオ出力の切り替え (表示しない設定なら None) と、表示用の状態
    audio: Option<crate::platform::audio::Audio>,
    audio_current: Option<String>,
    audio_available: [bool; 2],
    audio_names: [String; 2],
    /// シンプルモード (v2.3.0 相当の表示)。Ctrl を押しながらデスクトップをダブルクリックして
    /// 呼び出した時だけ。保存した設定は変えず、次に別の方法で呼び出すと元の表示に戻る
    simple: bool,
}

impl App {
    pub fn new(hwnd: HWND, store: Store, config: Config) -> windows::core::Result<Box<Self>> {
        let gfx = Gfx::new()?;
        let icon_px = icon_px_for(hwnd, config.settings.window.button_shape);
        let icons = IconLoader::new(hwnd, WM_APP_ICON);
        // 情報エリアの履歴は表示前から集め始める
        let d = &config.settings.dashboard;
        let monitor = d
            .enabled
            .then(|| crate::monitor::Monitor::start(d.drives.clone()));
        // 取得失敗時のアイコンは LaunchPanel 自身のアイコン
        if let Ok(exe) = std::env::current_exe() {
            icons.request(FALLBACK_ICON_ID, &exe.to_string_lossy(), icon_px);
        }
        let mut app = Box::new(Self {
            hwnd,
            store,
            settings: config.settings,
            entries: Vec::new(),
            next_id: FALLBACK_ICON_ID + 1,
            gfx,
            icons,
            fallback: None,
            fallback_bitmap: None,
            backdrop: Default::default(),
            preview_look: None,
            width: 0.0,
            height: 0.0,
            slots: Vec::new(),
            cell: Cell::WIDE,
            per_page: 1,
            pages: 1,
            page: 0,
            columns: 1,
            column_w: 0.0,
            rows: 1,
            total_columns: 0,
            view_x: 0.0,
            view_target: 0.0,
            swipe: None,
            wheel_acc: 0,
            last_flip: Instant::now(),
            dwell: 0,
            animate_moves: false,
            last_frame: Instant::now(),
            hover: Hit::None,
            tracking_leave: false,
            press: None,
            drag: None,
            resize: None,
            pinned: false,
            modal: 0,
            settings_open: false,
            shown_at: Instant::now(),
            reclaim_focus: false,
            activated: false,
            fg_baseline: 0,
            retries: 0,
            topmost: false,
            exiting: false,
            footer: None,
            icon_px,
            // 全アイテム + 取得失敗時のアイコン
            startup_icons: Some(config.items.len() + 1),
            monitor,
            stats: Default::default(),
            dash: layout::dashboard(0.0, 0),
            hifi_dash: layout::hifi_dashboard(0.0, 1),
            info_h: 0.0,
            audio: None,
            audio_current: None,
            audio_available: [false; 2],
            audio_names: Default::default(),
            simple: false,
        });
        for item in config.items {
            app.push_entry(item);
        }
        Ok(app)
    }

    fn push_entry(&mut self, item: Item) {
        let id = self.next_id;
        self.next_id += 1;
        self.icons.request(id, &item.path, self.icon_px);
        self.entries.push(Entry {
            id,
            item,
            icon: None,
            icon_failed: false,
            bitmap: None,
            pos: (0.0, 0.0),
            target: (0.0, 0.0),
            width: 0.0,
        });
    }

    fn scale(&self) -> f32 {
        window::scale(self.hwnd)
    }

    // ───────────── 起動・表示 ─────────────

    /// 枠なしの外観・影・初期サイズ・トレイなどを整える。
    pub fn start(&mut self) {
        let hwnd = self.hwnd;
        // SAFETY: 自分のウィンドウへの設定
        unsafe {
            let corner = DWMWCP_DONOTROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &corner as *const _ as *const _,
                size_of_val(&corner) as u32,
            );
            windows::Win32::UI::Shell::DragAcceptFiles(hwnd, true);
            // タッチの操作を OS のジェスチャー (パン等) にせず、マウスの操作として受け取る
            // (指でのアイテム移動とページのスワイプを、マウスと同じ処理で扱うため)
            use windows::Win32::UI::Input::Touch::{
                GESTURECONFIG, GESTURECONFIG_ID, SetGestureConfig,
            };
            let block_all = GESTURECONFIG {
                dwID: GESTURECONFIG_ID(0),
                dwWant: 0,
                dwBlock: 1, // GC_ALLGESTURES
            };
            let _ = SetGestureConfig(hwnd, 0, &[block_all], size_of::<GESTURECONFIG>() as u32);
        }
        self.place_initially();
        self.apply_shadow();
        self.apply_audio();
        self.apply_look();

        let h = &self.settings.hotkey;
        let modifiers =
            (h.ctrl as u32 * 2) | (h.alt as u32) | (h.shift as u32 * 4) | (h.win as u32 * 8);
        if !shell::start(on_shell_event, modifiers, h.key) {
            crate::log::write(&format!(
                "ホットキーの登録に失敗しました: {modifiers:#x}+{} (他のアプリが使用中の可能性があります)",
                h.key
            ));
        }
        if self.settings.desktop_double_click && !desktop::start(on_desktop_double_click) {
            crate::log::write("デスクトップのダブルクリック監視を開始できませんでした。");
        }
        self.show("起動");
        if let Some(ms) = crate::log::since_process_start_ms() {
            crate::log::write(&format!(
                "起動時間: プロセス開始から表示まで {ms} ms ({} 件、アイコン {} px)",
                self.entries.len(),
                self.icon_px
            ));
        }
    }

    /// 保存済みの内側サイズで、プライマリモニターの作業領域中央に置く。
    fn place_initially(&mut self) {
        let scale = self.scale() as f64;
        let w = (self.settings.window.effective_inner_width() * scale).round() as i32;
        let h = (self.settings.window.effective_inner_height() * scale).round() as i32;
        let area = window::work_area_at(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let x = area.left + ((area.right - area.left - w) / 2).max(0);
        let y = area.top + ((area.bottom - area.top - h) / 2).max(0);
        // SAFETY: 自分のウィンドウの移動
        let _ = unsafe { SetWindowPos(self.hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE) };
    }

    fn apply_shadow(&self) {
        let w = &self.settings.window;
        shadow::set_window_shadow(self.hwnd, w.shadow, w.shadow_opacity);
    }

    /// 従来の位置で復帰し、前面化して入力フォーカスを得る。`reason` は診断ログ用の呼び出し元。
    pub fn show(&mut self, reason: &str) {
        self.show_mode(reason, false);
    }

    /// 表示する。`simple` ならシンプルモード、そうでなければ設定どおりの表示にしてから出す。
    fn show_mode(&mut self, reason: &str, simple: bool) {
        self.set_simple(simple);
        self.ensure_on_screen();
        if !self.settings.window.remember_page {
            // 呼び出し時は 1 ページ目から (スライドさせずに切り替える)
            self.page = 0;
            self.view_target = 0.0;
            self.view_x = 0.0;
        }
        self.shown_at = Instant::now();
        self.reclaim_focus = false;
        self.activated = false;
        // SAFETY: 前面ウィンドウの参照と自分のウィンドウの表示
        let (before, ok) = unsafe {
            let before = GetForegroundWindow();
            let cmd = if foreground::simulate_failure() {
                SW_SHOWNOACTIVATE
            } else {
                SW_SHOW
            };
            let _ = ShowWindow(self.hwnd, cmd);
            (before, foreground::force_foreground(self.hwnd))
        };
        crate::log::write(&format!(
            "表示 ({reason}): 前面化{} (直前の前面={})",
            if ok { "成功" } else { "失敗" },
            window_label(before)
        ));
        if ok {
            self.set_topmost(false);
        } else {
            self.foreground_failed(before);
        }
        self.set_timer(TIMER_WATCH, WATCH_INTERVAL_MS);
        self.tick_dashboard();
        self.invalidate();
    }

    /// 前面化できなかった。最前面に置いて見えるようにし、何回かやり直す。
    /// `baseline` が前面のままの間は見張りでも隠さない (クリックすれば普通に使える)。
    fn foreground_failed(&mut self, baseline: HWND) {
        self.activated = false;
        self.fg_baseline = baseline.0 as isize;
        self.retries = 0;
        self.set_topmost(true);
        self.set_timer(TIMER_RETRY, RETRY_INTERVAL_MS);
    }

    fn retry_foreground(&mut self) {
        if self.activated || !self.is_visible() {
            return;
        }
        self.retries += 1;
        if foreground::force_foreground(self.hwnd) {
            crate::log::write(&format!("前面化をやり直して成功 ({} 回目)", self.retries));
            self.set_topmost(false);
        } else if self.retries < MAX_RETRIES {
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
    fn set_topmost(&mut self, on: bool) {
        if self.topmost == on {
            return;
        }
        self.topmost = on;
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

    /// ウィンドウがどのモニターの作業領域にもほとんど入っていなければ (モニターを外した、
    /// 画面構成が変わった等)、最も近いモニターの作業領域へ収める。
    fn ensure_on_screen(&mut self) {
        let rc = self.window_rect();
        // SAFETY: モニターの検索のみ
        let area = window::work_area(unsafe { MonitorFromRect(&rc, MONITOR_DEFAULTTONEAREST) });
        let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
        let visible_w = rc.right.min(area.right) - rc.left.max(area.left);
        let visible_h = rc.bottom.min(area.bottom) - rc.top.max(area.top);
        if visible_w >= w.min(120) && visible_h >= h.min(60) {
            return;
        }
        let (x, y) = window::clamp_into(rc.left, rc.top, w, h, area);
        crate::log::write(&format!(
            "画面外にあったため移動: ({}, {}) → ({x}, {y})",
            rc.left, rc.top
        ));
        window::move_to(self.hwnd, x, y);
    }

    /// ウィンドウの矩形 (物理スクリーン座標)。
    fn window_rect(&self) -> RECT {
        let mut rc = RECT::default();
        // SAFETY: 自分のウィンドウの矩形取得
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut rc);
        }
        rc
    }

    /// 表示中の見張り。前面が他のアプリになっていれば隠す。
    /// フォーカス喪失の通知 (WM_ACTIVATE) を、メニューやダイアログの表示中・リサイズ中・
    /// 前面化の失敗などで取りこぼしても、ここで回収する。
    fn watch(&mut self) {
        if self.exiting || !self.is_visible() {
            self.kill_timer(TIMER_WATCH);
            return;
        }
        if self.keeps_shown()
            || self.press.is_some()
            || self.drag.is_some()
            || self.reclaim_focus
            || self.shown_at.elapsed() < RESTORE_GRACE * 2
        {
            return;
        }
        // SAFETY: 前面ウィンドウの参照
        let fg = unsafe { GetForegroundWindow() };
        // 切り替えの途中 (前面なし) と、自分のプロセスの窓 (ダイアログ・メニュー) は除く
        if fg.is_invalid() || is_own_window(fg) {
            return;
        }
        if !self.activated && fg.0 as isize == self.fg_baseline {
            return;
        }
        self.hide(&format!("見張り: 前面が他のアプリ ({})", window_label(fg)));
    }

    /// デスクトップのダブルクリック位置 (物理座標) へ左上を合わせて復帰する。
    /// 非表示のまま移動してから表示するので、以前の位置は見えない。
    /// `simple` なら (Ctrl を押しながらのダブルクリック) シンプルモードで表示する。
    fn show_at(&mut self, x: i32, y: i32, simple: bool) {
        crate::log::debug(&format!("デスクトップのダブルクリックで復帰: ({x}, {y})"));
        let rc = self.window_rect();
        let area = window::work_area_at(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let (x, y) = window::clamp_into(x, y, rc.right - rc.left, rc.bottom - rc.top, area);
        window::move_to(self.hwnd, x, y);
        if simple {
            self.show_mode("Ctrl + デスクトップのダブルクリック (シンプルモード)", true);
        } else {
            self.show_mode("デスクトップのダブルクリック", false);
        }
    }

    /// シンプルモード (v2.3.0 相当: 横長のボタン、情報エリア・出力先の切り替えなし) の切り替え。
    /// 保存した設定は変えず、表示に使う値だけを差し替えて並べ直す (アニメーションなし)。
    fn set_simple(&mut self, simple: bool) {
        if self.simple == simple {
            return;
        }
        self.simple = simple;
        // シンプルモードは標準のスキンで表示する (保存した設定のスキンは変えない)
        self.apply_skin();
        self.relayout(false);
    }

    /// 表示に使うスキンを決める (シンプルモードでは標準、そうでなければ設定どおり)。
    fn apply_skin(&self) {
        if self.simple {
            crate::skin::set(crate::skin::default_id());
        } else {
            crate::skin::set(&self.settings.skin);
        }
        self.invalidate();
    }

    /// Hi-Fi (アルミ) スキンで描いているか。
    fn hifi(&self) -> bool {
        crate::skin::palette().style == crate::skin::Style::HiFi
    }

    /// いま表示に使うボタンの形 (シンプルモードでは横長)。
    fn shape(&self) -> ButtonShape {
        if self.simple {
            ButtonShape::Wide
        } else {
            self.settings.window.button_shape
        }
    }

    /// いま表示に使う 1 列の幅 (シンプルモードでは横長の列幅)。
    fn column_width(&self) -> f64 {
        if self.simple {
            self.settings.window.width
        } else {
            self.settings.window.column_width()
        }
    }

    fn hide(&mut self, reason: &str) {
        crate::log::write(&format!("非表示 ({reason})"));
        self.set_topmost(false);
        self.kill_timer(TIMER_WATCH);
        self.kill_timer(TIMER_RETRY);
        // 非表示の間は描かない (収集は別のスレッドで続く)
        self.kill_timer(TIMER_CLOCK);
        // SAFETY: 自分のウィンドウの非表示
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    fn is_visible(&self) -> bool {
        // SAFETY: ウィンドウ状態の参照
        unsafe { IsWindowVisible(self.hwnd) }.as_bool()
    }

    /// 自動非表示しない状態 (ピン留め中・ダイアログやメニューの表示中・リサイズ中・終了処理中)。
    fn keeps_shown(&self) -> bool {
        self.pinned || self.exiting || self.modal > 0 || self.resize.is_some()
    }

    fn set_timer(&self, id: usize, ms: u32) {
        // SAFETY: 自分のウィンドウのタイマー設定
        unsafe { SetTimer(Some(self.hwnd), id, ms, None) };
    }

    fn kill_timer(&self, id: usize) {
        // SAFETY: 自分のウィンドウのタイマー停止
        unsafe {
            let _ = KillTimer(Some(self.hwnd), id);
        }
    }

    /// ピン留め中・ダイアログ表示中でなく、前面でもなければ非表示にする。
    fn auto_hide(&mut self) {
        if self.keeps_shown() || !self.is_visible() {
            return;
        }
        let elapsed = self.shown_at.elapsed();
        if elapsed < RESTORE_GRACE {
            // 復帰直後のフォーカス遷移 (デスクトップのダブルクリックを Explorer が後から処理して
            // 前面を取り返す等) はフォーカス喪失と見なさない。猶予の終わりに前面を取り戻す
            crate::log::debug(&format!(
                "復帰直後に非アクティブ化 ({} ms)。猶予後に前面を取り戻す",
                elapsed.as_millis()
            ));
            self.reclaim_focus = true;
            self.set_timer(
                TIMER_GRACE,
                (RESTORE_GRACE - elapsed).as_millis() as u32 + 1,
            );
            return;
        }
        if std::mem::take(&mut self.reclaim_focus) {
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

    fn exit(&mut self) {
        self.exiting = true;
        desktop::stop();
        shell::stop();
        // SAFETY: 自分のウィンドウの破棄
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }

    // ───────────── レイアウト ─────────────

    fn invalidate(&self) {
        // SAFETY: 再描画要求
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    /// アイテム領域の上端 (上部の帯と情報エリアの下)。
    fn items_top(&self) -> f32 {
        TOP_BAR + self.info_h
    }

    /// 上部の帯・情報エリア・下部の帯を除いた高さ (ページ切替の帯を含む)。
    fn body_height(&self) -> f32 {
        (self.height - self.items_top() - FOOTER).max(0.0)
    }

    fn info_rect(&self) -> Rect {
        Rect::new(0.0, TOP_BAR, self.width, self.info_h)
    }

    /// 情報エリアの配置と高さを、幅・項目数から決める。高さが足りなければ出さない。
    fn update_dash(&mut self) {
        if self.monitor.is_none() || self.simple {
            self.info_h = 0.0;
            return;
        }
        let height = if self.hifi() {
            // Hi-Fi: 時計・CPU・GPU (取れれば)・ドライブ (あれば) の表示窓を横に並べる
            let windows =
                2 + self.stats.gpu.is_some() as usize + (self.stats.drive_slots > 0) as usize;
            self.hifi_dash = layout::hifi_dashboard(self.width, windows);
            self.hifi_dash.height
        } else {
            self.dash = layout::dashboard(self.width, self.stats.drive_slots);
            self.dash.height
        };
        let room = self.height - TOP_BAR - FOOTER;
        self.info_h = if room - height >= MIN_LAUNCHER_H {
            height
        } else {
            0.0
        };
    }

    /// 情報エリアの値を取り直して描き、次の秒の変わり目に再び呼ばれるようにする。
    /// 項目数 (ドライブの増減・GPU の有無) が変われば並べ直す。
    fn tick_dashboard(&mut self) {
        // シンプルモードでは描かない (収集は続けるので、元の表示に戻すとすぐ履歴が見える)
        let Some(monitor) = self.monitor.as_ref().filter(|_| !self.simple) else {
            self.kill_timer(TIMER_CLOCK);
            return;
        };
        let stats = monitor.snapshot();
        let shape_changed = stats.drive_slots != self.stats.drive_slots
            || stats.gpu.is_some() != self.stats.gpu.is_some();
        self.stats = stats;
        if shape_changed {
            self.relayout(self.drag.is_some());
        }
        // SAFETY: 出力専用の呼び出し
        let ms = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() }.wMilliseconds;
        self.set_timer(TIMER_CLOCK, 1000 - ms.min(999) as u32 + 15);
        self.invalidate();
    }

    /// アイテムを並べる領域。複数ページの時は下端からページ切替の帯を除く。
    fn item_area(&self) -> Rect {
        let pager = if self.pages > 1 { PAGER_H } else { 0.0 };
        Rect::new(
            0.0,
            self.items_top(),
            self.width,
            (self.body_height() - pager).max(0.0),
        )
    }

    fn pager_rect(&self) -> Rect {
        Rect::new(
            0.0,
            self.items_top() + self.body_height() - PAGER_H,
            self.width,
            PAGER_H,
        )
    }

    fn column_count(&self) -> usize {
        layout::column_count(self.width as f64, self.column_width(), self.entries.len())
    }

    /// 現在の幅から列数を決め、左列の上から下へ、次に右の列へ配置する。
    /// `animate` が false なら目標位置へ即座に移す (リサイズなど)。
    fn relayout(&mut self, animate: bool) {
        if self.width <= 0.0 {
            return;
        }
        self.update_dash();
        let order: Vec<u64> = match &self.drag {
            Some(d) => d.order.clone(),
            None => self.entries.iter().map(|e| e.id).collect(),
        };
        let columns = self.column_count();
        let column_w = self.width / columns as f32;
        let cell = Cell::of(self.shape(), column_w);
        self.cell = cell;
        let body = self.body_height();
        let (per_page, pages) = layout::paginate(
            order.len(),
            columns,
            body,
            body - PAGER_H,
            cell.row_h,
            cell.pad_y + cell.button_h,
        );
        let rows = (per_page / columns).max(1);
        // 並びが変わったら (リサイズなど)、表示中の左端にあったアイテムが見えるページへ
        let anchor = self.first_visible_index();
        let regrid = (per_page, columns) != (self.per_page, self.columns);
        self.per_page = per_page;
        self.pages = pages;
        self.columns = columns;
        self.column_w = column_w;
        self.rows = rows;
        self.total_columns = layout::total_columns(order.len(), rows);
        self.page = if regrid {
            layout::page_of_column(anchor / rows, columns, pages)
        } else {
            self.page.min(pages - 1)
        };
        let cells = layout::strip_cells(order.len(), columns, rows, pages > 1);
        self.slots.clear();
        for (&id, &(c, r)) in order.iter().zip(&cells) {
            let (x, y) = (c as f32 * column_w, r as f32 * cell.row_h);
            let target = (x + cell.pad_x, y + cell.pad_y);
            if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
                e.target = target;
                e.width = (column_w - cell.pad_x * 2.0).max(0.0);
                if !animate {
                    e.pos = target;
                }
            }
            self.slots.push((id, Rect::new(x, y, column_w, cell.row_h)));
        }
        if self.swipe.as_ref().is_none_or(|s| !s.moved) {
            self.view_target = self.page_x(self.page);
        }
        if !animate {
            self.view_x = self.view_target;
        }
        self.animate_moves = animate;
        self.invalidate();
    }

    // ───────────── オーディオ出力 ─────────────

    /// 設定に合わせて出力先の監視を始める・止める。
    fn apply_audio(&mut self) {
        let enabled = self.settings.audio.enabled;
        if enabled && self.audio.is_none() {
            self.audio = crate::platform::audio::Audio::new(self.hwnd, WM_APP_AUDIO);
            if self.audio.is_none() {
                crate::log::write("オーディオ出力の一覧を取得できません");
            }
        } else if !enabled {
            self.audio = None;
        }
        self.refresh_audio();
    }

    /// いまの既定の出力先と、各切り替え先の接続状態・表示名を読み直す
    /// (Windows 側での変更・切り替えの失敗のどちらでも、表示を実際の状態に合わせる)。
    fn refresh_audio(&mut self) {
        let Some(audio) = &self.audio else {
            self.audio_current = None;
            return;
        };
        self.audio_current = audio.default_output();
        for (i, d) in self.settings.audio.devices.iter().enumerate() {
            self.audio_available[i] = audio.is_available(&d.id);
            self.audio_names[i] = if !d.name.is_empty() {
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
    fn audio_configured(&self) -> bool {
        self.settings.audio.devices.iter().any(|d| !d.id.is_empty())
    }

    /// 下部の出力先の切り替えの配置 (「OUTPUT」の位置と、各ボタン)。表示しない時は None。
    /// 未設定の時はボタンを 1 つ (設定を開く) だけ返す。
    fn audio_parts(&self) -> Option<(Rect, Vec<(Hit, Rect)>)> {
        if self.simple {
            return None;
        }
        self.audio.as_ref()?;
        let gfx = &self.gfx;
        let (h, y) = (24.0, self.height - 8.0 - 24.0);
        let label_w = 62.0;
        let names: Vec<(Hit, String)> = if self.audio_configured() {
            (0..2)
                .filter(|&i| !self.settings.audio.devices[i].id.is_empty())
                .map(|i| (Hit::Audio(i), self.audio_names[i].clone()))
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
    fn switch_audio(&mut self, i: usize) {
        let Some(audio) = &self.audio else { return };
        let devices = &self.settings.audio.devices;
        let current = self.audio_current.as_deref();
        let other = 1 - i;
        let target = if current == Some(devices[i].id.as_str()) && !devices[other].id.is_empty() {
            other
        } else {
            i
        };
        let (id, name) = (devices[target].id.clone(), self.audio_names[target].clone());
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

    // ───────────── ページ ─────────────

    /// `page` へ切り替える (範囲外は端のページ)。スライドは描画のたびに進める。
    fn go_page(&mut self, page: isize) {
        if (self.view_target - self.view_x).abs() <= 0.3 && !self.animate_moves {
            // 止まっていた所から動き始める。前回の描画からの経過時間で 1 フレーム目が
            // 大きく跳ばないよう、時刻を取り直す
            self.last_frame = Instant::now();
        }
        self.page = page.clamp(0, self.pages as isize - 1) as usize;
        self.view_target = self.page_x(self.page);
        self.invalidate();
    }

    /// `page` を表示する時の横位置 (コンテンツ座標)。最後のページは残りの列の分だけ進む。
    fn page_x(&self, page: usize) -> f32 {
        layout::page_offset(page, self.columns, self.total_columns) as f32 * self.column_w
    }

    /// 表示中のページの左上にあるアイテムの配列上の位置。
    fn first_visible_index(&self) -> usize {
        if self.pages <= 1 {
            return 0;
        }
        layout::page_offset(self.page, self.columns, self.total_columns) * self.rows
    }

    /// `index` 番目のアイテムがあるページへ切り替える。
    fn go_page_of(&mut self, index: usize) {
        if self.pages > 1 {
            let column = index / self.rows.max(1);
            self.go_page(layout::page_of_column(column, self.columns, self.pages) as isize);
        }
    }

    /// ページ切替の帯の部品 (前へ・次へ・各ページの点)。点が収まらない時は点を省き、番号を描く。
    fn pager_parts(&self) -> (Rect, Rect, Option<Vec<Rect>>) {
        let bar = self.pager_rect();
        let (arrow_w, dot_w) = (30.0, 14.0);
        let dots_w = self.pages as f32 * dot_w;
        let fits = dots_w + (arrow_w + 8.0) * 2.0 <= bar.w - 16.0;
        let middle_w = if fits { dots_w } else { 64.0 };
        let left = (bar.w - middle_w) / 2.0;
        let prev = Rect::new(left - 8.0 - arrow_w, bar.y + 2.0, arrow_w, bar.h - 4.0);
        let next = Rect::new(left + middle_w + 8.0, bar.y + 2.0, arrow_w, bar.h - 4.0);
        let dots = fits.then(|| {
            (0..self.pages)
                .map(|i| Rect::new(left + i as f32 * dot_w, bar.y, dot_w, bar.h))
                .collect()
        });
        (prev, next, dots)
    }

    // ───────────── ヒットテスト ─────────────

    fn gear_rect(&self) -> Rect {
        Rect::new(self.width - 8.0 - 30.0 - 4.0 - 30.0, 6.0, 30.0, 28.0)
    }

    fn pin_rect(&self) -> Rect {
        Rect::new(self.width - 8.0 - 30.0, 6.0, 30.0, 28.0)
    }

    fn hit(&self, x: f32, y: f32) -> Hit {
        let (w, h) = (self.width, self.height);
        let (on_left, on_right, on_top, on_bottom) =
            (x < EDGE, x >= w - EDGE, y < EDGE, y >= h - EDGE);
        if on_left || on_right || on_top || on_bottom {
            // 端の帯の上では、角から CORNER 以内を斜め方向として扱う (角は辺より広く掴める)
            let (near_left, near_right, near_top, near_bottom) =
                (x < CORNER, x >= w - CORNER, y < CORNER, y >= h - CORNER);
            let horizontal_edge = on_top || on_bottom;
            let vertical_edge = on_left || on_right;
            let mut dir = 0;
            if on_left || horizontal_edge && near_left {
                dir |= DIR_LEFT;
            }
            if on_right || horizontal_edge && near_right {
                dir |= DIR_RIGHT;
            }
            if on_top || vertical_edge && near_top {
                dir |= DIR_TOP;
            }
            if on_bottom || vertical_edge && near_bottom {
                dir |= DIR_BOTTOM;
            }
            return Hit::Resize(dir);
        }
        if y < TOP_BAR {
            if self.gear_rect().contains(x, y) {
                return Hit::Gear;
            }
            if self.pin_rect().contains(x, y) {
                return Hit::Pin;
            }
            return Hit::Caption;
        }
        if y >= self.height - FOOTER
            && let Some((_, buttons)) = self.audio_parts()
            && self.footer.is_none()
            && let Some((hit, _)) = buttons.iter().find(|(_, r)| r.contains(x, y))
        {
            return *hit;
        }
        if self.info_h > 0.0 && self.info_rect().contains(x, y) {
            return Hit::Info;
        }
        if self.pages > 1 && self.pager_rect().contains(x, y) {
            let (prev, next, dots) = self.pager_parts();
            if prev.contains(x, y) {
                return Hit::PagePrev;
            }
            if next.contains(x, y) {
                return Hit::PageNext;
            }
            if let Some(i) = dots.and_then(|d| d.iter().position(|r| r.contains(x, y))) {
                return Hit::PageDot(i);
            }
            return Hit::Background;
        }
        if self.item_area().contains(x, y) {
            let (cx, cy) = (x + self.view_x, y - self.items_top());
            for e in &self.entries {
                if Rect::new(e.target.0, e.target.1, e.width, self.cell.button_h).contains(cx, cy) {
                    return Hit::Item(e.id);
                }
            }
            return Hit::Background;
        }
        Hit::None
    }

    fn entry(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    // ───────────── 入力 ─────────────

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        if self.resize.is_some() {
            self.update_resize();
            return;
        }
        if self.swipe.is_some() {
            self.update_swipe(x);
            return;
        }
        if let Some(p) = &self.press
            && self.drag.is_none()
            && ((x - p.start.0).abs() >= DRAG_THRESHOLD || (y - p.start.1).abs() >= DRAG_THRESHOLD)
        {
            self.drag = Some(Drag {
                id: p.id,
                order: self.entries.iter().map(|e| e.id).collect(),
                pointer: (x, y),
                grab: p.grab,
            });
            self.hover = Hit::None;
        }
        if self.drag.is_some() {
            self.update_drag(x, y);
            return;
        }

        if !self.tracking_leave {
            self.tracking_leave = window::track_leave(self.hwnd);
        }
        let hit = match self.hit(x, y) {
            h @ (Hit::Item(_)
            | Hit::Gear
            | Hit::Pin
            | Hit::PagePrev
            | Hit::PageNext
            | Hit::PageDot(_)
            | Hit::Audio(_)
            | Hit::AudioSetup) => h,
            _ => Hit::None,
        };
        if hit != self.hover {
            self.hover = hit;
            self.invalidate();
        }
    }

    fn on_left_down(&mut self, x: f32, y: f32) {
        match self.hit(x, y) {
            Hit::Resize(dir) => {
                let mut cursor = POINT::default();
                let mut rect = RECT::default();
                // SAFETY: カーソル位置と自分のウィンドウ矩形の取得、マウスキャプチャ
                unsafe {
                    let _ = GetCursorPos(&mut cursor);
                    let _ = GetWindowRect(self.hwnd, &mut rect);
                    SetCapture(self.hwnd);
                }
                self.resize = Some(ResizeOp { dir, cursor, rect });
            }
            Hit::Caption => {
                // システムの移動ループに任せる (滑らかで、モニターをまたいでも DPI が正しく扱われる)
                // SAFETY: 自分のウィンドウへのメッセージ送信
                unsafe {
                    let _ = ReleaseCapture();
                    SendMessageW(
                        self.hwnd,
                        WM_NCLBUTTONDOWN,
                        Some(WPARAM(HTCAPTION as usize)),
                        Some(LPARAM(0)),
                    );
                }
            }
            Hit::Item(id) => {
                let Some(e) = self.entry(id) else { return };
                let grab = (
                    x - (e.pos.0 - self.view_x),
                    y - (self.items_top() + e.pos.1),
                );
                self.press = Some(Press {
                    id,
                    start: (x, y),
                    grab,
                });
                // SAFETY: マウスキャプチャ
                unsafe { SetCapture(self.hwnd) };
            }
            Hit::Background | Hit::Info if self.pages > 1 => {
                self.swipe = Some(Swipe {
                    start_x: x,
                    start_view: self.view_x,
                    started: Instant::now(),
                    moved: false,
                });
                // SAFETY: マウスキャプチャ
                unsafe { SetCapture(self.hwnd) };
            }
            _ => {}
        }
    }

    fn on_left_up(&mut self, x: f32, y: f32) {
        if let Some(op) = self.resize.take() {
            // SAFETY: キャプチャ解放
            unsafe {
                let _ = ReleaseCapture();
            }
            self.finish_resize(op.dir);
            return;
        }
        if self.drag.is_some() {
            self.finish_drag();
            // SAFETY: キャプチャ解放
            unsafe {
                let _ = ReleaseCapture();
            }
            return;
        }
        if self.swipe.is_some() {
            self.finish_swipe(x);
            // SAFETY: キャプチャ解放
            unsafe {
                let _ = ReleaseCapture();
            }
            return;
        }
        if let Some(p) = self.press.take() {
            // SAFETY: キャプチャ解放
            unsafe {
                let _ = ReleaseCapture();
            }
            if self.hit(x, y) == Hit::Item(p.id)
                && let Some(e) = self.entry(p.id)
            {
                let path = e.item.path.clone();
                let name = e.item.name.clone();
                if !crate::services::launch(self.hwnd, &path) {
                    self.show_footer(&format!("起動できません: {name}"));
                }
            }
            return;
        }
        match self.hit(x, y) {
            Hit::Pin => {
                self.pinned = !self.pinned;
                self.invalidate();
            }
            Hit::Gear | Hit::AudioSetup => self.open_settings(),
            Hit::Audio(i) => self.switch_audio(i),
            Hit::PagePrev => self.go_page(self.page as isize - 1),
            Hit::PageNext => self.go_page(self.page as isize + 1),
            Hit::PageDot(i) => self.go_page(i as isize),
            _ => {}
        }
    }

    /// キャプチャを失った (別ウィンドウの割込みなど) 場合は、操作をその時点で終える。
    fn on_capture_lost(&mut self) {
        if let Some(op) = self.resize.take() {
            self.finish_resize(op.dir);
        }
        if self.drag.is_some() {
            self.finish_drag();
        }
        if self.swipe.take().is_some() {
            self.go_page(self.page as isize);
        }
        self.press = None;
    }

    /// ホイール 1 ノッチで 1 ページ送る。`forward` が正なら次のページ (下・右回し)。
    /// 細かい量で届く入力 (タッチパッド) は 1 ノッチ分たまってから送り、送った直後の入力は捨てる。
    fn on_wheel(&mut self, forward: i32) {
        if self.pages <= 1 || self.drag.is_some() || self.swipe.is_some() {
            return;
        }
        if self.last_flip.elapsed() < WHEEL_COOLDOWN {
            self.wheel_acc = 0;
            return;
        }
        self.wheel_acc += forward;
        if self.wheel_acc.abs() >= 120 {
            let step = self.wheel_acc.signum() as isize;
            self.wheel_acc = 0;
            self.last_flip = Instant::now();
            self.go_page(self.page as isize + step);
        }
    }

    // ───────────── スワイプ ─────────────

    fn update_swipe(&mut self, x: f32) {
        let max = self.page_x(self.pages - 1);
        let Some(s) = &mut self.swipe else { return };
        let dx = x - s.start_x;
        if !s.moved && dx.abs() < DRAG_THRESHOLD {
            return;
        }
        s.moved = true;
        let mut v = s.start_view - dx;
        // 最初と最後のページの外は抵抗を付けて少しだけ動かす
        if v < 0.0 {
            v *= 0.3;
        } else if v > max {
            v = max + (v - max) * 0.3;
        }
        self.view_x = v;
        self.view_target = v;
        self.invalidate();
    }

    /// 指を離した時、十分動かしたか素早く払っていれば隣のページへ、そうでなければ元のページへ戻す。
    fn finish_swipe(&mut self, x: f32) {
        let Some(s) = self.swipe.take() else { return };
        if !s.moved {
            return;
        }
        let dx = x - s.start_x;
        let flick = s.started.elapsed() < FLICK_TIME && dx.abs() >= FLICK_DISTANCE;
        let step = if flick || dx.abs() >= self.width * SWIPE_RATIO {
            -dx.signum() as isize
        } else {
            0
        };
        self.go_page(self.page as isize + step);
    }

    fn on_right_up(&mut self, x: f32, y: f32) {
        let Hit::Item(id) = self.hit(x, y) else {
            return;
        };
        let Some(index) = self.entries.iter().position(|e| e.id == id) else {
            return;
        };
        let last = self.entries.len() - 1;
        let current_color = self.entries[index].item.color;
        let swatch_px = (16.0 * self.scale()).round() as i32;
        let mut pt = POINT::default();
        let mut swatches = Vec::new();
        // SAFETY: メニューと色見本のビットマップは関数内で生成・破棄する
        let cmd = unsafe {
            let Ok(menu) = CreatePopupMenu() else { return };
            let _ = AppendMenuW(menu, MF_STRING, 1, w!("編集..."));
            let _ = AppendMenuW(menu, MF_STRING, 2, w!("削除"));
            // ボタンの色 (標準 + グループの色)。色見本付きで、今の色に印を付ける
            if let Ok(colors) = CreatePopupMenu() {
                for i in 0..BUTTON_COLORS {
                    // 色見本が印の欄に描かれてチェックが見えないので、今の色は名前に印を付ける
                    let label = to_wide(&if i == current_color {
                        format!("{}  ✓", color_label(i))
                    } else {
                        color_label(i)
                    });
                    let bitmap = menu_swatch(self.settings.item_button.color(i), swatch_px);
                    swatches.extend(bitmap);
                    let info = MENUITEMINFOW {
                        cbSize: size_of::<MENUITEMINFOW>() as u32,
                        fMask: MIIM_ID | MIIM_STRING | MIIM_FTYPE | MIIM_STATE | MIIM_BITMAP,
                        fType: MFT_RADIOCHECK,
                        fState: if i == current_color {
                            MFS_CHECKED
                        } else {
                            MFS_UNCHECKED
                        },
                        wID: COLOR_COMMAND + i as u32,
                        dwTypeData: windows::core::PWSTR(label.as_ptr() as *mut _),
                        hbmpItem: bitmap.unwrap_or_default(),
                        ..Default::default()
                    };
                    let _ = InsertMenuItemW(colors, i as u32, true, &info);
                }
                let _ = AppendMenuW(menu, MF_POPUP, colors.0 as usize, w!("ボタンの色"));
            }
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(
                menu,
                MF_STRING | if index == 0 { MF_GRAYED } else { MF_ENABLED },
                3,
                w!("上へ移動"),
            );
            let _ = AppendMenuW(
                menu,
                MF_STRING | if index == last { MF_GRAYED } else { MF_ENABLED },
                4,
                w!("下へ移動"),
            );
            let _ = GetCursorPos(&mut pt);
            self.modal += 1;
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                None,
                self.hwnd,
                None,
            );
            self.modal -= 1;
            let _ = DestroyMenu(menu);
            for b in swatches {
                let _ = DeleteObject(HGDIOBJ(b.0));
            }
            cmd.0
        };
        match cmd {
            1 => self.open_edit(id),
            2 => self.delete_item(id),
            c if (COLOR_COMMAND as i32..COLOR_COMMAND as i32 + BUTTON_COLORS as i32)
                .contains(&c) =>
            {
                self.entries[index].item.color = (c - COLOR_COMMAND as i32) as usize;
                self.save();
                self.invalidate();
            }
            3 | 4 if items::move_by(&mut self.entries, index, if cmd == 3 { -1 } else { 1 }) => {
                self.save();
                self.relayout(true);
            }
            _ => {}
        }
    }

    fn delete_item(&mut self, id: u64) {
        let Some(e) = self.entry(id) else { return };
        let text = to_wide(&format!(
            "「{}」を削除しますか？\n\n{}",
            e.item.name, e.item.path
        ));
        self.modal += 1;
        // SAFETY: 文字列は呼び出し中有効
        let answer = unsafe {
            MessageBoxW(
                Some(self.hwnd),
                PCWSTR(text.as_ptr()),
                w!("アイテムの削除"),
                MB_OKCANCEL | MB_ICONQUESTION,
            )
        };
        self.modal -= 1;
        if answer == IDOK {
            self.entries.retain(|e| e.id != id);
            self.save();
            self.relayout(true);
        }
    }

    fn on_drop_files(&mut self, hdrop: HDROP) {
        let paths = window::dropped_files(hdrop);
        let mut list: Vec<Item> = self.entries.iter().map(|e| e.item.clone()).collect();
        let before = list.len();
        if items::add_paths(&mut list, paths) == 0 {
            self.show_footer("既に登録済みです");
            return;
        }
        for item in list.into_iter().skip(before) {
            self.push_entry(item);
        }
        self.save();
        self.relayout(false);
        // 追加したアイテムが見えるページへ
        self.go_page_of(before);
    }

    // ───────────── ドラッグ並び替え ─────────────

    fn update_drag(&mut self, x: f32, y: f32) {
        let area = self.item_area();
        let Some(drag) = &mut self.drag else { return };
        drag.pointer = (x, y);

        // アイテム領域の左右端でしばらく止まると隣のページへ送る
        let edge = if self.pages <= 1 || y < area.y || y >= area.y + area.h {
            0
        } else if x < area.x + DWELL_MARGIN {
            -1
        } else if x >= area.x + area.w - DWELL_MARGIN {
            1
        } else {
            0
        };
        if edge != self.dwell {
            self.dwell = edge;
            if edge == 0 {
                self.kill_timer(TIMER_DWELL);
            } else {
                self.set_timer(TIMER_DWELL, DWELL_MS);
            }
        }

        // 対象ボタンの上半分なら前、下半分なら後へ挿入 (スライド中も行き先のページで判定する)
        if !area.contains(x, y) {
            self.invalidate();
            return;
        }
        let (cx, cy) = (x + self.view_target, y - self.items_top());
        if let Some(&(target, slot)) = self.slots.iter().find(|(_, r)| r.contains(cx, cy)) {
            let drag = self.drag.as_mut().unwrap();
            if target != drag.id {
                let after = cy >= slot.y + slot.h / 2.0;
                let order = items::reorder(&drag.order, drag.id, target, after);
                if order != drag.order {
                    drag.order = order;
                    self.relayout(true);
                }
            }
        }
        self.invalidate();
    }

    /// ドラッグ中に左右端で止まっていたら隣のページへ送り、止まり続ける間は繰り返す。
    fn on_dwell(&mut self) {
        let Some(pointer) = self.drag.as_ref().map(|d| d.pointer) else {
            self.dwell = 0;
            return;
        };
        let target = self.page as isize + self.dwell as isize;
        if self.dwell == 0 || target < 0 || target >= self.pages as isize {
            return;
        }
        self.go_page(target);
        self.set_timer(TIMER_DWELL, DWELL_MS);
        self.update_drag(pointer.0, pointer.1);
    }

    /// 左ボタンを離した時点の順序を確定して保存する。掴んでいたボタンは
    /// 追従表示の位置から新しい場所へ滑らかに収まる。
    fn finish_drag(&mut self) {
        let Some(drag) = self.drag.take() else { return };
        self.press = None;
        self.dwell = 0;
        self.kill_timer(TIMER_DWELL);
        let changed = drag.order != self.entries.iter().map(|e| e.id).collect::<Vec<_>>();
        let floating = (
            drag.pointer.0 - drag.grab.0 + self.view_x,
            drag.pointer.1 - drag.grab.1 - self.items_top(),
        );
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == drag.id) {
            e.pos = floating;
        }
        if changed {
            self.entries.sort_by_key(|e| {
                drag.order
                    .iter()
                    .position(|&id| id == e.id)
                    .unwrap_or(usize::MAX)
            });
            self.save();
        }
        self.relayout(true);
    }

    // ───────────── リサイズ ─────────────

    fn update_resize(&mut self) {
        let Some(op) = &self.resize else { return };
        let mut cursor = POINT::default();
        // SAFETY: カーソル位置の取得
        if unsafe { GetCursorPos(&mut cursor) }.is_err() {
            return;
        }
        let (dx, dy) = (cursor.x - op.cursor.x, cursor.y - op.cursor.y);
        let min = (MIN_INNER_SIZE as f32 * self.scale()).ceil() as i32;
        let r = op.rect;
        let (mut x, mut y, mut w, mut h) = (r.left, r.top, r.right - r.left, r.bottom - r.top);
        if op.dir & DIR_LEFT != 0 {
            w = (r.right - r.left - dx).max(min);
            x = r.right - w;
        } else if op.dir & DIR_RIGHT != 0 {
            w = (r.right - r.left + dx).max(min);
        }
        if op.dir & DIR_TOP != 0 {
            h = (r.bottom - r.top - dy).max(min);
            y = r.bottom - h;
        } else if op.dir & DIR_BOTTOM != 0 {
            h = (r.bottom - r.top + dy).max(min);
        }
        // SAFETY: 自分のウィンドウの移動・リサイズ (WM_SIZE で再レイアウトと描画が行われる)
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        self.paint();
    }

    /// 利用者のリサイズ完了時だけ、幅を列単位へスナップして内側サイズを保存する。
    fn finish_resize(&mut self, dir: u8) {
        let scale = self.scale() as f64;
        let mut rc = RECT::default();
        // SAFETY: 自分のウィンドウ矩形の取得
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut rc);
        }
        let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
        let column = self.column_width();
        let columns = layout::column_count(w as f64 / scale, column, self.entries.len());
        let target_dip = layout::snapped_width(columns, column);
        let target_px = (target_dip * scale).round() as i32;
        if target_px != w {
            // 左辺で操作した場合は右端を固定してスナップする
            let x = if dir & DIR_LEFT != 0 {
                rc.right - target_px
            } else {
                rc.left
            };
            // SAFETY: 自分のウィンドウのリサイズ
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    x,
                    rc.top,
                    target_px,
                    h,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
        self.settings.window.inner_width = Some(target_dip);
        self.settings.window.inner_height =
            Some(((h as f64 / scale) * 100.0).round() / 100.0).map(|v| v.max(MIN_INNER_SIZE));
        self.save();
    }

    // ───────────── 編集ダイアログ ─────────────

    fn open_edit(&mut self, id: u64) {
        let Some(e) = self.entry(id) else { return };
        if crate::edit::open(self.hwnd, id, &e.item, &self.settings.item_button) {
            // 編集中は本体を自動非表示にしない
            self.modal += 1;
        }
    }

    fn on_edit_closed(&mut self, ok: bool) {
        self.modal = self.modal.saturating_sub(1);
        let Some(r) = crate::edit::take_result().filter(|_| ok) else {
            return;
        };
        let Some(e) = self.entries.iter_mut().find(|e| e.id == r.id) else {
            return;
        };
        let path_changed = e.item.path != r.path;
        e.item.name = r.name;
        e.item.path = r.path;
        e.item.color = r.color;
        if path_changed {
            // パスが変わったらアイコンを取り直す
            e.icon = None;
            e.icon_failed = false;
            e.bitmap = None;
            self.icons.request(e.id, &e.item.path, self.icon_px);
        }
        self.save();
        self.invalidate();
    }

    // ───────────── 設定画面 ─────────────

    /// 設定画面を開く。既に開いていれば何もしない。
    fn open_settings(&mut self) {
        if self.settings_open {
            return;
        }
        self.settings_open =
            crate::settings::open(self.hwnd, &self.settings, self.fallback.as_ref());
        if self.settings_open {
            // 設定画面を操作している間は本体を自動非表示にしない
            self.modal += 1;
        }
    }

    fn on_settings_closed(&mut self, ok: bool) {
        self.settings_open = false;
        self.modal = self.modal.saturating_sub(1);
        match crate::settings::take_result().filter(|_| ok) {
            Some(new) => self.apply_settings(new),
            // キャンセル: 試し表示した影・背景・スキンを保存済みの値へ戻す
            None => {
                self.apply_skin();
                self.preview_look = None;
                self.apply_look();
                self.apply_shadow();
            }
        }
    }

    fn apply_settings(&mut self, new: Settings) {
        let old = std::mem::replace(&mut self.settings, new);
        let scale = self.scale() as f64;
        let (old_column, new_column) = (
            old.window.column_width(),
            self.settings.window.column_width(),
        );
        let shape_changed = old.window.button_shape != self.settings.window.button_shape;
        if shape_changed || old_column != new_column {
            let width = if shape_changed {
                // ボタンの形を変えた時は、ウィンドウ幅をなるべく保って新しい列幅でスナップする
                // (横長と正方形では列幅が大きく違うので、列数を保つとウィンドウが大きく伸縮する)
                let n = self.entries.len();
                layout::snapped_width(
                    layout::column_count(self.width as f64, new_column, n),
                    new_column,
                )
            } else {
                // 現在の列数を維持したまま、新しい列幅に合わせてウィンドウ幅を変える
                layout::width_for_column_width_change(
                    self.width as f64,
                    old_column,
                    new_column,
                    self.entries.len(),
                )
            };
            self.settings.window.inner_width = Some(width);
            self.settings
                .window
                .inner_height
                .get_or_insert((self.height as f64 * 100.0).round() / 100.0);
            let mut rc = RECT::default();
            // SAFETY: 自分のウィンドウのリサイズ
            unsafe {
                let _ = GetWindowRect(self.hwnd, &mut rc);
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    0,
                    0,
                    (width * scale).round() as i32,
                    rc.bottom - rc.top,
                    SWP_NOZORDER | SWP_NOMOVE | SWP_NOACTIVATE,
                );
            }
        }
        self.apply_skin();
        self.preview_look = None;
        self.apply_look();
        self.apply_shadow();
        if shape_changed {
            self.reload_icons();
        }
        if old.dashboard != self.settings.dashboard {
            let d = &self.settings.dashboard;
            match (&self.monitor, d.enabled) {
                (None, true) => {
                    self.monitor = Some(crate::monitor::Monitor::start(d.drives.clone()))
                }
                (Some(_), false) => {
                    self.monitor = None;
                    self.stats = Default::default();
                }
                (Some(m), true) => m.set_drives(d.drives.clone()),
                (None, false) => {}
            }
        }
        if old.audio != self.settings.audio {
            self.apply_audio();
        }
        if old.desktop_double_click != self.settings.desktop_double_click {
            if self.settings.desktop_double_click {
                if !desktop::start(on_desktop_double_click) {
                    crate::log::write("デスクトップのダブルクリック監視を開始できませんでした。");
                }
            } else {
                desktop::stop();
            }
        }
        self.save();
        self.relayout(false);
        // 情報エリアを出した・消した時は、すぐに描き直して毎秒の更新を始める・止める
        self.tick_dashboard();
        if old.hotkey != self.settings.hotkey {
            self.show_footer("ホットキーの変更は次回起動時に有効になります");
        }
    }

    // ───────────── 保存・通知 ─────────────

    fn save(&mut self) {
        let config = Config {
            settings: self.settings.clone(),
            items: self.entries.iter().map(|e| e.item.clone()).collect(),
        };
        if !self.store.save(&config) {
            self.show_footer("設定を保存できませんでした (LaunchPanel.log を参照)");
        }
    }

    fn show_footer(&mut self, message: &str) {
        self.footer = Some(message.to_owned());
        self.set_timer(TIMER_FOOTER, 4000);
        self.invalidate();
    }

    /// ボタンの形に合う大きさでアイコンを取り直す。届くまでは今のアイコンを拡大縮小して使う。
    fn reload_icons(&mut self) {
        let px = icon_px_for(self.hwnd, self.settings.window.button_shape);
        if px == self.icon_px {
            return;
        }
        self.icon_px = px;
        if let Ok(exe) = std::env::current_exe() {
            self.icons
                .request(FALLBACK_ICON_ID, &exe.to_string_lossy(), px);
        }
        for e in &self.entries {
            self.icons.request(e.id, &e.item.path, px);
        }
    }

    fn on_icons(&mut self) {
        for (id, pixels) in self.icons.drain() {
            if let Some(n) = &mut self.startup_icons {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    self.startup_icons = None;
                    if let Some(ms) = crate::log::since_process_start_ms() {
                        crate::log::write(&format!(
                            "起動時間: プロセス開始からアイコンが揃うまで {ms} ms"
                        ));
                    }
                }
            }
            if id == FALLBACK_ICON_ID {
                self.fallback = pixels;
                self.fallback_bitmap = None;
            } else if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
                e.icon_failed = pixels.is_none();
                e.icon = pixels;
                e.bitmap = None;
            }
        }
        self.invalidate();
    }

    // ───────────── 描画 ─────────────

    /// 位置とスクロールを目標へ近づける。まだ動いていれば true。
    fn step_animation(&mut self) -> bool {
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
            if !moving && self.drag.is_none() {
                self.animate_moves = false;
            }
        }
        let dv = self.view_target - self.view_x;
        if dv.abs() > 0.3 {
            self.view_x += dv * (1.0 - (-dt / PAGE_TAU).exp());
            moving = true;
        } else {
            self.view_x = self.view_target;
        }
        moving || self.drag.is_some()
    }

    pub fn paint(&mut self) {
        if self.gfx.ensure_target(self.hwnd).is_err() {
            return;
        }
        let animating = self.step_animation();
        self.refresh_bitmaps();

        let look = self.look();
        let full = Rect::new(0.0, 0.0, self.width, self.height);
        let hifi = self.hifi();
        self.gfx.begin(self.backdrop.clear_color());
        if hifi {
            // Hi-Fi: 背景の設定によらずアルミの地と上下の帯
            crate::hifi::backdrop(&self.gfx, full);
            crate::hifi::chrome(
                &self.gfx,
                self.width,
                self.height,
                TOP_BAR + self.info_h,
                self.height - FOOTER,
            );
        } else {
            self.backdrop.draw(&self.gfx, self.hwnd, &look, full);
        }
        let gfx = &self.gfx;
        let skin = crate::skin::palette();
        let overlay_text = skin.overlay_text;
        crate::ui::chrome_lines(gfx, self.width, TOP_BAR, self.height - FOOTER);

        // 上部: サイズと列数、設定、ピン留め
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
                crate::hifi::round_button(gfx, rect, self.hover == hit);
            } else {
                crate::ui::pill(gfx, rect, self.hover == hit);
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

        // 情報エリア
        if self.info_h > 0.0 {
            // SAFETY: 出力専用の呼び出し
            let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
            if hifi {
                crate::hifi::dashboard(gfx, self.info_rect(), &self.hifi_dash, &self.stats, &now);
            } else {
                crate::dashboard::draw(gfx, self.info_rect(), &self.dash, &self.stats, &now);
            }
        }

        // アイテム
        let area = self.item_area();
        gfx.push_clip(area);
        let dragging = self.drag.as_ref().map(|d| d.id);
        for e in &self.entries {
            let r = Rect::new(
                e.pos.0 - self.view_x,
                area.y + e.pos.1,
                e.width,
                self.cell.button_h,
            );
            if r.x + r.w < area.x || r.x > area.x + area.w {
                continue;
            }
            let faded = dragging == Some(e.id);
            let hovered = self.hover == Hit::Item(e.id) && !faded;
            self.draw_button(e, r, hovered, if faded { 0.35 } else { 1.0 });
        }
        gfx.pop_clip();
        if self.pages > 1 {
            self.draw_pager();
        }

        // 下部: 一時的なお知らせ、出力先の切り替え、または (切り替えを使わない時は従来どおり) 案内
        let selector = self.audio_parts();
        let message = match (&self.footer, &selector) {
            (Some(m), _) => Some(m.as_str()),
            (None, None) => Some(FOOTER_HINT),
            (None, Some(_)) => None,
        };
        if let Some(text) = message {
            let fw = (gfx.measure_small(text) + 16.0).min(self.width - 16.0);
            let fr = Rect::new((self.width - fw) / 2.0, self.height - 8.0 - 24.0, fw, 24.0);
            crate::ui::pill(gfx, fr, false);
            gfx.text(text, fr.inset(6.0, 0.0), overlay_text, TextStyle::Small);
        } else if let Some((label, buttons)) = &selector {
            let ids = &self.settings.audio.devices;
            let parts: Vec<crate::dashboard::OutputButton> = buttons
                .iter()
                .map(|(hit, r)| {
                    let (name, current, available) = match *hit {
                        Hit::Audio(i) => (
                            self.audio_names[i].as_str(),
                            self.audio_current.as_deref() == Some(ids[i].id.as_str()),
                            self.audio_available[i],
                        ),
                        _ => ("出力デバイスを設定...", false, true),
                    };
                    crate::dashboard::OutputButton {
                        rect: *r,
                        name,
                        current,
                        available,
                        hovered: self.hover == *hit,
                    }
                })
                .collect();
            crate::dashboard::output_selector(gfx, *label, &parts);
        }
        // 出力先の切り替えを使う時は、案内はアイテムが無い時だけアイテム領域の中央に出す
        if selector.is_some() && self.entries.is_empty() {
            let area = self.item_area();
            let fw = (gfx.measure_small(FOOTER_HINT) + 16.0).min(self.width - 16.0);
            let fr = Rect::new(
                (self.width - fw) / 2.0,
                area.y + (area.h - 24.0) / 2.0,
                fw,
                24.0,
            );
            crate::ui::pill(gfx, fr, false);
            gfx.text(
                FOOTER_HINT,
                fr.inset(6.0, 0.0),
                overlay_text,
                TextStyle::Small,
            );
        }

        // ドラッグ中のボタン (掴んだ位置関係を保ってカーソルへ追従)
        if let Some(d) = &self.drag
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
        crate::ui::scanlines(&self.gfx, full);
        self.gfx.end();

        if animating {
            self.invalidate();
        }
    }

    /// ページ切替の帯 (前へ・ページの点・次へ)。点が収まらない幅では「現在 / 全体」を描く。
    fn draw_pager(&self) {
        let gfx = &self.gfx;
        let skin = crate::skin::palette();
        let (prev, next, dots) = self.pager_parts();
        if self.hifi() {
            // Hi-Fi: 矢印と点を彫り込んだくぼみに収める
            crate::hifi::pager_well(
                gfx,
                Rect::new(
                    prev.x - 2.0,
                    prev.y - 1.0,
                    next.x + next.w - prev.x + 4.0,
                    prev.h + 2.0,
                ),
            );
        }
        for (r, hit, glyph, enabled) in [
            (prev, Hit::PagePrev, "\u{E76B}", self.page > 0),
            (next, Hit::PageNext, "\u{E76C}", self.page + 1 < self.pages),
        ] {
            if self.hover == hit && enabled {
                crate::ui::pill(gfx, r, true);
            }
            let color = if enabled {
                skin.overlay_text
            } else {
                skin.scrollbar.with_alpha(skin.scrollbar.3 * 0.5)
            };
            gfx.text(glyph, r, color, TextStyle::Glyph);
        }
        match dots {
            Some(dots) => {
                for (i, r) in dots.iter().enumerate() {
                    let current = i == self.page;
                    let d = if current || self.hover == Hit::PageDot(i) {
                        7.0
                    } else {
                        5.0
                    };
                    let dot = Rect::new(r.x + (r.w - d) / 2.0, r.y + (r.h - d) / 2.0, d, d);
                    let color = if current {
                        skin.overlay_text
                    } else {
                        skin.scrollbar
                    };
                    gfx.fill_round(dot, d / 2.0, color);
                }
            }
            None => {
                let text = format!("{} / {}", self.page + 1, self.pages);
                let left = prev.x + prev.w + 8.0;
                gfx.text(
                    &text,
                    Rect::new(left, prev.y, next.x - 8.0 - left, prev.h),
                    skin.overlay_text,
                    TextStyle::Small,
                );
            }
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
        draw(
            &self.gfx,
            r,
            &e.item.name,
            icon,
            &self.settings.item_button,
            e.item.color,
            hovered,
            opacity,
        );
    }

    /// レンダーターゲットの世代が変わったビットマップを作り直す。
    fn refresh_bitmaps(&mut self) {
        for e in &mut self.entries {
            self.gfx.refresh_bitmap(&mut e.bitmap, e.icon.as_ref());
        }
        self.gfx
            .refresh_bitmap(&mut self.fallback_bitmap, self.fallback.as_ref());
    }

    /// 現在の背景の描き方 (設定画面の試し表示中は編集中の値)。
    fn look(&self) -> crate::appearance::Look {
        self.preview_look
            .clone()
            .unwrap_or_else(|| crate::appearance::Look::of(&self.settings))
    }

    /// アクリルの有無を背景の設定に合わせ、描き直す。
    fn apply_look(&mut self) {
        let look = self.look();
        self.backdrop.update_mode(self.hwnd, &look);
        self.invalidate();
    }

    // ───────────── メッセージ ─────────────

    pub fn handle(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        let point = || window::point(self.hwnd, lparam);
        match msg {
            WM_PAINT => {
                // 先に領域を確定してから描く。アニメーション中は描画の中で次のフレームを
                // 要求する (InvalidateRect) ので、描いた後に確定するとその要求まで消えてしまい、
                // マウスを動かすまでアニメーションが止まる
                // SAFETY: 自分のウィンドウの更新領域の確定
                unsafe {
                    let _ = ValidateRect(Some(self.hwnd), None);
                }
                self.paint();
            }
            WM_ERASEBKGND => return Some(LRESULT(1)),
            WM_SIZE => {
                let (w, h) = window::client_size(lparam);
                self.gfx.resize(w, h);
                let s = self.scale();
                self.width = w as f32 / s;
                self.height = h as f32 / s;
                self.relayout(self.drag.is_some());
            }
            WM_DPICHANGED => {
                self.gfx.set_dpi((wparam.0 & 0xFFFF) as u32);
                // SAFETY: WM_DPICHANGED の lParam
                unsafe { window::apply_suggested_rect(self.hwnd, lparam) };
            }
            WM_SETCURSOR if (lparam.0 & 0xFFFF) as u32 == HTCLIENT => {
                let (x, y) = window::cursor(self.hwnd);
                let cursor = if self.drag.is_some() {
                    IDC_SIZEALL
                } else {
                    match self
                        .resize
                        .as_ref()
                        .map(|r| r.dir)
                        .map(Hit::Resize)
                        .unwrap_or(self.hit(x, y))
                    {
                        Hit::Resize(d) if d == DIR_LEFT || d == DIR_RIGHT => IDC_SIZEWE,
                        Hit::Resize(d) if d == DIR_TOP || d == DIR_BOTTOM => IDC_SIZENS,
                        Hit::Resize(d)
                            if d == DIR_LEFT | DIR_TOP || d == DIR_RIGHT | DIR_BOTTOM =>
                        {
                            IDC_SIZENWSE
                        }
                        Hit::Resize(_) => IDC_SIZENESW,
                        _ => IDC_ARROW,
                    }
                };
                window::set_cursor(cursor);
                return Some(LRESULT(1));
            }
            WM_MOUSEMOVE => {
                let (x, y) = point();
                self.on_mouse_move(x, y);
            }
            WM_MOUSELEAVE => {
                self.tracking_leave = false;
                if self.hover != Hit::None {
                    self.hover = Hit::None;
                    self.invalidate();
                }
            }
            WM_LBUTTONDOWN => {
                let (x, y) = point();
                self.on_left_down(x, y);
            }
            WM_LBUTTONUP => {
                let (x, y) = point();
                self.on_left_up(x, y);
            }
            WM_CAPTURECHANGED => self.on_capture_lost(),
            WM_RBUTTONUP => {
                let (x, y) = point();
                self.on_right_up(x, y);
            }
            // 縦のホイールは下へ回すと次のページ、横 (チルト・タッチパッド) は右で次のページ
            WM_MOUSEWHEEL => self.on_wheel(-(((wparam.0 >> 16) & 0xFFFF) as i16 as i32)),
            WM_MOUSEHWHEEL => self.on_wheel(((wparam.0 >> 16) & 0xFFFF) as i16 as i32),
            WM_DROPFILES => self.on_drop_files(HDROP(wparam.0 as *mut _)),
            WM_ACTIVATE => {
                crate::log::debug(&format!(
                    "WM_ACTIVATE {} (相手={}, 復帰から {} ms)",
                    wparam.0 & 0xFFFF,
                    window_label(HWND(lparam.0 as *mut _)),
                    self.shown_at.elapsed().as_millis()
                ));
                if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                    self.auto_hide();
                } else {
                    self.activated = true;
                    self.set_topmost(false);
                }
            }
            WM_TIMER if wparam.0 == TIMER_WATCH => self.watch(),
            WM_TIMER if wparam.0 == TIMER_CLOCK => {
                if self.is_visible() {
                    self.tick_dashboard();
                } else {
                    self.kill_timer(TIMER_CLOCK);
                }
            }
            WM_TIMER if wparam.0 == TIMER_DWELL => {
                self.kill_timer(TIMER_DWELL);
                self.on_dwell();
            }
            WM_TIMER => {
                // 見張り以外は 1 回限り
                self.kill_timer(wparam.0);
                match wparam.0 {
                    TIMER_GRACE => self.auto_hide(),
                    TIMER_RETRY => self.retry_foreground(),
                    TIMER_FOOTER => {
                        self.footer = None;
                        self.invalidate();
                    }
                    _ => {}
                }
            }
            WM_CLOSE => {
                if !self.exiting {
                    // 閉じる操作は終了ではなく非表示。ピン留めも解除する
                    self.pinned = false;
                    self.hide("閉じる操作");
                    return Some(LRESULT(0));
                }
            }
            WM_DESTROY => {
                // SAFETY: メッセージループの終了
                unsafe { PostQuitMessage(0) };
            }
            WM_APP_SHOW => self.show("二重起動"),
            WM_POWERBROADCAST => {
                // スリープからの復帰直後はマウスフックが外されやすいので付け直す
                // (PBT_APMRESUMESUSPEND = 7, PBT_APMRESUMEAUTOMATIC = 0x12)
                if matches!(wparam.0, 7 | 0x12) {
                    crate::log::write("スリープから復帰");
                    desktop::rehook();
                }
                return None;
            }
            WM_APP_ICON => self.on_icons(),
            WM_APP_AUDIO => self.refresh_audio(),
            WM_APP_DESKTOP => self.show_at(wparam.0 as i32, lparam.0 as i32, false),
            WM_APP_DESKTOP_SIMPLE => self.show_at(wparam.0 as i32, lparam.0 as i32, true),
            crate::settings::WM_APP_SETTINGS => self.on_settings_closed(wparam.0 == 1),
            crate::settings::WM_APP_PREVIEW => {
                self.preview_look = crate::settings::preview_look();
                self.apply_look();
            }
            WM_MOVE => {
                // 壁紙ぼかしはウィンドウの裏にあたる部分を描くので、動いたら描き直す
                if self.backdrop.follows_position(&self.look()) {
                    self.invalidate();
                }
            }
            WM_SETTINGCHANGE | WM_DISPLAYCHANGE => {
                // 壁紙やディスプレイ構成の変更 (SPI_SETDESKWALLPAPER = 0x14)
                if msg == WM_DISPLAYCHANGE || wparam.0 == 0x14 {
                    self.backdrop.invalidate_wallpaper();
                    self.invalidate();
                }
                return None;
            }
            crate::edit::WM_APP_EDIT => self.on_edit_closed(wparam.0 == 1),
            WM_APP_SHELL => match ShellEvent::from_wparam(wparam.0) {
                Some(ShellEvent::Show) => self.show("トレイ"),
                Some(ShellEvent::Hotkey) => self.show("ホットキー"),
                Some(ShellEvent::Settings) => {
                    // 設定画面は本体に所有させるので、非表示なら先に復帰する
                    self.show("トレイの設定");
                    self.open_settings();
                }
                Some(ShellEvent::Exit) => self.exit(),
                None => {}
            },
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

/// 右クリックメニューの「ボタンの色」の最初のコマンド ID (色番号を足す)。
const COLOR_COMMAND: u32 = 100;

/// ボタンの色番号の表示名。
pub fn color_label(index: usize) -> String {
    if index == 0 {
        "標準".into()
    } else {
        format!("色 {index}")
    }
}

/// メニュー用の色見本 (角を丸めた四角、枠付き、32bpp のアルファ付き)。破棄は呼び出し側。
fn menu_swatch(c: Rgb, size: i32) -> Option<HBITMAP> {
    let size = size.max(8);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    // SAFETY: 大きさを指定した DIB を作り、確保された画素バッファにだけ書く
    unsafe {
        let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        if bits.is_null() {
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            return None;
        }
        let px = std::slice::from_raw_parts_mut(bits as *mut [u8; 4], (size * size) as usize);
        let last = size - 1;
        for y in 0..size {
            for x in 0..size {
                let edge = x == 0 || y == 0 || x == last || y == last;
                let corner = (x == 0 || x == last) && (y == 0 || y == last);
                // 事前乗算済みの BGRA。角は透明、外周は暗い枠
                px[(y * size + x) as usize] = if corner {
                    [0, 0, 0, 0]
                } else if edge {
                    [0x50, 0x50, 0x50, 0xFF]
                } else {
                    [c.2, c.1, c.0, 0xFF]
                };
            }
        }
        Some(bitmap)
    }
}

/// アイコンを取得する画素サイズ。横長は従来どおり、正方形は大きく描くので大きめに取る。
fn icon_px_for(hwnd: HWND, shape: ButtonShape) -> i32 {
    // SAFETY: 有効なウィンドウ
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32 / 96.0;
    match shape {
        ButtonShape::Wide => ((ICON * dpi).ceil() as i32).max(32),
        ButtonShape::Square => ((layout::TILE_ICON_MAX * dpi).ceil() as i32).max(48),
    }
}

/// 自分のプロセスのウィンドウか (ダイアログ・メニュー・トレイのメニューなど)。
fn is_own_window(hwnd: HWND) -> bool {
    let mut pid = 0;
    // SAFETY: ウィンドウの所有プロセスの参照のみ
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        pid == GetCurrentProcessId()
    }
}

/// 診断ログ用のウィンドウ表記 (クラス名)。
fn window_label(hwnd: HWND) -> String {
    if hwnd.is_invalid() {
        return "なし".into();
    }
    window::class_name(hwnd)
}

// ───────────── ネイティブ側からの通知 ─────────────

static MAIN_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

pub fn set_main_hwnd(hwnd: HWND) {
    MAIN_HWND.store(hwnd.0 as isize, std::sync::atomic::Ordering::SeqCst);
}

fn post(msg: u32, wparam: usize, lparam: isize) {
    let hwnd = MAIN_HWND.load(std::sync::atomic::Ordering::SeqCst);
    if hwnd != 0 {
        // SAFETY: メッセージの送信のみ (UI スレッドで処理される)
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd as *mut _)),
                msg,
                WPARAM(wparam),
                LPARAM(lparam),
            );
        }
    }
}

fn on_shell_event(event: ShellEvent) {
    post(WM_APP_SHELL, event.to_wparam(), 0);
}

fn on_desktop_double_click(x: i32, y: i32, ctrl: bool) {
    let msg = if ctrl {
        WM_APP_DESKTOP_SIMPLE
    } else {
        WM_APP_DESKTOP
    };
    post(msg, x as usize, y as isize);
}
