//! 設定画面。文字や数値の直接入力欄を置かず、マウス操作だけで完結させる。
//!
//! - 数値: ドラッグで変える欄 (1列の幅) とスライダー (濃さ・透過率)
//! - 画像: ドロップ欄・ファイル選択ダイアログ・クリア
//! - 色: 色見本から開く選択パネル (彩度・明度の平面、色相の帯、色見本)
//! - 修飾キー: トグルボタン (最後の1つは外せない)、文字キー: 一覧から選ぶ
//!
//! 編集中の値はこの画面の中だけで持ち、OK で本体へ渡す。影・背景・スキンだけは操作中から
//! 本体へ試し表示し、キャンセルでは本体が保存済みの値へ戻す。

use std::cell::RefCell;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::Graphics::Gdi::{ClientToScreen, InvalidateRect, ValidateRect};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_ESCAPE, VK_RETURN, VK_SHIFT, VK_TAB,
};
use windows::Win32::UI::Shell::HDROP;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use crate::appearance::Look;
use crate::color::{self, Hsv};
use crate::config::{BUTTON_COLORS, Backdrop, ButtonShape, ItemButtonSettings, Rgb, Settings};
use crate::dialog::{self, Dialog};
use crate::platform::icon::Pixels;
use crate::platform::shadow;
use crate::platform::window;
use crate::render::{CachedBitmap, Color, Gfx, Rect, TextStyle};
use crate::ui::{self, State};

/// 設定画面が閉じた (wParam: OK なら 1)。結果は [`take_result`] で受け取る。
pub const WM_APP_SETTINGS: u32 = WM_APP + 14;
/// 背景の試し表示を更新した。値は [`preview_look`] で受け取る。
pub const WM_APP_PREVIEW: u32 = WM_APP + 16;

const MAX_IMAGE: u32 = 2000;
const MARGIN: f32 = 24.0;
const ROW: f32 = 44.0;
const CTRL_H: f32 = 30.0;
const FOOTER: f32 = 60.0;
const PICKER_W: f32 = 268.0;
const SV_H: f32 = 150.0;
/// 出力先の表示名の入力欄の子ウィンドウ ID (A・B の順)
const NAME_EDIT_ID: usize = 200;
/// 出力先の選択メニューの「選択しない」のコマンド ID (デバイスは 1 から)
const NO_DEVICE_COMMAND: usize = 1000;

/// 「ボタンの形」の選択肢の並び (`T::Shape` の番号)
const SHAPES: [ButtonShape; 2] = [ButtonShape::Wide, ButtonShape::Square];

/// タブの見出し (`T::Tab` の番号の順)
const TABS: [&str; 6] = [
    "外観",
    "背景",
    "ボタン",
    "情報エリア",
    "オーディオ",
    "呼び出し",
];
/// 上部のタブの帯の高さ (スクロールしない)
const TAB_BAR_H: f32 = 48.0;

thread_local! {
    static RESULT: RefCell<Option<Settings>> = const { RefCell::new(None) };
    static PREVIEW: RefCell<Option<Look>> = const { RefCell::new(None) };
    /// 最後に開いていたタブ (アプリの実行中だけ覚える)
    static LAST_TAB: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// キーがいま押されているか。
fn key_down(vk: u16) -> bool {
    // SAFETY: キー状態の参照のみ
    unsafe { GetKeyState(vk as i32) < 0 }
}

/// Windows の「透明効果」が有効か。無効だとアクリルは単色になる。
fn transparency_enabled() -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let mut value = 1u32;
    let mut size = 4u32;
    // SAFETY: 出力バッファの大きさを渡している
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut _ as *mut _),
            Some(&mut size),
        );
    }
    value != 0
}

/// 設定画面で編集中の背景 (本体の試し表示用)。
pub fn preview_look() -> Option<Look> {
    PREVIEW.with(|p| p.borrow().clone())
}

/// OK で閉じた時の設定を受け取る。
pub fn take_result() -> Option<Settings> {
    RESULT.with(|r| r.borrow_mut().take())
}

