//! Direct2D / DirectWrite による描画の薄いラッパー。
//!
//! 座標はすべて DIP。レンダーターゲットの DPI をウィンドウの DPI に合わせるので、
//! 物理ピクセルへの変換は Direct2D に任せる。HwndRenderTarget の Present は垂直同期を待つので、
//! アニメーション中は描画のたびに次のフレームを要求するだけで、表示のリフレッシュレートに揃う。

use std::cell::RefCell;
use std::ffi::c_void;

use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{PCWSTR, Result, w};
use windows_numerics::Matrix3x2;

use crate::platform::icon::Pixels;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }

    pub fn contains_point(&self, (px, py): (f32, f32)) -> bool {
        self.contains(px, py)
    }

    pub fn inset(&self, dx: f32, dy: f32) -> Self {
        Self::new(
            self.x + dx,
            self.y + dy,
            (self.w - 2.0 * dx).max(0.0),
            (self.h - 2.0 * dy).max(0.0),
        )
    }

    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.x,
            top: self.y,
            right: self.x + self.w,
            bottom: self.y + self.h,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color(pub f32, pub f32, pub f32, pub f32);

impl Color {
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self(
            r as f32 / 255.0,
            g as f32 / 255.0,
            b as f32 / 255.0,
            a as f32 / 255.0,
        )
    }

    pub fn with_alpha(self, a: f32) -> Self {
        Self(self.0, self.1, self.2, a)
    }

    fn d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F {
            r: self.0,
            g: self.1,
            b: self.2,
            a: self.3,
        }
    }
}

#[derive(Clone, Copy)]
pub enum TextStyle {
    /// アイテム名 (左寄せ・縦中央・末尾省略)
    Item,
    ItemBold,
    /// 上部と下部の小さな文字 (中央寄せ)
    Small,
    /// 記号フォントのアイコン (中央寄せ)
    Glyph,
    /// 設定画面などの見出し (左寄せ・やや大きく太い)
    Heading,
    /// 項目名など (左寄せ・縦中央・末尾省略)
    Label,
    /// ボタンや値の表示 (中央寄せ・縦中央・末尾省略)
    Value,
    /// 補足説明 (左寄せ・上揃え・折り返し)
    Caption,
    /// 正方形ボタンの名前 (中央寄せ・上揃え・折り返し・末尾省略)。大きさは [`Gfx::tile_text`] で指定する
    Tile,
    TileBold,
    // ── 情報エリア (スキンの表示用の字体) ──
    /// 時計の時・分 (細字・大)
    Dial,
    /// 時計の秒など、大きな数字に添える数字 (細字)
    DialSmall,
    /// 刻印風の小さな見出し (左寄せ・やや太字)
    Engrave,
    /// 計器の数値 (右寄せ)
    Readout,
    /// ドライブの空き容量 (右寄せ・小)
    ReadoutSmall,
    /// Hi-Fi スキンの時計の数字 (同梱の数字だけの字体。中央寄せ。大きさは [`Gfx::text_size`] で指定)
    Clock,
}

/// 文字の付加的な描き方 ([`Gfx::text_fx`])。
#[derive(Clone, Copy, Default)]
pub struct TextFx {
    /// 数字の幅を揃える (値が変わっても位置が揺れない)
    pub tabular: bool,
    /// 字間 (DIP)。刻印風の見出しに使う
    pub tracking: f32,
}

/// 作った時のレンダーターゲットの世代とスキンを表す値付きのビットマップ ([`Gfx::refresh_bitmap`] で更新する)。
pub type CachedBitmap = Option<(u64, ID2D1Bitmap)>;

/// スキンの字体で作る文字の書式 (記号フォントは除く)。
struct Fonts {
    family: String,
    item: IDWriteTextFormat,
    item_bold: IDWriteTextFormat,
    small: IDWriteTextFormat,
    heading: IDWriteTextFormat,
    label: IDWriteTextFormat,
    value: IDWriteTextFormat,
    caption: IDWriteTextFormat,
    tile: IDWriteTextFormat,
    tile_bold: IDWriteTextFormat,
    dial: IDWriteTextFormat,
    dial_small: IDWriteTextFormat,
    engrave: IDWriteTextFormat,
    readout: IDWriteTextFormat,
    readout_small: IDWriteTextFormat,
}

/// `candidates` のうち最初にインストールされている字体 (無ければ先頭、空なら Segoe UI)。
fn pick_font(dwrite: &IDWriteFactory, candidates: &[&str]) -> String {
    candidates
        .iter()
        .find(|f| has_font(dwrite, f))
        .or(candidates.first())
        .copied()
        .unwrap_or("Segoe UI")
        .to_owned()
}

