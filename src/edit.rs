//! アイテムの編集ダイアログ。
//!
//! 名前だけは文字の入力欄 (Windows 標準の EDIT。日本語入力・コピー＆ペーストは OS に任せる)。
//! パスは直接入力させず、ファイル・フォルダー・ブラウザーのリンクのドロップ、
//! またはファイル/フォルダーの選択ダイアログで変更する。ボタンの色は色見本から選ぶ。

use std::cell::RefCell;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, ReleaseCapture, SetCapture, SetFocus, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::{BUTTON_COLORS, Item, ItemButtonSettings, Rgb};
use crate::dialog::{self, Dialog, Surface};
use crate::droptarget::{self, DROP_DONE, DROP_ENTER, DROP_LEAVE, WM_APP_DROP};
use crate::platform::icon::{self, Pixels};
use crate::platform::window;
use crate::render::{CachedBitmap, Color, Gfx, Rect, TextStyle};
use crate::textbox;
use crate::ui::{self, State};

/// 編集ダイアログが閉じた (wParam: 保存なら 1)。結果は [`take_result`] で受け取る。
pub const WM_APP_EDIT: u32 = WM_APP + 15;

const MARGIN: f32 = 24.0;
const FOOTER: f32 = 60.0;
const NAME_FRAME: Rect = Rect::new(MARGIN, 46.0, 0.0, 36.0);
const PATH_BOX_Y: f32 = 146.0;
const PATH_BOX_H: f32 = 68.0;
const BUTTONS_Y: f32 = 262.0;
const COLOR_Y: f32 = 346.0;
const SWATCH_W: f32 = 44.0;
const SWATCH_H: f32 = 30.0;
const EDIT_ID: usize = 100;

/// 保存された (アイテム ID, 名前, パス, ボタンの色番号)。
pub struct EditResult {
    pub id: u64,
    pub name: String,
    pub path: String,
    pub color: usize,
}

thread_local! {
    static RESULT: RefCell<Option<EditResult>> = const { RefCell::new(None) };
}

pub fn take_result() -> Option<EditResult> {
    RESULT.with(|r| r.borrow_mut().take())
}

/// 編集ダイアログを開く。`buttons` は色見本に使うボタンの外観。
pub fn open(owner: HWND, id: u64, item: &Item, buttons: &ItemButtonSettings) -> bool {
    let item = item.clone();
    let palette: [Rgb; BUTTON_COLORS] = std::array::from_fn(|i| buttons.color(i));
    dialog::open(
        owner,
        "アイテムの編集",
        480.0,
        COLOR_Y as f64 + SWATCH_H as f64 + 24.0 + 24.0 + FOOTER as f64,
        move |hwnd| Box::new(EditDialog::new(hwnd, owner, id, item, palette)),
    )
    .is_some()
}

#[derive(Clone, Copy, PartialEq)]
enum T {
    File,
    Folder,
    Color(usize),
    Ok,
    Cancel,
}

struct EditDialog {
    hwnd: HWND,
    owner: HWND,
    id: u64,
    path: String,
    color: usize,
    palette: [Rgb; BUTTON_COLORS],
    name_edit: HWND,
    edit_style: textbox::EditStyle,
    /// 描画先と大きさ
    surface: Surface,
    icon: Option<Pixels>,
    icon_bitmap: CachedBitmap,
    hover: Option<T>,
    pressed: Option<T>,
    drag_over: bool,
    finished: bool,
}

impl EditDialog {
    fn new(hwnd: HWND, owner: HWND, id: u64, item: Item, palette: [Rgb; BUTTON_COLORS]) -> Self {
        let name_edit =
            textbox::create(hwnd, EDIT_ID, &item.name, "空欄ならパスから自動で付けます");
        // Enter (保存) と Esc (キャンセル) を入力欄からも受け付ける
        textbox::forward_enter_esc(name_edit, hwnd);
        droptarget::register(hwnd);
        let mut dialog = Self {
            hwnd,
            owner,
            id,
            path: item.path,
            color: item.color.min(BUTTON_COLORS - 1),
            palette,
            name_edit,
            edit_style: textbox::EditStyle::new(),
            surface: Surface::new(hwnd),
            icon: None,
            icon_bitmap: None,
            hover: None,
            pressed: None,
            drag_over: false,
            finished: false,
        };
        dialog.update_font();
        dialog.place_edit();
        dialog.load_icon();
        // SAFETY: 入力欄へフォーカスを移し、全選択して書き換えやすくする
        unsafe {
            let _ = SetFocus(Some(name_edit));
            SendMessageW(
                name_edit,
                0xB1, /* EM_SETSEL */
                Some(WPARAM(0)),
                Some(LPARAM(-1)),
            );
        }
        dialog
    }

