//! マウス (タッチ) 操作: 押す・動かす・離すの振り分けと、操作の途中経過。
//! 並び替えは [`super::drag`]、リサイズは [`super::resize`]、スワイプとホイールは [`super::pager`] で扱う。

use super::*;
use pager::Swipe;

/// 操作の途中経過。同時に進むのは、押下 (とそこからのドラッグ)・リサイズ・スワイプのどれか 1 つ。
pub(super) struct Pointer {
    /// ポインターを重ねている部品 (強調表示する)
    pub hover: Hit,
    /// ウィンドウ外へ出た通知 (WM_MOUSELEAVE) を要求済みか
    pub tracking_leave: bool,
    /// ボタンを押している (しきい値を超えて動かすとドラッグになる)
    pub press: Option<Press>,
    pub drag: Option<Drag>,
    pub resize: Option<ResizeOp>,
    pub swipe: Option<Swipe>,
    /// ホイールのたまった量と、最後にページを送った時刻
    pub wheel_acc: i32,
    pub last_flip: Instant,
    /// ドラッグ中に止まっている端 (-1 = 左、1 = 右、0 = なし)
    pub dwell: i32,
}

impl Default for Pointer {
    fn default() -> Self {
        Self {
            hover: Hit::None,
            tracking_leave: false,
            press: None,
            drag: None,
            resize: None,
            swipe: None,
            wheel_acc: 0,
            last_flip: Instant::now(),
            dwell: 0,
        }
    }
}

/// アイテムのボタンを押した (離せば起動、動かせばドラッグ)。
pub(super) struct Press {
    pub id: u64,
    pub start: (f32, f32),
    /// ボタン内で掴んだ位置
    pub grab: (f32, f32),
}

/// ドラッグでの並び替え。
pub(super) struct Drag {
    pub id: u64,
    /// 並び替え中の順序 (離すと確定する)
    pub order: Vec<u64>,
    pub pointer: (f32, f32),
    pub grab: (f32, f32),
}

/// ウィンドウの端を掴んだリサイズ。
pub(super) struct ResizeOp {
    /// 掴んだ辺 (DIR_* の組み合わせ)
    pub dir: u8,
    /// 掴んだ時のカーソル位置とウィンドウ矩形 (物理スクリーン座標)
    pub cursor: POINT,
    pub rect: RECT,
}

impl App {
    pub(super) fn on_mouse_move(&mut self, x: f32, y: f32) {
        if self.pointer.resize.is_some() {
            self.update_resize();
            return;
        }
        if self.pointer.swipe.is_some() {
            self.update_swipe(x);
            return;
        }
        if let Some(p) = &self.pointer.press
            && self.pointer.drag.is_none()
            && ((x - p.start.0).abs() >= DRAG_THRESHOLD || (y - p.start.1).abs() >= DRAG_THRESHOLD)
        {
            self.pointer.drag = Some(Drag {
                id: p.id,
                order: self.entries.iter().map(|e| e.id).collect(),
                pointer: (x, y),
                grab: p.grab,
            });
            self.pointer.hover = Hit::None;
        }
        if self.pointer.drag.is_some() {
            self.update_drag(x, y);
            return;
        }

        if !self.pointer.tracking_leave {
            self.pointer.tracking_leave = window::track_leave(self.hwnd);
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
        if hit != self.pointer.hover {
            self.pointer.hover = hit;
            self.invalidate();
        }
    }

    pub(super) fn on_left_down(&mut self, x: f32, y: f32) {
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
                self.pointer.resize = Some(ResizeOp { dir, cursor, rect });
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
                    x - (e.pos.0 - self.pager.view_x),
                    y - (self.items_top() + e.pos.1),
                );
                self.pointer.press = Some(Press {
                    id,
                    start: (x, y),
                    grab,
                });
                // SAFETY: マウスキャプチャ
                unsafe { SetCapture(self.hwnd) };
            }
            Hit::Background | Hit::Info if self.pager.pages > 1 => {
                self.pointer.swipe = Some(Swipe {
                    start_x: x,
                    start_view: self.pager.view_x,
                    started: Instant::now(),
                    moved: false,
                });
                // SAFETY: マウスキャプチャ
                unsafe { SetCapture(self.hwnd) };
            }
            _ => {}
        }
    }

    pub(super) fn on_left_up(&mut self, x: f32, y: f32) {
        if let Some(op) = self.pointer.resize.take() {
            // SAFETY: キャプチャ解放
            unsafe {
                let _ = ReleaseCapture();
            }
            self.finish_resize(op.dir);
            return;
        }
        if self.pointer.drag.is_some() {
            self.finish_drag();
            // SAFETY: キャプチャ解放
            unsafe {
                let _ = ReleaseCapture();
            }
            return;
        }
        if self.pointer.swipe.is_some() {
            self.finish_swipe(x);
            // SAFETY: キャプチャ解放
            unsafe {
                let _ = ReleaseCapture();
            }
            return;
        }
        if let Some(p) = self.pointer.press.take() {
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
            Hit::PagePrev => self.go_page(self.pager.page as isize - 1),
            Hit::PageNext => self.go_page(self.pager.page as isize + 1),
            Hit::PageDot(i) => self.go_page(i as isize),
            _ => {}
        }
    }

    /// キャプチャを失った (別ウィンドウの割込みなど) 場合は、操作をその時点で終える。
    pub(super) fn on_capture_lost(&mut self) {
        if let Some(op) = self.pointer.resize.take() {
            self.finish_resize(op.dir);
        }
        if self.pointer.drag.is_some() {
            self.finish_drag();
        }
        if self.pointer.swipe.take().is_some() {
            self.go_page(self.pager.page as isize);
        }
        self.pointer.press = None;
    }
}