impl Fonts {
    /// スキンの字体の候補のうち、最初にインストールされているもので作る。
    fn new(dwrite: &IDWriteFactory, palette: &crate::skin::Palette) -> Result<Self> {
        let family = pick_font(dwrite, palette.fonts);
        let wide = crate::platform::wide::to_wide(&family);
        let ui = PCWSTR(wide.as_ptr());
        let display_wide =
            crate::platform::wide::to_wide(&pick_font(dwrite, palette.display_fonts));
        let display = PCWSTR(display_wide.as_ptr());
        let right = DWRITE_TEXT_ALIGNMENT_TRAILING;
        let (left, center) = (DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_CENTER);
        let (normal, bold) = (DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_BOLD);
        // SAFETY: テキスト書式の生成 (wide は呼び出し中有効)
        unsafe {
            let f = Self {
                item: text_format(dwrite, ui, normal, 13.0, left, false)?,
                item_bold: text_format(dwrite, ui, bold, 13.0, left, false)?,
                small: text_format(dwrite, ui, normal, 12.0, center, false)?,
                heading: text_format(dwrite, ui, DWRITE_FONT_WEIGHT_SEMI_BOLD, 17.0, left, false)?,
                label: text_format(dwrite, ui, normal, 13.0, left, false)?,
                value: text_format(dwrite, ui, normal, 13.0, center, false)?,
                caption: text_format(dwrite, ui, normal, 12.0, left, true)?,
                tile: text_format(dwrite, ui, normal, 12.0, center, true)?,
                tile_bold: text_format(dwrite, ui, bold, 12.0, center, true)?,
                dial: text_format(dwrite, display, DWRITE_FONT_WEIGHT_LIGHT, 30.0, left, false)?,
                dial_small: text_format(
                    dwrite,
                    display,
                    DWRITE_FONT_WEIGHT_LIGHT,
                    15.0,
                    left,
                    false,
                )?,
                engrave: text_format(
                    dwrite,
                    display,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    9.5,
                    left,
                    false,
                )?,
                readout: text_format(
                    dwrite,
                    display,
                    DWRITE_FONT_WEIGHT_LIGHT,
                    16.0,
                    right,
                    false,
                )?,
                readout_small: text_format(dwrite, display, normal, 11.0, right, false)?,
                family,
            };
            // 正方形ボタンの名前は文字単位でも折り返す (長い英単語が枠からはみ出さないように)
            for t in [&f.tile, &f.tile_bold] {
                t.SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK)?;
            }
            for t in [
                &f.item,
                &f.item_bold,
                &f.label,
                &f.value,
                &f.small,
                &f.tile,
                &f.tile_bold,
            ] {
                let sign = dwrite.CreateEllipsisTrimmingSign(t)?;
                t.SetTrimming(
                    &DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        delimiter: 0,
                        delimiterCount: 0,
                    },
                    &sign,
                )?;
            }
            Ok(f)
        }
    }
}

pub struct Gfx {
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
    wic: IWICImagingFactory,
    target: Option<ID2D1HwndRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    fonts: Fonts,
    /// 字体を作った時のスキンの番号
    fonts_skin: usize,
    glyph: IDWriteTextFormat,
    /// 数字の幅を揃える字形の指定 ([`TextFx::tabular`])
    tabular: Option<IDWriteTypography>,
    /// 同梱の時計の数字の字体 (Windows 10 1709 より前などで作れなければ None。その時は細字の字体で代用)
    clock: Option<IDWriteTextFormat>,
    /// 計算で作ったビットマップ (Hi-Fi スキンの地やキー) の使い回し: (鍵, 世代, ビットマップ)
    generated: RefCell<Vec<(u64, u64, ID2D1Bitmap)>>,
    /// レンダーターゲットを作り直すたびに増える。ビットマップはこの世代のものだけ有効
    pub generation: u64,
}