    fn content_width(&self) -> f32 {
        (self.surface.width - MARGIN * 2.0).max(100.0)
    }

    fn name_frame(&self) -> Rect {
        Rect::new(
            NAME_FRAME.x,
            NAME_FRAME.y,
            self.content_width(),
            NAME_FRAME.h,
        )
    }

    fn path_box(&self) -> Rect {
        Rect::new(MARGIN, PATH_BOX_Y, self.content_width(), PATH_BOX_H)
    }

    fn controls(&self) -> Vec<(T, Rect)> {
        let y = self.surface.height - FOOTER + (FOOTER - 32.0) / 2.0;
        let mut v = vec![
            (T::File, Rect::new(MARGIN, BUTTONS_Y, 120.0, 30.0)),
            (T::Folder, Rect::new(MARGIN + 128.0, BUTTONS_Y, 120.0, 30.0)),
        ];
        for i in 0..BUTTON_COLORS {
            v.push((
                T::Color(i),
                Rect::new(
                    MARGIN + i as f32 * (SWATCH_W + 10.0),
                    COLOR_Y,
                    SWATCH_W,
                    SWATCH_H,
                ),
            ));
        }
        v.push((
            T::Ok,
            Rect::new(
                self.surface.width - MARGIN - 108.0 * 2.0 + 8.0,
                y,
                100.0,
                32.0,
            ),
        ));
        v.push((
            T::Cancel,
            Rect::new(self.surface.width - MARGIN - 100.0, y, 100.0, 32.0),
        ));
        v
    }

    fn hit(&self, x: f32, y: f32) -> Option<T> {
        self.controls()
            .iter()
            .find(|(_, r)| r.contains(x, y))
            .map(|(t, _)| *t)
    }

    /// DPI に合わせた入力欄のフォント。
    fn update_font(&mut self) {
        // 描画と同じ字体 (スキンによる)
        let family = self
            .surface
            .gfx
            .as_ref()
            .map_or("Segoe UI", |g| g.font_family());
        self.edit_style
            .update_font(&[self.name_edit], window::scale(self.hwnd), family);
    }

    /// 入力欄を枠の内側 (縦中央) に置く。枠は Direct2D で描く。
    fn place_edit(&self) {
        textbox::place(
            self.name_edit,
            self.name_frame(),
            window::scale(self.hwnd),
            true,
        );
    }

    fn load_icon(&mut self) {
        let px = (32.0 * window::scale(self.hwnd)).ceil() as i32;
        self.icon = icon::load(&self.path, px);
        self.icon_bitmap = None;
        self.surface.invalidate();
    }

    fn set_path(&mut self, path: String) {
        if path.trim().is_empty() {
            return;
        }
        self.path = path.trim().to_owned();
        self.load_icon();
    }

    fn browse(&mut self, folder: bool) {
        let title = if folder {
            "フォルダーの選択"
        } else {
            "ファイルの選択"
        };
        if let Some(path) = window::pick_file(self.hwnd, title, &[], folder) {
            self.set_path(path);
        }
    }

    fn finish(&mut self, ok: bool) {
        if self.finished {
            return;
        }
        self.finished = true;
        if ok {
            // 名前が空欄なら、パスから自動で付け直す
            let name = textbox::text(self.name_edit);
            let name = if name.is_empty() {
                crate::items::default_name(&self.path)
            } else {
                name
            };
            RESULT.with(|r| {
                *r.borrow_mut() = Some(EditResult {
                    id: self.id,
                    name,
                    path: self.path.clone(),
                    color: self.color,
                })
            });
        }
        droptarget::revoke(self.hwnd);
        // SAFETY: 本体への通知とダイアログの破棄
        unsafe {
            let _ = PostMessageW(
                Some(self.owner),
                WM_APP_EDIT,
                WPARAM(ok as usize),
                LPARAM(0),
            );
        }
        dialog::close(self.hwnd);
    }

    /// 1 フレームを描く: 名前の欄、パスの欄、ボタンの色、操作部品。
    fn draw(&mut self) {
        let Some(gfx) = &mut self.surface.gfx else {
            return;
        };
        if gfx.ensure_target(self.hwnd).is_err() {
            return;
        }
        gfx.refresh_bitmap(&mut self.icon_bitmap, self.icon.as_ref());
        let Some(gfx) = self.surface.gfx.as_ref() else {
            return;
        };
        gfx.begin(ui::pal().bg);
        self.draw_name(gfx);
        self.draw_path(gfx);
        self.draw_color_caption(gfx);
        self.draw_controls(gfx);
        if let Some(g) = &mut self.surface.gfx {
            g.end();
        }
    }