/// 設定画面を開く。`icon` はプレビュー用のアイコン。
pub fn open(owner: HWND, current: &Settings, icon: Option<&Pixels>) -> bool {
    let current = current.clone();
    let icon = icon.cloned();
    // タブに分けたので、どのタブもスクロールせずに収まる高さにする
    dialog::open(owner, "LaunchPanel の設定", 520.0, 700.0, move |hwnd| {
        Box::new(SettingsDialog::new(hwnd, owner, current, icon))
    })
    .is_some()
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum T {
    /// 上部のタブ ([`TABS`] の番号)
    Tab(usize),
    Skin,
    ColumnWidth,
    Shadow,
    ShadowOpacity,
    DropZone,
    Browse,
    Clear,
    BackdropKind(usize),
    /// ボタンの形 (0 = 横長、1 = 正方形)
    Shape(usize),
    /// 呼び出し時のページ (0 = 1 ページ目、1 = 前回のページ)
    ShowPage(usize),
    Blur,
    Tint,
    /// ボタンの背景色 (0 = 標準、1～5 = グループの色)
    ButtonColor(usize),
    Transparency,
    TextColor,
    Bold,
    Preview,
    Reset,
    Modifier(usize),
    Key,
    Desktop,
    /// 上部の情報エリアの表示
    Dashboard,
    /// 表示するドライブ ([`SettingsDialog::drives`] の番号)
    Drive(usize),
    /// 下部のオーディオ出力の切り替えの表示
    Audio,
    /// 切り替え先のデバイス (0 = A、1 = B) と、その表示名の入力欄の枠
    AudioDevice(usize),
    AudioName(usize),
    Ok,
    Cancel,
    // 色の選択パネル (クライアント座標)
    PickSv,
    PickHue,
    Preset(usize),
    PickClose,
    PickPanel,
}

impl T {
    /// 0～100% のスライダー
    fn is_slider(self) -> bool {
        matches!(self, T::ShadowOpacity | T::Transparency | T::Blur | T::Tint)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum ColorTarget {
    /// ボタンの背景色 (色番号)
    Button(usize),
    Text,
}

struct Picker {
    target: ColorTarget,
    hsv: Hsv,
    /// 色見本の位置 (クライアント座標)。パネルはこの近くに開く
    anchor: Rect,
    sv: Option<(u64, f32, ID2D1Bitmap)>,
    hue: Option<(u64, ID2D1Bitmap)>,
}

struct Drag {
    target: T,
    start_x: f32,
    start_value: i32,
}

/// レイアウト結果。位置はコンテンツ座標 (スクロール前)。
#[derive(Default)]
struct Layout {
    controls: Vec<(T, Rect)>,
    texts: Vec<(String, Rect, Color, TextStyle)>,
    height: f32,
}

struct SettingsDialog {
    hwnd: HWND,
    owner: HWND,
    draft: Settings,
    gfx: Option<Gfx>,
    icon: Option<Pixels>,
    icon_bitmap: CachedBitmap,
    thumbnail: Option<(u64, String, Option<ID2D1Bitmap>)>,
    background_message: Option<(String, bool)>,
    hotkey_message: Option<String>,
    width: f32,
    height: f32,
    scroll: f32,
    /// 表示中のタブ ([`TABS`] の番号)
    tab: usize,
    hover: Option<T>,
    pressed: Option<T>,
    drag: Option<Drag>,
    picker: Option<Picker>,
    tracking_leave: bool,
    finished: bool,
    /// 開いた時に存在したドライブ (情報エリアに表示するドライブの選択肢)
    drives: Vec<(char, crate::monitor::DriveKind)>,
    /// 開いた時に接続されていた再生デバイス (出力先の選択肢)
    outputs: Vec<crate::platform::audio::Output>,
    /// 出力先 A・B の表示名の入力欄 (Windows 標準の EDIT) と、その字体・背景
    name_edits: [HWND; 2],
    edit_font: windows::Win32::Graphics::Gdi::HFONT,
    edit_brush: windows::Win32::Graphics::Gdi::HBRUSH,
}

impl SettingsDialog {
    fn new(hwnd: HWND, owner: HWND, current: Settings, icon: Option<Pixels>) -> Self {
        let gfx = Gfx::new().ok();
        let s = window::scale(hwnd);
        let mut rc = windows::Win32::Foundation::RECT::default();
        // SAFETY: 自分のウィンドウのクライアント領域の取得
        unsafe {
            let _ = GetClientRect(hwnd, &mut rc);
        }
        let name_edits = [0, 1].map(|i| {
            crate::textbox::create(
                hwnd,
                NAME_EDIT_ID + i,
                &current.audio.devices[i].name,
                "空欄ならデバイス名",
            )
        });
        let mut dialog = Self {
            hwnd,
            owner,
            draft: current,
            gfx,
            icon,
            icon_bitmap: None,
            thumbnail: None,
            background_message: None,
            hotkey_message: None,
            width: (rc.right - rc.left) as f32 / s,
            height: (rc.bottom - rc.top) as f32 / s,
            scroll: 0.0,
            tab: LAST_TAB.with(|t| t.get()).min(TABS.len() - 1),
            hover: None,
            pressed: None,
            drag: None,
            picker: None,
            tracking_leave: false,
            finished: false,
            drives: crate::monitor::available_drives(),
            outputs: crate::platform::audio::outputs(),
            name_edits,
            edit_font: Default::default(),
            // SAFETY: 入力欄の背景のブラシ (閉じる時に解放する)
            edit_brush: unsafe {
                windows::Win32::Graphics::Gdi::CreateSolidBrush(crate::textbox::colorref(
                    ui::pal().control,
                ))
            },
        };
        dialog.update_edit_font();
        dialog
    }

    fn invalidate(&self) {
        // SAFETY: 再描画要求
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    // ───────────── レイアウト ─────────────

    fn layout(&self) -> Layout {
        let mut l = Layout::default();
        let Some(gfx) = &self.gfx else { return l };
        let cw = (self.width - MARGIN * 2.0).max(100.0);
        let right = MARGIN + cw;
        let mut y = 16.0;

        let heading = |l: &mut Layout, y: &mut f32, text: &str| {
            l.texts.push((
                text.into(),
                Rect::new(MARGIN, *y, cw, 30.0),
                ui::pal().text,
                TextStyle::Heading,
            ));
            *y += 38.0;
        };
        let caption = |l: &mut Layout, y: &mut f32, text: &str, color: Color| {
            let (_, h) = gfx.measure(text, TextStyle::Caption, cw);
            l.texts.push((
                text.into(),
                Rect::new(MARGIN, *y, cw, h + 2.0),
                color,
                TextStyle::Caption,
            ));
            *y += h + 12.0;
        };
        // 左に項目名、右端に操作部品を置く1行
        let row = |l: &mut Layout, y: &mut f32, label: &str, t: T, w: f32, h: f32| -> Rect {
            l.texts.push((
                label.into(),
                Rect::new(MARGIN, *y, cw - w - 12.0, ROW),
                ui::pal().text,
                TextStyle::Label,
            ));
            let r = Rect::new(right - w, *y + (ROW - h) / 2.0, w, h);
            l.controls.push((t, r));
            *y += ROW;
            r
        };
        // スライダーと右側の値表示
        let slider_row = |l: &mut Layout, y: &mut f32, label: &str, t: T, value: i32| {
            let r = row(l, y, label, t, 250.0, 24.0);
            let slider = Rect::new(r.x, r.y, r.w - 56.0, r.h);
            l.controls.last_mut().unwrap().1 = slider;
            l.texts.push((
                format!("{value}%"),
                Rect::new(r.x + r.w - 48.0, r.y, 48.0, r.h),
                ui::pal().muted,
                TextStyle::Value,
            ));
        };
        let color_row = |l: &mut Layout, y: &mut f32, label: &str, t: T, c: Rgb| {
            let r = row(l, y, label, t, 48.0, 28.0);
            let text = format!("R {}  G {}  B {}", c.0, c.1, c.2);
            l.texts.push((
                text,
                Rect::new(r.x - 150.0, r.y, 140.0, r.h),
                ui::pal().muted,
                TextStyle::Value,
            ));
        };

        if self.tab == 0 {
            // 0. スキン
            heading(&mut l, &mut y, "スキン");
            row(&mut l, &mut y, "見た目", T::Skin, 220.0, CTRL_H);
            caption(
                &mut l,
                &mut y,
                "メインウィンドウ・設定画面・編集画面の配色と字体をまとめて切り替えます。選ぶとすぐに反映され、キャンセルで元に戻ります。",
                ui::pal().muted,
            );
            y += 12.0;

            // 1. ウィンドウ
            heading(&mut l, &mut y, "ウィンドウ");
            l.texts.push((
                "ボタンの形".into(),
                Rect::new(MARGIN, y, cw, ROW),
                ui::pal().text,
                TextStyle::Label,
            ));
            let mut x = right;
            for (i, w) in [76.0, 76.0].into_iter().enumerate().rev() {
                x -= w;
                l.controls.push((
                    T::Shape(i),
                    Rect::new(x, y + (ROW - CTRL_H) / 2.0, w, CTRL_H),
                ));
                x -= 6.0;
            }
            y += ROW;
            row(&mut l, &mut y, "1列の幅", T::ColumnWidth, 160.0, CTRL_H);
            l.texts.push((
                "呼び出し時のページ".into(),
                Rect::new(MARGIN, y, cw, ROW),
                ui::pal().text,
                TextStyle::Label,
            ));
            let mut x = right;
            for (i, w) in [86.0, 100.0].into_iter().enumerate().rev() {
                x -= w;
                l.controls.push((
                    T::ShowPage(i),
                    Rect::new(x, y + (ROW - CTRL_H) / 2.0, w, CTRL_H),
                ));
                x -= 6.0;
            }
            y += ROW;
            row(
                &mut l,
                &mut y,
                "ウィンドウに影を表示",
                T::Shadow,
                46.0,
                24.0,
            );
            slider_row(
                &mut l,
                &mut y,
                "影の濃さ",
                T::ShadowOpacity,
                self.draft.window.shadow_opacity,
            );
            caption(
                &mut l,
                &mut y,
                &format!(
                    "1列の幅は左右にドラッグして変えます (Shift で 1px 単位)。横長と正方形で別々に覚えます (いまの範囲 {}～{}px。正方形ではボタンの高さも列幅に揃います)。アイテムが収まらない時はページに分かれ、ホイール・背景の左右ドラッグ・下部の矢印で切り替えます。影の設定は操作中から本体に反映され、キャンセルで元に戻ります。",
                    self.draft.window.button_shape.column_width_range().0,
                    self.draft.window.button_shape.column_width_range().1,
                ),
                ui::pal().muted,
            );
            y += 12.0;
        }

        if self.tab == 3 {
            // 情報エリア
            row(
                &mut l,
                &mut y,
                "上部に時計・CPU・GPU・ドライブを表示",
                T::Dashboard,
                46.0,
                24.0,
            );
            l.texts.push((
                "表示するドライブ".into(),
                Rect::new(MARGIN, y, cw, ROW),
                ui::pal().text,
                TextStyle::Label,
            ));
            // ドライブ文字のボタンを右詰めで並べ、入りきらなければ次の行へ
            let (bw, gap) = (44.0, 6.0);
            let per_line = (((cw - 150.0 + gap) / (bw + gap)) as usize).max(1);
            for (i, _) in self.drives.iter().enumerate() {
                let (line, pos) = (i / per_line, i % per_line);
                let n = (self.drives.len() - line * per_line).min(per_line);
                let x = right - (n - pos) as f32 * (bw + gap) + gap;
                l.controls.push((
                    T::Drive(i),
                    Rect::new(
                        x,
                        y + line as f32 * (CTRL_H + 6.0) + (ROW - CTRL_H) / 2.0,
                        bw,
                        CTRL_H,
                    ),
                ));
            }
            let lines = self.drives.len().div_ceil(per_line).max(1);
            y += ROW + (lines - 1) as f32 * (CTRL_H + 6.0);
            caption(
                &mut l,
                &mut y,
                "時刻・日付、CPU と GPU の使用率 (約 60 秒の稼働グラフ付き)、ドライブの空き容量を上部に表示します。ドライブを選ばない時は固定ドライブをすべて表示し、ネットワークドライブは選んだ時だけ表示します。空きが 10% を切ると黄、5% を切ると赤で示します。表示部分の左右ドラッグでもページを切り替えられます。",
                ui::pal().muted,
            );
            y += 12.0;
        }

        if self.tab == 4 {
            // オーディオ出力の切り替え
            row(
                &mut l,
                &mut y,
                "下部に出力先の切り替えを表示",
                T::Audio,
                46.0,
                24.0,
            );
            for (i, ab) in ["A", "B"].iter().enumerate() {
                row(
                    &mut l,
                    &mut y,
                    &format!("出力デバイス {ab}"),
                    T::AudioDevice(i),
                    240.0,
                    CTRL_H,
                );
                row(
                    &mut l,
                    &mut y,
                    &format!("{ab} の表示名"),
                    T::AudioName(i),
                    240.0,
                    CTRL_H,
                );
            }
            caption(
                &mut l,
                &mut y,
                "下部のボタンで Windows の既定の出力先 (通常・マルチメディア・通信) を切り替えます。スピーカー・ヘッドホン・USB DAC・HDMI など任意の 2 つを選べ、デバイスは名前ではなく固有の ID で覚えます。表示灯が点いている側がいまの出力先で、Windows 側で変えた場合も反映します。",
                ui::pal().muted,
            );
            caption(
                &mut l,
                &mut y,
                "既定の出力先の変更には Windows の非公開の仕組みを使っています (多くの切り替えツールと同じ)。Windows の更新で切り替えられなくなった場合も、表示は実際の出力先に合わせます。",
                ui::pal().warning,
            );
            y += 12.0;
        }

        if self.tab == 1 {
            // 2. 背景
            if self.skin().palette.style == crate::skin::Style::HiFi {
                caption(
                    &mut l,
                    &mut y,
                    "Hi-Fi (アルミ) スキンでは、背景はアルミの地になります。ここでの設定は、ほかのスキンとシンプルモード (Ctrl + デスクトップのダブルクリック) で使います。",
                    ui::pal().warning,
                );
            }
            l.controls
                .push((T::DropZone, Rect::new(MARGIN, y, cw, 120.0)));
            y += 130.0;
            l.controls
                .push((T::Browse, Rect::new(MARGIN, y, 100.0, CTRL_H)));
            l.controls
                .push((T::Clear, Rect::new(MARGIN + 108.0, y, 100.0, CTRL_H)));
            y += CTRL_H + 10.0;
            match &self.background_message {
                Some((m, true)) => caption(&mut l, &mut y, m, ui::pal().error),
                Some((m, false)) => caption(&mut l, &mut y, m, ui::pal().warning),
                None => caption(
                    &mut l,
                    &mut y,
                    &format!(
                        "画像ファイルをドロップするか、参照から選びます。幅・高さとも {MAX_IMAGE}px 未満の画像を指定できます。"
                    ),
                    ui::pal().muted,
                ),
            }
            // 画像がない時の背景 (なし / 壁紙ぼかし / アクリル)
            l.texts.push((
                "画像がない時の背景".into(),
                Rect::new(MARGIN, y, cw, ROW),
                ui::pal().text,
                TextStyle::Label,
            ));
            let mut x = right;
            for (i, w) in [86.0, 100.0, 60.0].into_iter().enumerate().rev() {
                x -= w;
                l.controls.push((
                    T::BackdropKind(i),
                    Rect::new(x, y + (ROW - CTRL_H) / 2.0, w, CTRL_H),
                ));
                x -= 6.0;
            }
            y += ROW;
            slider_row(&mut l, &mut y, "ぼかしの強さ", T::Blur, self.draft.blur);
            slider_row(&mut l, &mut y, "暗さ", T::Tint, self.draft.tint);
            caption(
                &mut l,
                &mut y,
                "ぼかしの強さは壁紙ぼかしと背景画像に効きます。アクリルは裏のウィンドウも透けて見えますが、ぼかしの強さは Windows が決めます (Windows 11 のみ。使えない環境では壁紙ぼかしになります)。",
                ui::pal().muted,
            );
            if self.draft.backdrop == Backdrop::Acrylic && !transparency_enabled() {
                caption(
                    &mut l,
                    &mut y,
                    "Windows の「透明効果」がオフのため、アクリルは単色で表示されます (設定 > 個人用設定 > 色 > 透明効果)。",
                    ui::pal().warning,
                );
            }
            y += 12.0;
        }

        if self.tab == 2 {
            // 3. ボタン
            let b = &self.draft.item_button;
            if !self.skin().palette.uses_button_colors() {
                let text = if self.skin().palette.style == crate::skin::Style::HiFi {
                    "このスキンでは、背景色 (標準)・透過率・テキスト色の代わりにアクリルのキーを使います。グループの色はキーの中を薄く染めて示し、太字の設定はそのまま効きます。"
                } else {
                    "このスキンでは、背景色 (標準)・透過率・テキスト色の代わりにスキンの配色を使います。グループの色はボタン左端の帯で示し、太字の設定はそのまま効きます。"
                };
                caption(&mut l, &mut y, text, ui::pal().warning);
            }
            color_row(
                &mut l,
                &mut y,
                "背景色 (標準)",
                T::ButtonColor(0),
                b.background_color,
            );
            // グループの色 1～5 は色見本だけを右詰めで並べる
            l.texts.push((
                "グループの色 (1～5)".into(),
                Rect::new(MARGIN, y, cw, ROW),
                ui::pal().text,
                TextStyle::Label,
            ));
            for i in 1..BUTTON_COLORS {
                let x = right - (BUTTON_COLORS - i) as f32 * 42.0 + 6.0;
                l.controls
                    .push((T::ButtonColor(i), Rect::new(x, y + 8.0, 36.0, 28.0)));
            }
            y += ROW;
            caption(
                &mut l,
                &mut y,
                "ボタンの右クリックメニューの「ボタンの色」か編集画面で、ボタンごとに色を割り当てられます。",
                ui::pal().muted,
            );
            slider_row(
                &mut l,
                &mut y,
                "透過率 (0% = 不透明)",
                T::Transparency,
                b.transparency,
            );
            color_row(&mut l, &mut y, "テキスト色", T::TextColor, b.text_color);
            row(&mut l, &mut y, "太字", T::Bold, 46.0, 24.0);
            y += 6.0;
            l.texts.push((
                "プレビュー (ポインターを重ねると強調表示)".into(),
                Rect::new(MARGIN, y, cw, 20.0),
                ui::pal().muted,
                TextStyle::Caption,
            ));
            y += 24.0;
            // 正方形はボタンが高いので、プレビューの枠も高くする
            let preview_h = match self.draft.window.button_shape {
                ButtonShape::Wide => 76.0,
                ButtonShape::Square => 116.0,
            };
            l.controls
                .push((T::Preview, Rect::new(MARGIN, y, cw, preview_h)));
            y += preview_h + 10.0;
            l.controls
                .push((T::Reset, Rect::new(MARGIN, y, 150.0, CTRL_H)));
            y += CTRL_H + 22.0;
        }

        if self.tab == 5 {
            // 4. 呼び出し (ホットキーとデスクトップのダブルクリック)
            let mut x = MARGIN;
            for (i, w) in [62.0, 62.0, 66.0, 62.0].into_iter().enumerate() {
                l.controls.push((
                    T::Modifier(i),
                    Rect::new(x, y + (ROW - CTRL_H) / 2.0, w, CTRL_H),
                ));
                x += w + 6.0;
            }
            l.texts.push((
                "+".into(),
                Rect::new(x, y, 20.0, ROW),
                ui::pal().muted,
                TextStyle::Value,
            ));
            l.controls.push((
                T::Key,
                Rect::new(x + 26.0, y + (ROW - CTRL_H) / 2.0, 72.0, CTRL_H),
            ));
            y += ROW + 4.0;
            match &self.hotkey_message {
                Some(m) => caption(&mut l, &mut y, m, ui::pal().error),
                None => caption(
                    &mut l,
                    &mut y,
                    "ホットキーの変更は次回起動時から有効になります。Win は現在のバージョンでは変更できません。",
                    ui::pal().muted,
                ),
            }
            row(
                &mut l,
                &mut y,
                "デスクトップ空白のダブルクリックで表示",
                T::Desktop,
                46.0,
                24.0,
            );
            caption(
                &mut l,
                &mut y,
                "ダブルクリックした位置に表示します。Ctrl を押しながらダブルクリックすると、情報エリア・出力先の切り替えを隠し横長のボタンにしたシンプルな表示 (v2.3.0 相当) で表示します (設定は変わらず、次に呼び出す時は元の表示)。",
                ui::pal().muted,
            );
        }

        l.height = y + 8.0;
        l
    }

    fn footer_controls(&self) -> [(T, Rect); 2] {
        let y = self.height - FOOTER + (FOOTER - 32.0) / 2.0;
        [
            (
                T::Ok,
                Rect::new(self.width - MARGIN - 108.0 * 2.0 + 8.0, y, 100.0, 32.0),
            ),
            (
                T::Cancel,
                Rect::new(self.width - MARGIN - 100.0, y, 100.0, 32.0),
            ),
        ]
    }

    /// スクロールする中身の範囲 (タブの帯と下部の OK / キャンセルの間)。
    fn content_view(&self) -> Rect {
        Rect::new(
            0.0,
            TAB_BAR_H,
            self.width,
            (self.height - FOOTER - TAB_BAR_H).max(0.0),
        )
    }

    /// タブの位置 (帯の中で均等に並べる)。
    fn tab_rects(&self) -> Vec<(T, Rect)> {
        let cw = (self.width - MARGIN * 2.0).max(100.0);
        let gap = 4.0;
        let w = (cw - gap * (TABS.len() - 1) as f32) / TABS.len() as f32;
        (0..TABS.len())
            .map(|i| {
                (
                    T::Tab(i),
                    Rect::new(MARGIN + i as f32 * (w + gap), 10.0, w, CTRL_H),
                )
            })
            .collect()
    }

    /// タブを切り替える (中身は先頭から表示する)。
    fn select_tab(&mut self, tab: usize) {
        if tab != self.tab {
            self.tab = tab;
            self.scroll = 0.0;
            self.picker = None;
            LAST_TAB.with(|t| t.set(tab));
        }
    }

    fn max_scroll(&self, layout: &Layout) -> f32 {
        (layout.height - self.content_view().h).max(0.0)
    }

    /// コンテンツ座標の矩形を、タブの帯とスクロールを反映したクライアント座標へ。
    fn view(&self, r: Rect) -> Rect {
        Rect::new(r.x, r.y + TAB_BAR_H - self.scroll, r.w, r.h)
    }

    fn picker_rects(&self) -> Option<Vec<(T, Rect)>> {
        let p = self.picker.as_ref()?;
        let h = 12.0 + SV_H + 10.0 + 16.0 + 12.0 + 24.0 * 2.0 + 8.0 + 12.0 + 32.0 + 12.0;
        let mut x = (p.anchor.x + p.anchor.w - PICKER_W).max(8.0);
        x = x.min(self.width - PICKER_W - 8.0).max(8.0);
        let below = p.anchor.y + p.anchor.h + 6.0;
        let y = if below + h <= self.height - 8.0 {
            below
        } else {
            (p.anchor.y - 6.0 - h).max(8.0)
        };
        let inner = PICKER_W - 24.0;
        let mut v = vec![(T::PickPanel, Rect::new(x, y, PICKER_W, h))];
        v.push((T::PickSv, Rect::new(x + 12.0, y + 12.0, inner, SV_H)));
        v.push((
            T::PickHue,
            Rect::new(x + 12.0, y + 22.0 + SV_H, inner, 16.0),
        ));
        let cell = (inner - 5.0 * 8.0) / 6.0;
        let py = y + 22.0 + SV_H + 16.0 + 12.0;
        for i in 0..color::PRESETS.len() {
            let (c, r) = (i % 6, i / 6);
            v.push((
                T::Preset(i),
                Rect::new(
                    x + 12.0 + c as f32 * (cell + 8.0),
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
        Some(v)
    }

    fn hit(&self, x: f32, y: f32) -> Option<T> {
        if let Some(rects) = self.picker_rects() {
            // 色の選択パネルを開いている間は、パネル内だけを操作対象にする (外は None で閉じる)
            if !rects[0].1.contains(x, y) {
                return None;
            }
            return rects[1..]
                .iter()
                .find(|(_, r)| r.contains(x, y))
                .map(|(t, _)| *t)
                .or(Some(T::PickPanel));
        }
        if let Some((t, _)) = self
            .footer_controls()
            .iter()
            .chain(self.tab_rects().iter())
            .find(|(_, r)| r.contains(x, y))
        {
            return Some(*t);
        }
        if !self.content_view().contains(x, y) {
            return None;
        }
        self.layout()
            .controls
            .iter()
            .find(|(_, r)| self.view(*r).contains(x, y))
            .map(|(t, _)| *t)
    }

    fn enabled(&self, t: T) -> bool {
        match t {
            T::ShadowOpacity => self.draft.window.shadow,
            T::Drive(_) => self.draft.dashboard.enabled,
            T::AudioDevice(_) | T::AudioName(_) => self.draft.audio.enabled,
            // ぼかしは壁紙ぼかしか背景画像の時だけ効く
            T::Blur => {
                !self.draft.background_image.is_empty()
                    || self.draft.backdrop == Backdrop::Wallpaper
            }
            T::Clear => !self.draft.background_image.is_empty(),
            T::Modifier(3) => false, // Win は現在のバージョンでは変更不可
            _ => true,
        }
    }

    // ───────────── 値の変更 ─────────────

    /// 編集中の背景を本体へ試し表示する。
    fn preview_look(&self) {
        PREVIEW.with(|p| *p.borrow_mut() = Some(Look::of(&self.draft)));
        // SAFETY: 本体への通知
        unsafe {
            let _ = PostMessageW(Some(self.owner), WM_APP_PREVIEW, WPARAM(0), LPARAM(0));
        }
    }

    fn preview_shadow(&self) {
        let w = &self.draft.window;
        // 本体ウィンドウは同じ UI スレッドのもの
        shadow::set_window_shadow(self.owner, w.shadow, w.shadow_opacity);
    }

    /// 操作部品の位置 (スクロールを反映したクライアント座標)。
    fn control_rect(&self, t: T) -> Option<Rect> {
        self.layout()
            .controls
            .iter()
            .find(|(c, _)| *c == t)
            .map(|(_, r)| self.view(*r))
    }

    /// スライダーの値 (0～100)。
    fn percent(&self, t: T) -> i32 {
        let d = &self.draft;
        match t {
            T::ShadowOpacity => d.window.shadow_opacity,
            T::Transparency => d.item_button.transparency,
            T::Blur => d.blur,
            T::Tint => d.tint,
            _ => 0,
        }
    }

    /// スライダーの値を変え、影・背景なら本体へ試し表示する。
    fn set_percent(&mut self, t: T, value: i32) {
        let value = value.clamp(0, 100);
        let d = &mut self.draft;
        match t {
            T::ShadowOpacity => {
                d.window.shadow_opacity = value;
                self.preview_shadow();
            }
            T::Transparency => d.item_button.transparency = value,
            T::Blur => {
                d.blur = value;
                self.preview_look();
            }
            T::Tint => {
                d.tint = value;
                self.preview_look();
            }
            _ => {}
        }
    }

    fn set_slider(&mut self, t: T, x: f32) {
        if let Some(r) = self.control_rect(t) {
            self.set_percent(t, (ui::slider_frac(r, x) * 100.0).round() as i32);
        }
    }

    /// 出力先の選択欄に出す名前。
    fn output_label(&self, i: usize) -> String {
        let id = &self.draft.audio.devices[i].id;
        if id.is_empty() {
            return "選択しない".into();
        }
        match self.outputs.iter().find(|o| &o.id == id) {
            Some(o) => o.name.clone(),
            None => {
                let name = &self.draft.audio.devices[i].name;
                format!(
                    "(未接続) {}",
                    if name.is_empty() {
                        "デバイス"
                    } else {
                        name
                    }
                )
            }
        }
    }

    /// 出力先 `i` のデバイスを一覧から選ぶ。表示名が空なら、デバイス名の短い形を入れる。
    fn choose_output(&mut self, i: usize, anchor: Rect) {
        let s = window::scale(self.hwnd);
        let mut pt = POINT {
            x: (anchor.x * s) as i32,
            y: ((anchor.y + anchor.h) * s) as i32,
        };
        let current = self.draft.audio.devices[i].id.clone();
        // SAFETY: メニューは関数内で生成・破棄する
        let cmd = unsafe {
            let _ = ClientToScreen(self.hwnd, &mut pt);
            let Ok(menu) = CreatePopupMenu() else { return };
            for (n, o) in self.outputs.iter().enumerate() {
                let flags = if o.id == current {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING
                };
                let label = crate::platform::wide::to_wide(&o.name);
                // コマンド ID 0 は「選ばなかった」なので 1 から
                let _ = AppendMenuW(menu, flags, n + 1, PCWSTR(label.as_ptr()));
            }
            if self.outputs.is_empty() {
                let _ = AppendMenuW(
                    menu,
                    MF_STRING | MF_GRAYED,
                    0,
                    w!("接続中の再生デバイスがありません"),
                );
            }
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let none = if current.is_empty() {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING
            };
            let _ = AppendMenuW(menu, none, NO_DEVICE_COMMAND, w!("選択しない"));
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN,
                pt.x,
                pt.y,
                None,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
            cmd.0 as usize
        };
        if cmd == NO_DEVICE_COMMAND {
            self.draft.audio.devices[i].id.clear();
        } else if let Some(o) = cmd.checked_sub(1).and_then(|n| self.outputs.get(n)) {
            self.draft.audio.devices[i].id = o.id.clone();
            if crate::textbox::text(self.name_edits[i]).is_empty() {
                crate::textbox::set_text(
                    self.name_edits[i],
                    &crate::platform::audio::short_name(&o.name),
                );
            }
        }
    }

    /// 表示名の入力欄を、描いた枠に合わせて置く (スクロールで見えない時・色の選択中は隠す)。
    fn place_name_edits(&self, layout: &Layout) {
        let s = window::scale(self.hwnd);
        let view = self.content_view();
        // オーディオのタブ以外では隠す
        if !layout
            .controls
            .iter()
            .any(|(t, _)| matches!(t, T::AudioName(_)))
        {
            for e in self.name_edits {
                crate::textbox::place(e, Rect::new(0.0, 0.0, 0.0, 0.0), s, false);
            }
            return;
        }
        for (t, r) in &layout.controls {
            let T::AudioName(i) = *t else { continue };
            let r = self.view(*r);
            let visible = self.picker.is_none() && r.y >= view.y && r.y + r.h <= view.y + view.h;
            crate::textbox::place(self.name_edits[i], r, s, visible);
            // SAFETY: 自分の子ウィンドウの有効・無効の切り替え
            unsafe {
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(
                    self.name_edits[i],
                    self.draft.audio.enabled,
                );
            }
        }
    }

    /// 入力欄の字体を、描画と同じ字体・いまの DPI で作り直す。
    fn update_edit_font(&mut self) {
        let family = self
            .gfx
            .as_ref()
            .map_or("Segoe UI".to_owned(), |g| g.font_family().to_owned());
        let font = crate::textbox::font(window::scale(self.hwnd), &family);
        for e in self.name_edits {
            crate::textbox::set_font(e, font);
        }
        crate::textbox::delete_font(std::mem::replace(&mut self.edit_font, font));
    }

    /// 情報エリアに表示するドライブか。選んでいない (自動) 時は固定ドライブ。
    fn drive_shown(&self, i: usize) -> bool {
        let (letter, kind) = self.drives[i];
        let selected = &self.draft.dashboard.drives;
        if selected.is_empty() {
            kind == crate::monitor::DriveKind::Fixed
        } else {
            selected.contains(&letter)
        }
    }

    /// ドライブの表示を切り替える。自動 (未選択) からは、いま表示している固定ドライブを起点にする。
    /// すべて外したら自動に戻る。
    fn toggle_drive(&mut self, i: usize) {
        let shown: Vec<char> = (0..self.drives.len())
            .filter(|&j| self.drive_shown(j) != (j == i))
            .map(|j| self.drives[j].0)
            .collect();
        self.draft.dashboard.drives = crate::config::normalize_drives(shown);
    }

    /// いまのボタンの形の1列の幅。
    fn column_width(&self) -> i32 {
        self.draft.window.column_width().round() as i32
    }

    fn set_column_width(&mut self, value: i32) {
        self.draft.window.set_column_width(value as f64);
    }

    /// 背景画像を設定する。寸法が上限以上・読めない画像は受け付けず、理由を表示する。
    fn set_background(&mut self, path: &str) {
        let name = std::path::Path::new(path)
            .file_name()
            .map_or(path.into(), |n| n.to_string_lossy().into_owned());
        let size = crate::backdrop::image_size(path);
        self.background_message = match size {
            Some((w, h)) if w >= MAX_IMAGE || h >= MAX_IMAGE => Some((
                format!(
                    "画像が大きすぎます ({w}×{h}px)。幅・高さとも {MAX_IMAGE}px 未満の画像を指定してください。({name})"
                ),
                true,
            )),
            Some(_) => {
                self.draft.background_image = path.to_owned();
                self.preview_look();
                None
            }
            None => Some((format!("画像として読み込めません: {name}"), true)),
        };
        self.invalidate();
    }

    fn browse_background(&mut self) {
        let filters = [
            (
                "画像ファイル",
                "*.png;*.jpg;*.jpeg;*.bmp;*.gif;*.webp;*.tif;*.tiff",
            ),
            ("すべてのファイル", "*.*"),
        ];
        if let Some(path) = window::pick_file(self.hwnd, "背景画像の選択", &filters, false) {
            self.set_background(&path);
        }
    }

    fn on_drop(&mut self, hdrop: HDROP) {
        // 設定画面へのドロップは背景画像の指定だけに使う (本体のアイテム登録とは別ウィンドウ)
        if let Some(path) = window::dropped_files(hdrop).first() {
            // 結果が見えるよう背景のタブへ
            self.select_tab(1);
            self.set_background(path);
            self.invalidate();
        }
    }

    fn toggle_modifier(&mut self, i: usize) {
        let h = &mut self.draft.hotkey;
        let flags = [h.ctrl, h.alt, h.shift];
        if i < 3 && flags[i] && flags.iter().filter(|&&f| f).count() == 1 && !h.win {
            self.hotkey_message = Some("修飾キー (Ctrl / Alt / Shift) は1つ以上必要です。".into());
            return;
        }
        match i {
            0 => h.ctrl = !h.ctrl,
            1 => h.alt = !h.alt,
            2 => h.shift = !h.shift,
            _ => {}
        }
        self.hotkey_message = None;
    }

    fn choose_key(&mut self, anchor: Rect) {
        let s = window::scale(self.hwnd);
        let mut pt = POINT {
            x: (anchor.x * s) as i32,
            y: ((anchor.y + anchor.h) * s) as i32,
        };
        // SAFETY: メニューは関数内で生成・破棄する
        let cmd = unsafe {
            let _ = ClientToScreen(self.hwnd, &mut pt);
            let Ok(menu) = CreatePopupMenu() else { return };
            for (i, c) in ('A'..='Z').enumerate() {
                // 9 文字ごとに列を分けて、縦に長くなりすぎないようにする
                let mut flags = MF_STRING;
                if i > 0 && i % 9 == 0 {
                    flags |= MF_MENUBARBREAK;
                }
                if c == self.draft.hotkey.key {
                    flags |= MF_CHECKED;
                }
                let label = crate::platform::wide::to_wide(&c.to_string());
                let _ = AppendMenuW(menu, flags, c as usize, PCWSTR(label.as_ptr()));
            }
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN,
                pt.x,
                pt.y,
                None,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
            cmd.0 as u32
        };
        if let Some(c) = char::from_u32(cmd).filter(char::is_ascii_uppercase) {
            self.draft.hotkey.key = c;
        }
    }

    /// 編集中のスキン。
    fn skin(&self) -> &'static crate::skin::Skin {
        &crate::skin::SKINS[crate::skin::index_of(&self.draft.skin).unwrap_or(0)]
    }

    /// スキンを一覧から選ぶ。選んだらすぐに全画面へ試し表示する。
    fn choose_skin(&mut self, anchor: Rect) {
        let s = window::scale(self.hwnd);
        let mut pt = POINT {
            x: (anchor.x * s) as i32,
            y: ((anchor.y + anchor.h) * s) as i32,
        };
        let current = self.skin().id;
        // SAFETY: メニューは関数内で生成・破棄する
        let cmd = unsafe {
            let _ = ClientToScreen(self.hwnd, &mut pt);
            let Ok(menu) = CreatePopupMenu() else { return };
            for (i, skin) in crate::skin::SKINS.iter().enumerate() {
                let mut flags = MF_STRING;
                if skin.id == current {
                    flags |= MF_CHECKED;
                }
                let label = crate::platform::wide::to_wide(skin.name);
                // コマンド ID 0 は「選ばなかった」なので 1 から
                let _ = AppendMenuW(menu, flags, i + 1, PCWSTR(label.as_ptr()));
            }
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN,
                pt.x,
                pt.y,
                None,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
            cmd.0 as usize
        };
        if let Some(skin) = cmd.checked_sub(1).and_then(|i| crate::skin::SKINS.get(i)) {
            self.draft.skin = skin.id.to_owned();
            crate::skin::set(skin.id);
            // 本体も描き直させる (スキンは UI スレッド全体で共通)
            self.preview_look();
        }
    }

    fn target_color(&self, target: ColorTarget) -> Rgb {
        match target {
            ColorTarget::Button(i) => self.draft.item_button.color(i),
            ColorTarget::Text => self.draft.item_button.text_color,
        }
    }

    fn open_picker(&mut self, target: ColorTarget, anchor: Rect) {
        self.picker = Some(Picker {
            target,
            hsv: color::to_hsv(self.target_color(target)),
            anchor,
            sv: None,
            hue: None,
        });
    }

    fn set_picked(&mut self, c: Rgb, hsv: Option<Hsv>) {
        let Some(p) = &mut self.picker else { return };
        p.hsv = hsv.unwrap_or_else(|| {
            // 色見本で選んだ無彩色は色相を保つ
            let mut h = color::to_hsv(c);
            if h.s == 0.0 {
                h.h = p.hsv.h;
            }
            h
        });
        match p.target {
            ColorTarget::Button(i) => self.draft.item_button.set_color(i, c),
            ColorTarget::Text => self.draft.item_button.text_color = c,
        }
    }

    fn drag_picker(&mut self, t: T, x: f32, y: f32) {
        let Some(rects) = self.picker_rects() else {
            return;
        };
        let Some(r) = rects.iter().find(|(c, _)| *c == t).map(|(_, r)| *r) else {
            return;
        };
        let Some(p) = &self.picker else { return };
        let mut hsv = p.hsv;
        match t {
            T::PickSv => {
                hsv.s = ((x - r.x) / r.w).clamp(0.0, 1.0);
                hsv.v = 1.0 - ((y - r.y) / r.h).clamp(0.0, 1.0);
            }
            T::PickHue => hsv.h = ((x - r.x) / r.w).clamp(0.0, 0.9999) * 360.0,
            _ => return,
        }
        self.set_picked(color::to_rgb(hsv), Some(hsv));
    }

    // ───────────── 入力 ─────────────

    /// スライダーか色の平面・色相の帯をドラッグした位置の値にする。
    fn drag_to(&mut self, t: T, x: f32, y: f32) {
        if t.is_slider() {
            self.set_slider(t, x);
        } else {
            self.drag_picker(t, x, y);
        }
    }

    fn on_down(&mut self, x: f32, y: f32) {
        // 入力欄の外を押したら、Enter・Esc をダイアログで受けられるようフォーカスを戻す
        // SAFETY: 自分のウィンドウへのフォーカス移動
        unsafe {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(self.hwnd));
        }
        let Some(t) = self.hit(x, y) else {
            if self.picker.is_some() {
                self.picker = None; // パネルの外を押したら閉じる
                self.invalidate();
            }
            return;
        };
        if !self.enabled(t) {
            return;
        }
        // SAFETY: マウスキャプチャ
        unsafe { SetCapture(self.hwnd) };
        match t {
            T::ColumnWidth => {
                self.drag = Some(Drag {
                    target: t,
                    start_x: x,
                    start_value: self.column_width(),
                })
            }
            _ if t.is_slider() || matches!(t, T::PickSv | T::PickHue) => {
                self.drag = Some(Drag {
                    target: t,
                    start_x: x,
                    start_value: 0,
                });
                self.drag_to(t, x, y);
            }
            _ => self.pressed = Some(t),
        }
        self.invalidate();
    }

    fn on_move(&mut self, x: f32, y: f32) {
        if let Some(d) = &self.drag {
            let (t, start_x, start_value) = (d.target, d.start_x, d.start_value);
            match t {
                T::ColumnWidth => {
                    // SAFETY: キー状態の参照
                    let fine = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                    // 4 DIP ごとに 10px (Shift なら 1px) 変わる
                    let steps = ((x - start_x) / 4.0).round() as i32;
                    let value = if fine {
                        start_value + steps
                    } else {
                        (start_value + steps * 10) / 10 * 10
                    };
                    self.set_column_width(value);
                }
                _ => self.drag_to(t, x, y),
            }
            self.invalidate();
            return;
        }
        if !self.tracking_leave {
            self.tracking_leave = window::track_leave(self.hwnd);
        }
        let hit = self.hit(x, y);
        if hit != self.hover {
            self.hover = hit;
            self.invalidate();
        }
    }

    fn on_up(&mut self, x: f32, y: f32) {
        // キャプチャの解放は WM_CAPTURECHANGED を同期で送り、そこで押下状態を消すので、先に取り出す
        let dragged = self.drag.take().is_some();
        let pressed = self.pressed.take();
        // SAFETY: キャプチャ解放
        unsafe {
            let _ = ReleaseCapture();
        }
        if dragged {
            self.invalidate();
            return;
        }
        let Some(t) = pressed else { return };
        if self.hit(x, y) != Some(t) {
            self.invalidate();
            return;
        }
        let anchor = self.control_rect(t);
        match t {
            T::Shadow => {
                self.draft.window.shadow = !self.draft.window.shadow;
                self.preview_shadow();
            }
            T::Bold => self.draft.item_button.bold_text = !self.draft.item_button.bold_text,
            T::Desktop => self.draft.desktop_double_click = !self.draft.desktop_double_click,
            T::Dashboard => self.draft.dashboard.enabled = !self.draft.dashboard.enabled,
            T::Drive(i) => self.toggle_drive(i),
            T::Audio => self.draft.audio.enabled = !self.draft.audio.enabled,
            T::AudioDevice(i) => {
                if let Some(a) = anchor {
                    self.choose_output(i, a);
                }
            }
            T::AudioName(i) => {
                // 枠を押したら入力欄へ
                // SAFETY: 自分の子ウィンドウへのフォーカス移動
                unsafe {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(
                        self.name_edits[i],
                    ));
                }
            }
            T::Browse | T::DropZone => self.browse_background(),
            T::Clear => {
                self.draft.background_image.clear();
                self.background_message = None;
                self.preview_look();
            }
            T::BackdropKind(i) => {
                self.draft.backdrop = [Backdrop::None, Backdrop::Wallpaper, Backdrop::Acrylic][i];
                self.preview_look();
            }
            T::Tab(i) => self.select_tab(i),
            T::Shape(i) => self.draft.window.button_shape = SHAPES[i],
            T::ShowPage(i) => self.draft.window.remember_page = i == 1,
            T::ButtonColor(i) => self.open_picker(
                ColorTarget::Button(i),
                anchor.unwrap_or(Rect::new(x, y, 0.0, 0.0)),
            ),
            T::TextColor => self.open_picker(
                ColorTarget::Text,
                anchor.unwrap_or(Rect::new(x, y, 0.0, 0.0)),
            ),
            T::Reset => self.draft.item_button = ItemButtonSettings::default(),
            T::Modifier(i) => self.toggle_modifier(i),
            T::Key => {
                if let Some(a) = anchor {
                    self.choose_key(a);
                }
            }
            T::Skin => {
                if let Some(a) = anchor {
                    self.choose_skin(a);
                }
            }
            T::Preset(i) => self.set_picked(color::PRESETS[i], None),
            T::PickClose => self.picker = None,
            T::Ok => return self.finish(true),
            T::Cancel => return self.finish(false),
            _ => {}
        }
        self.invalidate();
    }

    fn on_wheel(&mut self, delta: i16, x: f32, y: f32) {
        let notches = delta as f32 / 120.0;
        match self.hit(x, y) {
            Some(T::ColumnWidth) => {
                let v = self.column_width() + (notches.signum() as i32) * 10;
                self.set_column_width(v / 10 * 10);
            }
            Some(t) if t.is_slider() && self.enabled(t) => {
                self.set_percent(t, self.percent(t) + notches.signum() as i32);
            }
            _ if self.picker.is_none() => {
                let layout = self.layout();
                self.scroll = (self.scroll - notches * 60.0).clamp(0.0, self.max_scroll(&layout));
                self.on_move(x, y);
            }
            _ => {}
        }
        self.invalidate();
    }

    fn finish(&mut self, ok: bool) {
        if self.finished {
            return;
        }
        self.finished = true;
        if ok {
            for (i, e) in self.name_edits.iter().enumerate() {
                self.draft.audio.devices[i].name = crate::textbox::text(*e);
            }
            RESULT.with(|r| *r.borrow_mut() = Some(self.draft.clone()));
        }
        // SAFETY: 本体への通知とダイアログの破棄
        unsafe {
            let _ = PostMessageW(
                Some(self.owner),
                WM_APP_SETTINGS,
                WPARAM(ok as usize),
                LPARAM(0),
            );
        }
        dialog::close(self.hwnd);
        // 入力欄はダイアログと一緒に破棄されたので、字体と背景のブラシを解放する
        crate::textbox::delete_font(std::mem::take(&mut self.edit_font));
        // SAFETY: 自分で作ったブラシの解放
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::DeleteObject(
                windows::Win32::Graphics::Gdi::HGDIOBJ(self.edit_brush.0),
            );
        }
    }

    // ───────────── 描画 ─────────────

    fn paint(&mut self) {
        let Some(gfx) = &mut self.gfx else { return };
        if gfx.ensure_target(self.hwnd).is_err() {
            return;
        }
        self.refresh_bitmaps();
        let layout = self.layout();
        self.scroll = self.scroll.clamp(0.0, self.max_scroll(&layout));
        let gfx = self.gfx.as_ref().unwrap();
        gfx.begin(ui::pal().bg);

        gfx.push_clip(self.content_view());
        for (text, r, color, style) in &layout.texts {
            gfx.text(text, self.view(*r), *color, *style);
        }
        for (t, r) in &layout.controls {
            self.draw_control(*t, self.view(*r));
        }
        if layout.height > self.content_view().h {
            let view = self.content_view();
            let bar_h = (view.h * view.h / layout.height).max(30.0);
            let bar_y = (view.h - bar_h) * (self.scroll / self.max_scroll(&layout).max(1.0));
            gfx.fill_round(
                Rect::new(self.width - 6.0, bar_y + 2.0, 3.0, bar_h - 4.0),
                1.5,
                ui::pal().border,
            );
        }
        gfx.pop_clip();

        // 上部のタブ (スクロールしない)
        gfx.fill_rect(Rect::new(0.0, 0.0, self.width, TAB_BAR_H), ui::pal().bg);
        gfx.fill_rect(
            Rect::new(0.0, TAB_BAR_H - 1.0, self.width, 1.0),
            ui::pal().border,
        );
        for (t, r) in self.tab_rects() {
            let T::Tab(i) = t else { continue };
            ui::toggle(gfx, r, TABS[i], i == self.tab, self.state(t));
        }

        // 下部の OK / キャンセル (スクロールしない)
        gfx.fill_rect(
            Rect::new(0.0, self.height - FOOTER, self.width, FOOTER),
            ui::pal().panel,
        );
        for (t, r) in self.footer_controls() {
            ui::button(
                gfx,
                r,
                if t == T::Ok { "OK" } else { "キャンセル" },
                t == T::Ok,
                self.state(t),
            );
        }

        self.draw_picker();
        self.place_name_edits(&layout);
        if let Some(gfx) = &mut self.gfx {
            gfx.end();
        }
    }

    fn state(&self, t: T) -> State {
        State {
            hover: self.hover == Some(t) && self.drag.is_none(),
            active: self.pressed == Some(t) || self.drag.as_ref().is_some_and(|d| d.target == t),
            disabled: !self.enabled(t),
        }
    }

    fn draw_control(&self, t: T, r: Rect) {
        let gfx = self.gfx.as_ref().unwrap();
        let st = self.state(t);
        let d = &self.draft;
        let rgb = |c: Rgb| Color::rgba(c.0, c.1, c.2, 255);
        match t {
            T::Skin => ui::dropdown(gfx, r, self.skin().name, st),
            T::ColumnWidth => ui::scrubber(gfx, r, &format!("{} px", self.column_width()), st),
            T::Shadow => ui::switch(gfx, r, d.window.shadow, st),
            T::Bold => ui::switch(gfx, r, d.item_button.bold_text, st),
            T::Desktop => ui::switch(gfx, r, d.desktop_double_click, st),
            T::Dashboard => ui::switch(gfx, r, d.dashboard.enabled, st),
            T::Audio => ui::switch(gfx, r, d.audio.enabled, st),
            T::AudioDevice(i) => ui::dropdown(gfx, r, &self.output_label(i), st),
            T::AudioName(_) => {
                // 入力欄 (Windows 標準の EDIT) の枠
                gfx.fill_round(r, ui::rad(6.0), ui::pal().control);
                gfx.stroke_round(
                    r,
                    ui::rad(6.0),
                    if st.hover && !st.disabled {
                        ui::pal().accent
                    } else {
                        ui::pal().border
                    },
                    1.0,
                );
            }
            T::Drive(i) => {
                let (letter, _) = self.drives[i];
                ui::toggle(gfx, r, &format!("{letter}:"), self.drive_shown(i), st);
            }
            _ if t.is_slider() => ui::slider(gfx, r, self.percent(t) as f32 / 100.0, st),
            T::BackdropKind(i) => {
                let on = d.backdrop == [Backdrop::None, Backdrop::Wallpaper, Backdrop::Acrylic][i];
                ui::toggle(gfx, r, ["なし", "壁紙ぼかし", "アクリル"][i], on, st);
            }
            T::Shape(i) => {
                let on = d.window.button_shape == SHAPES[i];
                ui::toggle(gfx, r, ["横長", "正方形"][i], on, st);
            }
            T::ShowPage(i) => {
                let on = d.window.remember_page == (i == 1);
                ui::toggle(gfx, r, ["1ページ目", "前回のページ"][i], on, st);
            }
            T::Browse => ui::button(gfx, r, "参照...", false, st),
            T::Clear => ui::button(gfx, r, "クリア", false, st),
            T::Reset => ui::button(gfx, r, "デフォルトに戻す", false, st),
            T::ButtonColor(i) => ui::swatch(gfx, r, rgb(d.item_button.color(i)), st),
            T::TextColor => ui::swatch(gfx, r, rgb(d.item_button.text_color), st),
            T::Modifier(i) => {
                let h = &d.hotkey;
                let (label, on) = [
                    ("Ctrl", h.ctrl),
                    ("Alt", h.alt),
                    ("Shift", h.shift),
                    ("Win", h.win),
                ][i];
                ui::toggle(gfx, r, label, on, st);
            }
            T::Key => ui::dropdown(gfx, r, &d.hotkey.key.to_string(), st),
            T::DropZone => self.draw_drop_zone(r, st),
            T::Preview => self.draw_preview(r),
            _ => {}
        }
    }

    fn draw_drop_zone(&self, r: Rect, st: State) {
        let gfx = self.gfx.as_ref().unwrap();
        let path = &self.draft.background_image;
        let bitmap = self
            .thumbnail
            .as_ref()
            .and_then(|(_, p, b)| (p == path).then_some(b.as_ref()).flatten());
        gfx.fill_round(r, ui::rad(8.0), ui::pal().panel);
        if let Some(b) = bitmap {
            gfx.push_clip(r.inset(1.0, 1.0));
            gfx.bitmap_cover(b, r);
            let name = std::path::Path::new(path)
                .file_name()
                .map_or(path.clone(), |n| n.to_string_lossy().into_owned());
            let bar = Rect::new(r.x, r.y + r.h - 26.0, r.w, 26.0);
            gfx.fill_rect(bar, Color::rgba(0x10, 0x11, 0x14, 0xC0));
            gfx.text(
                &name,
                bar.inset(10.0, 0.0),
                ui::pal().text,
                TextStyle::Label,
            );
            gfx.pop_clip();
        } else {
            gfx.text(
                "\u{EB9F}",
                Rect::new(r.x, r.y + 22.0, r.w, 30.0),
                ui::pal().muted,
                TextStyle::Glyph,
            );
            gfx.text(
                "画像ファイルをここへドロップ (クリックで参照)",
                Rect::new(r.x, r.y + 56.0, r.w, 24.0),
                ui::pal().muted,
                TextStyle::Value,
            );
            gfx.text(
                "背景画像なし",
                Rect::new(r.x, r.y + 80.0, r.w, 20.0),
                ui::pal().disabled,
                TextStyle::Small,
            );
        }
        gfx.stroke_round(
            r,
            ui::rad(8.0),
            if st.hover {
                ui::pal().accent
            } else {
                ui::pal().border
            },
            1.5,
        );
    }

    /// 編集中の外観でアイテムボタンを描く (背景画像があれば下に敷く)。
    fn draw_preview(&self, r: Rect) {
        let gfx = self.gfx.as_ref().unwrap();
        let path = &self.draft.background_image;
        gfx.push_clip(r);
        gfx.fill_round(r, ui::rad(8.0), ui::pal().solid);
        if let Some(b) = self
            .thumbnail
            .as_ref()
            .and_then(|(_, p, b)| (p == path).then_some(b.as_ref()).flatten())
        {
            gfx.bitmap_cover(b, r);
        }
        let square = self.draft.window.button_shape == ButtonShape::Square;
        let button = if square {
            // 本体と同じ大きさ (1列の幅から周りの余白を除いた一辺) で見せる
            let side = ((self.draft.window.square_width as f32) - 8.0).min(r.h - 16.0);
            Rect::new(r.x + 16.0, r.y + (r.h - side) / 2.0, side, side)
        } else {
            Rect::new(
                r.x + 16.0,
                r.y + (r.h - 36.0) / 2.0,
                (r.w - 32.0).min(280.0),
                36.0,
            )
        };
        let hovered =
            self.hover == Some(T::Preview) && button.contains_point(window::cursor(self.hwnd));
        // ボタンの色を選んでいる間は、その色で見せる
        let color = match self.picker.as_ref().map(|p| p.target) {
            Some(ColorTarget::Button(i)) => i,
            _ => 0,
        };
        let draw = if square {
            ui::item_tile
        } else {
            ui::item_button
        };
        draw(
            gfx,
            button,
            &format!("プレビュー ({})", crate::app::color_label(color)),
            self.icon_bitmap.as_ref().map(|(_, b)| b),
            &self.draft.item_button,
            color,
            hovered,
            1.0,
        );
        gfx.pop_clip();
        gfx.stroke_round(r, ui::rad(8.0), ui::pal().border, 1.0);
    }

    fn draw_picker(&self) {
        let (Some(rects), Some(p), Some(gfx)) = (self.picker_rects(), &self.picker, &self.gfx)
        else {
            return;
        };
        let panel = rects[0].1;
        gfx.fill_round(
            Rect::new(panel.x + 2.0, panel.y + 4.0, panel.w, panel.h),
            ui::rad(10.0),
            Color::rgba(0, 0, 0, 0x60),
        );
        gfx.fill_round(panel, ui::rad(10.0), ui::pal().panel);
        gfx.stroke_round(panel, ui::rad(10.0), ui::pal().border, 1.0);
        for (t, r) in &rects[1..] {
            match t {
                T::PickSv => {
                    if let Some((_, _, b)) = &p.sv {
                        gfx.bitmap(b, *r, 1.0);
                    }
                    let (cx, cy) = (r.x + p.hsv.s * r.w, r.y + (1.0 - p.hsv.v) * r.h);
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
                    if let Some((_, b)) = &p.hue {
                        gfx.bitmap(b, *r, 1.0);
                    }
                    let cx = r.x + p.hsv.h / 360.0 * r.w;
                    gfx.stroke_round(
                        Rect::new(cx - 3.0, r.y - 3.0, 6.0, r.h + 6.0),
                        3.0,
                        Color::rgba(255, 255, 255, 0xFF),
                        2.0,
                    );
                }
                T::Preset(i) => {
                    let c = color::PRESETS[*i];
                    ui::swatch(gfx, *r, Color::rgba(c.0, c.1, c.2, 255), self.state(*t));
                }
                T::PickClose => ui::button(gfx, *r, "閉じる", false, self.state(*t)),
                _ => {}
            }
        }
        let c = self.target_color(p.target);
        let close = rects.last().unwrap().1;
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

    /// レンダーターゲットの世代や内容が変わったビットマップを作り直す。
    fn refresh_bitmaps(&mut self) {
        let Some(gfx) = &self.gfx else { return };
        let generation = gfx.generation;
        gfx.refresh_bitmap(&mut self.icon_bitmap, self.icon.as_ref());
        let path = &self.draft.background_image;
        if self
            .thumbnail
            .as_ref()
            .is_none_or(|(g, p, _)| *g != generation || p != path)
        {
            let bitmap = if path.is_empty() {
                None
            } else {
                gfx.load_image(path)
            };
            self.thumbnail = Some((generation, path.clone(), bitmap));
        }
        if let Some(p) = &mut self.picker {
            let s = 2; // 高 DPI でも滑らかに見えるよう 2 倍の解像度で作る
            if p.sv
                .as_ref()
                .is_none_or(|(g, h, _)| *g != generation || *h != p.hsv.h)
            {
                let (w, h) = ((PICKER_W as usize - 24) * s, SV_H as usize * s);
                let pixels = Pixels {
                    width: w as i32,
                    height: h as i32,
                    data: color::sv_plane(p.hsv.h, w, h),
                };
                p.sv = gfx.create_bitmap(&pixels).map(|b| (generation, p.hsv.h, b));
            }
            if p.hue.as_ref().is_none_or(|(g, _)| *g != generation) {
                let (w, h) = ((PICKER_W as usize - 24) * s, 16 * s);
                let pixels = Pixels {
                    width: w as i32,
                    height: h as i32,
                    data: color::hue_strip(w, h),
                };
                p.hue = gfx.create_bitmap(&pixels).map(|b| (generation, b));
            }
        }
    }
}

impl Dialog for SettingsDialog {
    fn handle(&mut self, hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_PAINT => {
                self.paint();
                // SAFETY: 描画済みとして領域を確定する
                unsafe {
                    let _ = ValidateRect(Some(hwnd), None);
                }
            }
            WM_ERASEBKGND => return Some(LRESULT(1)),
            WM_CTLCOLOREDIT => {
                // 入力欄を暗い配色にする
                let hdc = windows::Win32::Graphics::Gdi::HDC(wparam.0 as *mut _);
                // SAFETY: 渡された DC への色設定
                unsafe {
                    windows::Win32::Graphics::Gdi::SetTextColor(
                        hdc,
                        crate::textbox::colorref(ui::pal().text),
                    );
                    windows::Win32::Graphics::Gdi::SetBkColor(
                        hdc,
                        crate::textbox::colorref(ui::pal().control),
                    );
                }
                return Some(LRESULT(self.edit_brush.0 as isize));
            }
            WM_SIZE => {
                let (w, h) = window::client_size(lparam);
                if let Some(g) = &self.gfx {
                    g.resize(w, h);
                }
                let s = window::scale(hwnd);
                self.width = w as f32 / s;
                self.height = h as f32 / s;
                self.invalidate();
            }
            WM_DPICHANGED => {
                if let Some(g) = &self.gfx {
                    g.set_dpi((wparam.0 & 0xFFFF) as u32);
                }
                self.update_edit_font();
                // SAFETY: WM_DPICHANGED の lParam
                unsafe { window::apply_suggested_rect(hwnd, lparam) };
            }
            WM_SETCURSOR if (lparam.0 & 0xFFFF) as u32 == HTCLIENT => {
                let (x, y) = window::cursor(hwnd);
                let target = self
                    .drag
                    .as_ref()
                    .map(|d| d.target)
                    .or_else(|| self.hit(x, y));
                let cursor = match target {
                    Some(T::ColumnWidth) => IDC_SIZEWE,
                    Some(T::PickPanel) | None => IDC_ARROW,
                    Some(t) if self.enabled(t) => IDC_HAND,
                    _ => IDC_ARROW,
                };
                window::set_cursor(cursor);
                return Some(LRESULT(1));
            }
            WM_MOUSEMOVE => {
                let (x, y) = window::point(hwnd, lparam);
                self.on_move(x, y);
            }
            WM_MOUSELEAVE => {
                self.tracking_leave = false;
                self.hover = None;
                self.invalidate();
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let (x, y) = window::point(hwnd, lparam);
                self.on_down(x, y);
            }
            WM_LBUTTONUP => {
                let (x, y) = window::point(hwnd, lparam);
                self.on_up(x, y);
            }
            WM_CAPTURECHANGED => {
                self.drag = None;
                self.pressed = None;
                self.invalidate();
            }
            WM_MOUSEWHEEL => {
                let (x, y) = window::cursor(hwnd);
                self.on_wheel(((wparam.0 >> 16) & 0xFFFF) as i16, x, y);
            }
            WM_DROPFILES => self.on_drop(HDROP(wparam.0 as *mut _)),
            WM_KEYDOWN => match wparam.0 as u16 {
                k if k == VK_ESCAPE.0 => {
                    if self.picker.take().is_some() {
                        self.invalidate();
                    } else {
                        self.finish(false);
                    }
                }
                k if k == VK_RETURN.0 => self.finish(true),
                // Ctrl + Tab で次のタブ、Ctrl + Shift + Tab で前のタブ
                k if k == VK_TAB.0 && key_down(VK_CONTROL.0) => {
                    let back = key_down(VK_SHIFT.0);
                    let n = TABS.len();
                    self.select_tab(if back {
                        (self.tab + n - 1) % n
                    } else {
                        (self.tab + 1) % n
                    });
                    self.invalidate();
                }
                _ => return None,
            },
            WM_CLOSE => self.finish(false),
            _ => return None,
        }
        Some(LRESULT(0))
    }
}