impl Gfx {
    pub fn new() -> Result<Self> {
        // SAFETY: COM/D2D/DWrite のファクトリ生成
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let glyph_family = if has_font(&dwrite, "Segoe Fluent Icons") {
                w!("Segoe Fluent Icons")
            } else {
                w!("Segoe MDL2 Assets")
            };
            let glyph = text_format(
                &dwrite,
                glyph_family,
                DWRITE_FONT_WEIGHT_NORMAL,
                14.0,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                false,
            )?;
            let fonts_skin = crate::skin::current_index();
            let fonts = Fonts::new(&dwrite, crate::skin::palette())?;
            let clock = clock_format(&dwrite);
            let tabular = dwrite.CreateTypography().ok().filter(|t| {
                t.AddFontFeature(DWRITE_FONT_FEATURE {
                    nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                    parameter: 1,
                })
                .is_ok()
            });
            Ok(Self {
                d2d,
                dwrite,
                wic,
                target: None,
                brush: None,
                fonts,
                fonts_skin,
                glyph,
                tabular,
                clock,
                generated: RefCell::new(Vec::new()),
                generation: 0,
            })
        }
    }

    /// いまの文字の字体名 (ネイティブの入力欄にも同じ字体を使うため)。
    pub fn font_family(&self) -> &str {
        &self.fonts.family
    }

    /// スキンが変わっていれば字体を作り直す。
    fn sync_skin(&mut self) {
        let skin = crate::skin::current_index();
        if skin == self.fonts_skin {
            return;
        }
        match Fonts::new(&self.dwrite, crate::skin::palette()) {
            Ok(f) => self.fonts = f,
            Err(e) => crate::log::write(&format!("スキンの字体を作れません: {e}")),
        }
        self.fonts_skin = skin;
    }

    fn format(&self, style: TextStyle) -> &IDWriteTextFormat {
        match style {
            TextStyle::Item => &self.fonts.item,
            TextStyle::ItemBold => &self.fonts.item_bold,
            TextStyle::Small => &self.fonts.small,
            TextStyle::Glyph => &self.glyph,
            TextStyle::Heading => &self.fonts.heading,
            TextStyle::Label => &self.fonts.label,
            TextStyle::Value => &self.fonts.value,
            TextStyle::Caption => &self.fonts.caption,
            TextStyle::Tile => &self.fonts.tile,
            TextStyle::TileBold => &self.fonts.tile_bold,
            TextStyle::Dial => &self.fonts.dial,
            TextStyle::DialSmall => &self.fonts.dial_small,
            TextStyle::Engrave => &self.fonts.engrave,
            TextStyle::Readout => &self.fonts.readout,
            TextStyle::ReadoutSmall => &self.fonts.readout_small,
            TextStyle::Clock => self.clock.as_ref().unwrap_or(&self.fonts.dial),
        }
    }

    /// 文字列を `max_width` 以内に配置した時の (幅, 高さ)。折り返す書式では高さが伸びる。
    pub fn measure(&self, s: &str, style: TextStyle, max_width: f32) -> (f32, f32) {
        let text: Vec<u16> = s.encode_utf16().collect();
        // SAFETY: テキストレイアウトの生成と計測のみ
        unsafe {
            let Ok(layout) =
                self.dwrite
                    .CreateTextLayout(&text, self.format(style), max_width, 10_000.0)
            else {
                return (0.0, 0.0);
            };
            let mut m = DWRITE_TEXT_METRICS::default();
            if layout.GetMetrics(&mut m).is_err() {
                return (0.0, 0.0);
            }
            (m.widthIncludingTrailingWhitespace, m.height)
        }
    }

    /// レンダーターゲットが無ければ作る。描画の始めに呼ぶので、スキンの字体の追従もここで行う。
    pub fn ensure_target(&mut self, hwnd: HWND) -> Result<()> {
        self.sync_skin();
        if self.target.is_some() {
            return Ok(());
        }
        // SAFETY: 有効なウィンドウに対するレンダーターゲット生成
        unsafe {
            let mut rc = RECT::default();
            GetClientRect(hwnd, &mut rc)?;
            let dpi = GetDpiForWindow(hwnd).max(96) as f32;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi,
                dpiY: dpi,
                ..Default::default()
            };
            let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd,
                pixelSize: D2D_SIZE_U {
                    width: (rc.right - rc.left) as u32,
                    height: (rc.bottom - rc.top) as u32,
                },
                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
            };
            let target = self.d2d.CreateHwndRenderTarget(&props, &hwnd_props)?;
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            self.brush = Some(target.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)?);
            self.target = Some(target);
            self.generation += 1;
        }
        Ok(())
    }

    pub fn resize(&self, width: u32, height: u32) {
        if let Some(t) = &self.target {
            // SAFETY: 有効なレンダーターゲット
            let _ = unsafe { t.Resize(&D2D_SIZE_U { width, height }) };
        }
    }

    pub fn set_dpi(&self, dpi: u32) {
        if let Some(t) = &self.target {
            // SAFETY: 有効なレンダーターゲット
            unsafe { t.SetDpi(dpi as f32, dpi as f32) };
        }
    }

    pub fn begin(&self, clear: Color) {
        if let Some(t) = &self.target {
            // SAFETY: 描画開始
            unsafe {
                t.BeginDraw();
                t.SetTransform(&Matrix3x2::identity());
                t.Clear(Some(&clear.d2d()));
            }
        }
    }

    /// 描画を確定する。デバイス消失時はターゲットを破棄し、次回に作り直させる。
    pub fn end(&mut self) {
        if let Some(t) = &self.target {
            // SAFETY: 描画終了
            if let Err(e) = unsafe { t.EndDraw(None, None) }
                && e.code() == D2DERR_RECREATE_TARGET
            {
                self.target = None;
                self.brush = None;
            }
        }
    }

    fn brush(&self, color: Color) -> Option<&ID2D1SolidColorBrush> {
        let b = self.brush.as_ref()?;
        // SAFETY: 有効なブラシ
        unsafe { b.SetColor(&color.d2d()) };
        Some(b)
    }

    pub fn fill_round(&self, r: Rect, radius: f32, color: Color) {
        if let (Some(t), Some(b)) = (&self.target, self.brush(color)) {
            let rr = D2D1_ROUNDED_RECT {
                rect: r.d2d(),
                radiusX: radius,
                radiusY: radius,
            };
            // SAFETY: 描画中のターゲットへの描画
            unsafe { t.FillRoundedRectangle(&rr, b) };
        }
    }

    pub fn fill_rect(&self, r: Rect, color: Color) {
        if let (Some(t), Some(b)) = (&self.target, self.brush(color)) {
            // SAFETY: 描画中のターゲットへの描画
            unsafe { t.FillRectangle(&r.d2d(), b) };
        }
    }

    pub fn stroke_round(&self, r: Rect, radius: f32, color: Color, width: f32) {
        if let (Some(t), Some(b)) = (&self.target, self.brush(color)) {
            // 線の中心が矩形の内側に来るようにする
            let rr = D2D1_ROUNDED_RECT {
                rect: r.inset(width / 2.0, width / 2.0).d2d(),
                radiusX: radius,
                radiusY: radius,
            };
            // SAFETY: 描画中のターゲットへの描画
            unsafe { t.DrawRoundedRectangle(&rr, b, width, None) };
        }
    }

    pub fn text(&self, s: &str, r: Rect, color: Color, style: TextStyle) {
        let format = self.format(style);
        if let (Some(t), Some(b)) = (&self.target, self.brush(color)) {
            let text: Vec<u16> = s.encode_utf16().collect();
            // SAFETY: 描画中のターゲットへの描画
            unsafe {
                t.DrawText(
                    &text,
                    format,
                    &r.d2d(),
                    b,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                )
            };
        }
    }

    /// 文字の大きさと行の高さを指定して描く (正方形ボタンの名前用)。`r` からはみ出す行は描かず、
    /// 最後に収まる行の末尾を省略記号にする。
    pub fn tile_text(
        &self,
        s: &str,
        r: Rect,
        color: Color,
        style: TextStyle,
        size: f32,
        line_height: f32,
    ) {
        let (Some(t), Some(b)) = (&self.target, self.brush(color)) else {
            return;
        };
        let text: Vec<u16> = s.encode_utf16().collect();
        // SAFETY: テキストレイアウトの生成と描画中のターゲットへの描画
        unsafe {
            let Ok(layout) =
                self.dwrite
                    .CreateTextLayout(&text, self.format(style), r.w.max(1.0), r.h.max(1.0))
            else {
                return;
            };
            let all = DWRITE_TEXT_RANGE {
                startPosition: 0,
                length: text.len() as u32,
            };
            let _ = layout.SetFontSize(size, all);
            // 行の高さを固定して、字体によらず決まった行数が収まるようにする
            let _ = layout.SetLineSpacing(
                DWRITE_LINE_SPACING_METHOD_UNIFORM,
                line_height,
                line_height * 0.8,
            );
            t.DrawTextLayout(
                windows_numerics::Vector2 { X: r.x, Y: r.y },
                &layout,
                b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
    }

    /// 字形の指定 ([`TextFx`]) を付けたテキストレイアウト。
    fn fx_layout(
        &self,
        text: &[u16],
        style: TextStyle,
        fx: TextFx,
        w: f32,
        h: f32,
    ) -> Option<IDWriteTextLayout> {
        // SAFETY: テキストレイアウトの生成と設定のみ
        unsafe {
            let layout = self
                .dwrite
                .CreateTextLayout(text, self.format(style), w.max(1.0), h.max(1.0))
                .ok()?;
            let all = DWRITE_TEXT_RANGE {
                startPosition: 0,
                length: text.len() as u32,
            };
            if fx.tabular
                && let Some(t) = &self.tabular
            {
                let _ = layout.SetTypography(t, all);
            }
            if fx.tracking != 0.0
                && let Ok(l1) = windows_core::Interface::cast::<IDWriteTextLayout1>(&layout)
            {
                let _ = l1.SetCharacterSpacing(0.0, fx.tracking, 0.0, all);
            }
            Some(layout)
        }
    }

    /// [`TextFx`] を付けて描く。
    pub fn text_fx(&self, s: &str, r: Rect, color: Color, style: TextStyle, fx: TextFx) {
        let (Some(t), Some(b)) = (&self.target, self.brush(color)) else {
            return;
        };
        let text: Vec<u16> = s.encode_utf16().collect();
        let Some(layout) = self.fx_layout(&text, style, fx, r.w, r.h) else {
            return;
        };
        // SAFETY: 描画中のターゲットへの描画
        unsafe {
            t.DrawTextLayout(
                windows_numerics::Vector2 { X: r.x, Y: r.y },
                &layout,
                b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
    }

    /// [`TextFx`] を付けた時の 1 行の幅 (DIP)。
    pub fn measure_fx(&self, s: &str, style: TextStyle, fx: TextFx) -> f32 {
        let text: Vec<u16> = s.encode_utf16().collect();
        let Some(layout) = self.fx_layout(&text, style, fx, 10_000.0, 1_000.0) else {
            return 0.0;
        };
        let mut m = DWRITE_TEXT_METRICS::default();
        // SAFETY: 計測のみ
        if unsafe { layout.GetMetrics(&mut m) }.is_err() {
            return 0.0;
        }
        m.widthIncludingTrailingWhitespace
    }

    /// 折れ線グラフ。`values` (0.0～1.0、古い順) を `r` の右端を最新として `capacity` 件分の幅に並べ、
    /// 線の下を `fill` で塗る。
    pub fn graph(
        &self,
        r: Rect,
        values: &[f32],
        capacity: usize,
        line: Color,
        fill: Color,
        width: f32,
    ) {
        let Some(t) = &self.target else { return };
        if values.len() < 2 || capacity < 2 {
            return;
        }
        let step = r.w / (capacity - 1) as f32;
        let n = values.len();
        let points: Vec<windows_numerics::Vector2> = values
            .iter()
            .enumerate()
            .map(|(i, v)| windows_numerics::Vector2 {
                X: r.x + r.w - (n - 1 - i) as f32 * step,
                Y: r.y + r.h - v.clamp(0.0, 1.0) * r.h,
            })
            .collect();
        let bottom = r.y + r.h;
        // SAFETY: パスの生成と描画中のターゲットへの描画
        unsafe {
            let build = |closed: bool| -> Option<ID2D1PathGeometry> {
                let path = self.d2d.CreatePathGeometry().ok()?;
                let sink = path.Open().ok()?;
                if closed {
                    sink.BeginFigure(
                        windows_numerics::Vector2 {
                            X: points[0].X,
                            Y: bottom,
                        },
                        D2D1_FIGURE_BEGIN_FILLED,
                    );
                    sink.AddLines(&points);
                    sink.AddLine(windows_numerics::Vector2 {
                        X: points[n - 1].X,
                        Y: bottom,
                    });
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                } else {
                    sink.BeginFigure(points[0], D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddLines(&points[1..]);
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                }
                sink.Close().ok()?;
                Some(path)
            };
            if fill.3 > 0.0
                && let (Some(area), Some(b)) = (build(true), self.brush(fill))
            {
                t.FillGeometry(&area, b, None);
            }
            if let (Some(path), Some(b)) = (build(false), self.brush(line)) {
                t.DrawGeometry(&path, b, width, None);
            }
        }
    }

    /// 文字の大きさを指定して描く (時計の数字など)。
    pub fn text_size(&self, s: &str, r: Rect, color: Color, style: TextStyle, size: f32) {
        let (Some(t), Some(b)) = (&self.target, self.brush(color)) else {
            return;
        };
        let text: Vec<u16> = s.encode_utf16().collect();
        // SAFETY: テキストレイアウトの生成と描画中のターゲットへの描画
        unsafe {
            let Ok(layout) =
                self.dwrite
                    .CreateTextLayout(&text, self.format(style), r.w.max(1.0), r.h.max(1.0))
            else {
                return;
            };
            let _ = layout.SetFontSize(
                size,
                DWRITE_TEXT_RANGE {
                    startPosition: 0,
                    length: text.len() as u32,
                },
            );
            t.DrawTextLayout(
                windows_numerics::Vector2 { X: r.x, Y: r.y },
                &layout,
                b,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
    }

    /// 上から下へのグラデーションで角丸を塗る。
    pub fn fill_round_vgrad(&self, r: Rect, radius: f32, top: Color, bottom: Color) {
        self.fill_round_stops(r, radius, &[(0.0, top), (1.0, bottom)]);
    }

    /// 上から下へ、位置 (0..1) と色の組で決めたグラデーションで角丸を塗る。
    pub fn fill_round_stops(&self, r: Rect, radius: f32, stops: &[(f32, Color)]) {
        let Some(t) = &self.target else { return };
        let stops: Vec<D2D1_GRADIENT_STOP> = stops
            .iter()
            .map(|(p, c)| D2D1_GRADIENT_STOP {
                position: *p,
                color: c.d2d(),
            })
            .collect();
        // SAFETY: ブラシの生成と描画中のターゲットへの描画
        unsafe {
            let Ok(collection) =
                t.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
            else {
                return;
            };
            let Ok(brush) = t.CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: windows_numerics::Vector2 { X: r.x, Y: r.y },
                    endPoint: windows_numerics::Vector2 {
                        X: r.x,
                        Y: r.y + r.h,
                    },
                },
                None,
                &collection,
            ) else {
                return;
            };
            let rr = D2D1_ROUNDED_RECT {
                rect: r.d2d(),
                radiusX: radius,
                radiusY: radius,
            };
            t.FillRoundedRectangle(&rr, &brush);
        }
    }

    /// 円を塗る。
    pub fn fill_circle(&self, cx: f32, cy: f32, radius: f32, color: Color) {
        self.fill_round(
            Rect::new(cx - radius, cy - radius, radius * 2.0, radius * 2.0),
            radius,
            color,
        );
    }

    /// 1 DIP あたりの物理画素数 (レンダーターゲットの DPI から)。
    pub fn scale(&self) -> f32 {
        let Some(t) = &self.target else { return 1.0 };
        let (mut x, mut y) = (96.0f32, 96.0f32);
        // SAFETY: 参照のみ
        unsafe { t.GetDpi(&mut x, &mut y) };
        (x / 96.0).max(0.5)
    }

    /// 計算で作るビットマップを鍵ごとに使い回す。今のレンダーターゲットで作ったものがなければ
    /// `make` で画素を作ってビットマップにする (古いものから捨て、最大 8 個まで持つ)。
    pub fn generated(
        &self,
        key: u64,
        make: impl FnOnce() -> Option<Pixels>,
    ) -> Option<ID2D1Bitmap> {
        let mut cache = self.generated.borrow_mut();
        if let Some(i) = cache
            .iter()
            .position(|(k, g, _)| *k == key && *g == self.generation)
        {
            let entry = cache.remove(i);
            let bitmap = entry.2.clone();
            cache.push(entry);
            return Some(bitmap);
        }
        let bitmap = self.create_bitmap(&make()?)?;
        cache.retain(|(_, g, _)| *g == self.generation);
        if cache.len() >= 8 {
            cache.remove(0);
        }
        cache.push((key, self.generation, bitmap.clone()));
        Some(bitmap)
    }

    /// PNG などの画像のバイト列を、乗算済み BGRA の画素にする。
    pub fn decode_image(&self, bytes: &[u8]) -> Option<Pixels> {
        // SAFETY: WIC によるメモリ上の画像の読み込みと変換
        unsafe {
            let stream = self.wic.CreateStream().ok()?;
            stream.InitializeFromMemory(bytes).ok()?;
            let decoder = self
                .wic
                .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
                .ok()?;
            let frame = decoder.GetFrame(0).ok()?;
            let converter = self.wic.CreateFormatConverter().ok()?;
            converter
                .Initialize(
                    &frame,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeMedianCut,
                )
                .ok()?;
            let (mut w, mut h) = (0u32, 0u32);
            converter.GetSize(&mut w, &mut h).ok()?;
            let mut data = vec![0u8; (w * h * 4) as usize];
            converter
                .CopyPixels(std::ptr::null(), w * 4, &mut data)
                .ok()?;
            Some(Pixels {
                width: w as i32,
                height: h as i32,
                data,
            })
        }
    }

    /// 上部・下部の小さな文字の描画幅 (DIP)。
    pub fn measure_small(&self, s: &str) -> f32 {
        self.measure(s, TextStyle::Small, 10_000.0).0
    }

    /// 中心 (cx, cy) を軸に `degrees` 回転させて描く範囲を開始する。
    pub fn rotate(&self, degrees: f32, cx: f32, cy: f32) {
        if let Some(t) = &self.target {
            let (s, c) = degrees.to_radians().sin_cos();
            let m = Matrix3x2 {
                M11: c,
                M12: s,
                M21: -s,
                M22: c,
                M31: cx - c * cx + s * cy,
                M32: cy - s * cx - c * cy,
            };
            // SAFETY: 変換行列の設定
            unsafe { t.SetTransform(&m) };
        }
    }

    pub fn reset_transform(&self) {
        if let Some(t) = &self.target {
            // SAFETY: 変換行列の設定
            unsafe { t.SetTransform(&Matrix3x2::identity()) };
        }
    }

    pub fn push_clip(&self, r: Rect) {
        if let Some(t) = &self.target {
            // SAFETY: 描画中のターゲットへのクリップ設定 (pop_clip と対で使う)
            unsafe { t.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_ALIASED) };
        }
    }

    pub fn pop_clip(&self) {
        if let Some(t) = &self.target {
            // SAFETY: push_clip と対
            unsafe { t.PopAxisAlignedClip() };
        }
    }

    pub fn bitmap(&self, bmp: &ID2D1Bitmap, r: Rect, opacity: f32) {
        if let Some(t) = &self.target {
            // SAFETY: 描画中のターゲットへの描画
            unsafe {
                t.DrawBitmap(
                    bmp,
                    Some(&r.d2d()),
                    opacity,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                )
            };
        }
    }

    /// 画像を中央基準で `r` 全体を覆うよう拡大・切り抜きして描く。
    pub fn bitmap_cover(&self, bmp: &ID2D1Bitmap, r: Rect) {
        let Some(t) = &self.target else { return };
        // SAFETY: 描画中のターゲットへの描画
        unsafe {
            let size = bmp.GetSize();
            if size.width <= 0.0 || size.height <= 0.0 {
                return;
            }
            let scale = (r.w / size.width).max(r.h / size.height);
            let (sw, sh) = (r.w / scale, r.h / scale);
            let src = D2D_RECT_F {
                left: (size.width - sw) / 2.0,
                top: (size.height - sh) / 2.0,
                right: (size.width + sw) / 2.0,
                bottom: (size.height + sh) / 2.0,
            };
            t.DrawBitmap(
                bmp,
                Some(&r.d2d()),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                Some(&src),
            );
        }
    }

    /// ビットマップの一部 `src` (x, y, w, h: ビットマップの画素) を `dest` へ引き伸ばして描く。
    /// `src` がビットマップの外にはみ出す分は描かない (描き先もその割合で縮める)。
    pub fn bitmap_part(&self, bmp: &ID2D1Bitmap, dest: Rect, src: (f32, f32, f32, f32)) {
        self.bitmap_part_alpha(bmp, dest, src, 1.0);
    }

    /// [`Gfx::bitmap_part`] の不透明度付き。
    pub fn bitmap_part_alpha(
        &self,
        bmp: &ID2D1Bitmap,
        dest: Rect,
        src: (f32, f32, f32, f32),
        opacity: f32,
    ) {
        let Some(t) = &self.target else { return };
        let (sx, sy, sw, sh) = src;
        if sw <= 0.0 || sh <= 0.0 {
            return;
        }
        // SAFETY: 描画中のターゲットへの描画
        unsafe {
            let size = bmp.GetSize();
            let (x0, y0) = (sx.max(0.0), sy.max(0.0));
            let (x1, y1) = ((sx + sw).min(size.width), (sy + sh).min(size.height));
            if x1 <= x0 || y1 <= y0 {
                return;
            }
            let (kx, ky) = (dest.w / sw, dest.h / sh);
            let d = Rect::new(
                dest.x + (x0 - sx) * kx,
                dest.y + (y0 - sy) * ky,
                (x1 - x0) * kx,
                (y1 - y0) * ky,
            );
            let s = D2D_RECT_F {
                left: x0,
                top: y0,
                right: x1,
                bottom: y1,
            };
            t.DrawBitmap(
                bmp,
                Some(&d.d2d()),
                opacity,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                Some(&s),
            );
        }
    }

    /// `cache` が今のレンダーターゲットの世代・スキンで作ったものでなければ、`pixels` から作り直す
    /// (レンダーターゲットを作り直すと、古いビットマップは使えなくなる)。
    /// アイコン用で、スキンがアイコンの単色化を指定していればその色にする。
    pub fn refresh_bitmap(&self, cache: &mut CachedBitmap, pixels: Option<&Pixels>) {
        let key = self.generation << 8 | crate::skin::current_index() as u64;
        if cache.as_ref().is_none_or(|(k, _)| *k != key) {
            let tint = crate::skin::palette().icon_tint;
            *cache = pixels
                .and_then(|p| match tint {
                    Some(c) => self.create_bitmap(&crate::skin::tinted(p, c)),
                    None => self.create_bitmap(p),
                })
                .map(|b| (key, b));
        }
    }

    /// BGRA (乗算済み) の画素からビットマップを作る。
    pub fn create_bitmap(&self, p: &Pixels) -> Option<ID2D1Bitmap> {
        let t = self.target.as_ref()?;
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        // SAFETY: 画素バッファは width*height*4 バイト
        unsafe {
            t.CreateBitmap(
                D2D_SIZE_U {
                    width: p.width as u32,
                    height: p.height as u32,
                },
                Some(p.data.as_ptr() as *const c_void),
                (p.width * 4) as u32,
                &props,
            )
            .ok()
        }
    }

    /// 画像ファイルを読み込む。読めなければ None (背景なしとして扱う)。
    pub fn load_image(&self, path: &str) -> Option<ID2D1Bitmap> {
        let t = self.target.as_ref()?;
        let frame = crate::backdrop::open_frame(&self.wic, path)?;
        // SAFETY: WIC による形式変換とビットマップ化
        unsafe {
            let converter = self.wic.CreateFormatConverter().ok()?;
            converter
                .Initialize(
                    &frame,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeMedianCut,
                )
                .ok()?;
            t.CreateBitmapFromWicBitmap(&converter, None).ok()
        }
    }
}

/// 同梱の時計の数字の字体 (assets/fonts/ClockDigits.ttf、Nixie One の数字だけの改変版、OFL 1.1) を
/// メモリから読み込んだ書式。DirectWrite のメモリ上の字体 (Windows 10 1709 以降) を使う。
fn clock_format(dwrite: &IDWriteFactory) -> Option<IDWriteTextFormat> {
    static DATA: &[u8] = include_bytes!("../assets/fonts/ClockDigits.ttf");
    // SAFETY: 字体の読み込みと書式の生成 (データは静的で、読み込み時に複製される)
    unsafe {
        let factory: IDWriteFactory5 = windows_core::Interface::cast(dwrite).ok()?;
        let loader = factory.CreateInMemoryFontFileLoader().ok()?;
        factory.RegisterFontFileLoader(&loader).ok()?;
        let file = loader
            .CreateInMemoryFontFileReference(
                &factory,
                DATA.as_ptr() as *const c_void,
                DATA.len() as u32,
                None,
            )
            .ok()?;
        let builder = factory.CreateFontSetBuilder().ok()?;
        builder.AddFontFile(&file).ok()?;
        let set = builder.CreateFontSet().ok()?;
        let collection: IDWriteFontCollection1 =
            factory.CreateFontCollectionFromFontSet(&set).ok()?;
        let collection: IDWriteFontCollection = windows_core::Interface::cast(&collection).ok()?;
        let format = dwrite
            .CreateTextFormat(
                w!("LaunchPanel Clock Digits"),
                &collection,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                30.0,
                w!("en-us"),
            )
            .ok()?;
        format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER).ok()?;
        format
            .SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_FAR)
            .ok()?;
        format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP).ok()?;
        Some(format)
    }
}

unsafe fn text_format(
    dwrite: &IDWriteFactory,
    family: PCWSTR,
    weight: DWRITE_FONT_WEIGHT,
    size: f32,
    align: DWRITE_TEXT_ALIGNMENT,
    wrap: bool,
) -> Result<IDWriteTextFormat> {
    // SAFETY: テキスト書式の生成
    unsafe {
        let f = dwrite.CreateTextFormat(
            family,
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("ja-jp"),
        )?;
        if wrap {
            // 折り返す文章は上揃え
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
        } else {
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        }
        f.SetTextAlignment(align)?;
        Ok(f)
    }
}

fn has_font(dwrite: &IDWriteFactory, family: &str) -> bool {
    let wide = crate::platform::wide::to_wide(family);
    let family = PCWSTR(wide.as_ptr());
    // SAFETY: システムフォントの検索のみ
    unsafe {
        let mut collection = None;
        if dwrite
            .GetSystemFontCollection(&mut collection, false)
            .is_err()
        {
            return false;
        }
        let Some(collection) = collection else {
            return false;
        };
        let (mut index, mut exists) = (0u32, windows::core::BOOL(0));
        collection
            .FindFamilyName(family, &mut index, &mut exists)
            .is_ok()
            && exists.as_bool()
    }
}