    /// 名前の見出し・入力欄の枠 (フォーカス中は強調)・説明。入力欄そのものは OS が描く。
    fn draw_name(&self, gfx: &Gfx) {
        let cw = self.content_width();
        gfx.text(
            "名前",
            Rect::new(MARGIN, 16.0, cw, 26.0),
            ui::pal().text,
            TextStyle::Label,
        );
        let frame = self.name_frame();
        // SAFETY: フォーカスの参照
        let focused = unsafe { GetFocus() } == self.name_edit;
        gfx.fill_round(frame, ui::rad(6.0), ui::pal().control);
        gfx.stroke_round(
            frame,
            ui::rad(6.0),
            if focused {
                ui::pal().accent
            } else {
                ui::pal().border
            },
            if focused { 1.5 } else { 1.0 },
        );
        gfx.text(
            "空欄にすると、パスから自動で名前を付けます。",
            Rect::new(MARGIN, frame.y + frame.h + 6.0, cw, 20.0),
            ui::pal().muted,
            TextStyle::Caption,
        );
    }

    /// パスの見出し・アイコンとパスの欄 (ドロップを受け付ける間は強調)・説明。
    fn draw_path(&self, gfx: &Gfx) {
        let cw = self.content_width();
        gfx.text(
            "パスまたは URL",
            Rect::new(MARGIN, PATH_BOX_Y - 30.0, cw, 26.0),
            ui::pal().text,
            TextStyle::Label,
        );
        let pb = self.path_box();
        gfx.fill_round(pb, ui::rad(8.0), ui::pal().panel);
        gfx.stroke_round(
            pb,
            ui::rad(8.0),
            if self.drag_over {
                ui::pal().accent
            } else {
                ui::pal().border
            },
            if self.drag_over { 2.0 } else { 1.0 },
        );
        if let Some((_, b)) = &self.icon_bitmap {
            gfx.bitmap(
                b,
                Rect::new(pb.x + 14.0, pb.y + (pb.h - 32.0) / 2.0, 32.0, 32.0),
                1.0,
            );
        }
        let text_r = Rect::new(pb.x + 58.0, pb.y + 10.0, pb.w - 70.0, pb.h - 20.0);
        let (_, th) = gfx.measure(&self.path, TextStyle::Caption, text_r.w);
        let text_r = Rect::new(
            text_r.x,
            pb.y + ((pb.h - th) / 2.0).max(8.0),
            text_r.w,
            pb.h - 16.0,
        );
        gfx.push_clip(pb.inset(2.0, 6.0));
        gfx.text(&self.path, text_r, ui::pal().text, TextStyle::Caption);
        gfx.pop_clip();
        gfx.text(
            "ファイル・フォルダー・ブラウザーのリンクをこの画面へドロップするか、選択して変更します。",
            Rect::new(MARGIN, pb.y + pb.h + 8.0, cw, 36.0),
            ui::pal().muted,
            TextStyle::Caption,
        );
    }

    /// ボタンの色の見出しと、選んでいる色の名前。色見本は [`EditDialog::draw_controls`] で描く。
    fn draw_color_caption(&self, gfx: &Gfx) {
        let cw = self.content_width();
        gfx.text(
            "ボタンの色",
            Rect::new(MARGIN, COLOR_Y - 30.0, cw, 26.0),
            ui::pal().text,
            TextStyle::Label,
        );
        gfx.text(
            &format!(
                "{} (それぞれの色は設定画面で変えられます)",
                crate::config::color_label(self.color)
            ),
            Rect::new(MARGIN, COLOR_Y + SWATCH_H + 8.0, cw, 20.0),
            ui::pal().muted,
            TextStyle::Caption,
        );
    }

    /// 操作部品: ファイル・フォルダーの選択、色見本 (選んでいる色は輪と印)、下部の帯の保存・キャンセル。
    fn draw_controls(&self, gfx: &Gfx) {
        gfx.fill_rect(
            Rect::new(
                0.0,
                self.surface.height - FOOTER,
                self.surface.width,
                FOOTER,
            ),
            ui::pal().panel,
        );
        for (t, r) in self.controls() {
            let st = State {
                hover: self.hover == Some(t),
                active: self.pressed == Some(t),
                disabled: false,
            };
            let label = match t {
                T::File => "ファイル...",
                T::Folder => "フォルダー...",
                T::Color(i) => {
                    let c = self.palette[i];
                    ui::swatch(gfx, r, Color::rgba(c.0, c.1, c.2, 255), st);
                    if i == self.color {
                        // 選んでいる色は外側の輪と印で示す
                        gfx.stroke_round(r.inset(-3.0, -3.0), ui::rad(8.0), ui::pal().accent, 2.0);
                        let light =
                            c.0 as u32 * 299 + c.1 as u32 * 587 + c.2 as u32 * 114 > 150_000;
                        let mark = if light { ui::pal().bg } else { ui::pal().text };
                        gfx.text("\u{E73E}", r, mark, TextStyle::Glyph);
                    }
                    continue;
                }
                T::Ok => "保存",
                T::Cancel => "キャンセル",
            };
            ui::button(gfx, r, label, t == T::Ok, st);
        }
    }
}

impl Dialog for EditDialog {
    fn surface(&mut self) -> &mut Surface {
        &mut self.surface
    }

    fn paint(&mut self) {
        self.draw();
    }

    fn on_resized(&mut self) {
        self.place_edit();
    }

    fn on_dpi_changed(&mut self) {
        self.update_font();
    }

    fn on_mouse_leave(&mut self) {
        self.hover = None;
    }

    fn handle(&mut self, hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            // 入力欄を画面の配色にする
            WM_CTLCOLOREDIT => return Some(self.edit_style.on_ctl_color(wparam)),
            WM_COMMAND if (wparam.0 & 0xFFFF) == EDIT_ID => {
                // フォーカスの出入りで枠の色を変える
                self.surface.invalidate();
                return None;
            }
            WM_SETCURSOR
                if (lparam.0 & 0xFFFF) as u32 == HTCLIENT
                    && wparam.0 as isize == hwnd.0 as isize =>
            {
                let (x, y) = window::cursor(hwnd);
                let cursor = if self.hit(x, y).is_some() {
                    IDC_HAND
                } else {
                    IDC_ARROW
                };
                window::set_cursor(cursor);
                return Some(LRESULT(1));
            }
            WM_MOUSEMOVE => {
                let (x, y) = window::point(hwnd, lparam);
                self.surface.track_leave();
                let hit = self.hit(x, y);
                if hit != self.hover {
                    self.hover = hit;
                    self.surface.invalidate();
                }
            }
            WM_LBUTTONDOWN => {
                let (x, y) = window::point(hwnd, lparam);
                self.pressed = self.hit(x, y);
                if self.pressed.is_some() {
                    // SAFETY: マウスキャプチャ
                    unsafe { SetCapture(hwnd) };
                }
                self.surface.invalidate();
            }
            WM_LBUTTONUP => {
                let (x, y) = window::point(hwnd, lparam);
                // キャプチャの解放は WM_CAPTURECHANGED を同期で送るので、先に押下状態を取り出す
                let pressed = self.pressed.take();
                // SAFETY: キャプチャ解放
                unsafe {
                    let _ = ReleaseCapture();
                }
                self.surface.invalidate();
                if let Some(t) = pressed.filter(|&t| self.hit(x, y) == Some(t)) {
                    match t {
                        T::File => self.browse(false),
                        T::Folder => self.browse(true),
                        T::Color(i) => self.color = i,
                        T::Ok => self.finish(true),
                        T::Cancel => self.finish(false),
                    }
                }
            }
            WM_CAPTURECHANGED => {
                self.pressed = None;
                self.surface.invalidate();
            }
            WM_APP_DROP => {
                match wparam.0 {
                    DROP_ENTER => self.drag_over = true,
                    DROP_LEAVE => self.drag_over = false,
                    DROP_DONE => {
                        // SAFETY: DROP_DONE の lParam を 1 回だけ取り出す
                        let path = unsafe { droptarget::take_dropped(lparam) };
                        self.set_path(path);
                    }
                    _ => {}
                }
                self.surface.invalidate();
            }
            WM_KEYDOWN => match wparam.0 as u16 {
                k if k == VK_ESCAPE.0 => self.finish(false),
                k if k == VK_RETURN.0 => self.finish(true),
                _ => return None,
            },
            WM_CLOSE => self.finish(false),
            WM_DESTROY => {
                // このダイアログで作った字体と背景のブラシを解放する
                self.edit_style.release();
                return None;
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }
}
