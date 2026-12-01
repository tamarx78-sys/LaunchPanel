//! 上部の情報エリアに出すシステムの状態 (CPU・GPU の使用率と履歴、ドライブの容量) の収集。
//!
//! 取得は UI とは別のスレッドで行い、結果は共有の [`Stats`] に書く。UI は表示中だけ 1 秒ごとに
//! 写しを取って描く (非表示の間も収集は続くので、呼び出した直後から過去の履歴が見える)。
//! CPU・GPU は 1 秒ごと、ドライブは 30 秒ごと。ドライブは応答しないネットワークドライブで
//! 止まっても CPU・GPU の収集を妨げないよう、別のスレッドで取る。
//! [`Monitor`] を捨てるとスレッドは次の待ちで終わる (待ちに使うチャンネルが切れるため)。

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::FILETIME;
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives};
use windows::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode};
use windows::Win32::System::Performance::{
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhOpenQueryW,
};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::core::{PCWSTR, w};

use crate::history::History;
use crate::platform::wide::to_wide;

const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);
const DRIVE_INTERVAL: Duration = Duration::from_secs(30);

// GetDriveTypeW の戻り値
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const DRIVE_REMOTE: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drive {
    pub letter: char,
    pub total: u64,
    /// 利用者が使える空き容量
    pub free: u64,
}

impl Drive {
    /// 使用率 (0.0～1.0)。
    pub fn used_ratio(&self) -> f32 {
        if self.total == 0 {
            return 0.0;
        }
        (1.0 - self.free as f64 / self.total as f64).clamp(0.0, 1.0) as f32
    }
}

#[derive(Clone, Default)]
pub struct Stats {
    pub cpu: History,
    /// GPU の使用率を取れない環境 (カウンターがない等) では None。
    /// 確かめるまでは取れるものとして空の履歴を置く (表示後に配置が変わらないように)
    pub gpu: Option<History>,
    pub drives: Vec<Drive>,
    /// 表示するドライブの数。容量を取る前から、選択と存在するドライブから決めておく
    /// (表示直後に情報エリアの高さが変わらないように)
    pub drive_slots: usize,
}

pub struct Monitor {
    stats: Arc<Mutex<Stats>>,
    drives: Arc<Mutex<Vec<char>>>,
    /// ドライブの取り直しを促す。Monitor を捨てると切れて、両方のスレッドが終わる
    wake_drives: Sender<()>,
    _stop_sampler: Sender<()>,
}

impl Monitor {
    /// 収集を始める。`drives` は表示するドライブ (空なら固定ドライブすべて)。
    pub fn start(drives: Vec<char>) -> Self {
        let stats = Arc::new(Mutex::new(Stats {
            gpu: Some(History::default()),
            drive_slots: target_drives(&drives).len(),
            ..Default::default()
        }));
        let selection = Arc::new(Mutex::new(drives));
        let (stop_tx, stop_rx) = channel();
        let (wake_tx, wake_rx) = channel();
        {
            let stats = stats.clone();
            std::thread::Builder::new()
                .name("lp-monitor".into())
                .spawn(move || sample_loop(&stats, &stop_rx))
                .ok();
        }
        {
            let stats = stats.clone();
            let selection = selection.clone();
            std::thread::Builder::new()
                .name("lp-drives".into())
                .spawn(move || drive_loop(&stats, &selection, &wake_rx))
                .ok();
        }
        Self {
            stats,
            drives: selection,
            wake_drives: wake_tx,
            _stop_sampler: stop_tx,
        }
    }

    /// 表示するドライブを変えて、すぐに取り直す。
    pub fn set_drives(&self, drives: Vec<char>) {
        self.stats
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drive_slots = target_drives(&drives).len();
        *self.drives.lock().unwrap_or_else(|e| e.into_inner()) = drives;
        let _ = self.wake_drives.send(());
    }

    /// 現在の値の写し (描画用)。
    pub fn snapshot(&self) -> Stats {
        self.stats.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// 次の時刻まで待つ。止める合図 (チャンネルが切れた) なら false。
fn wait(rx: &Receiver<()>, timeout: Duration) -> bool {
    !matches!(
        rx.recv_timeout(timeout),
        Err(RecvTimeoutError::Disconnected)
    )
}

fn sample_loop(stats: &Mutex<Stats>, stop: &Receiver<()>) {
    let mut cpu = CpuSampler::new();
    let mut gpu = GpuSampler::new();
    if gpu.is_none() {
        crate::log::write("GPU の使用率を取得できないため、GPU の表示を省きます。");
    }
    stats.lock().unwrap_or_else(|e| e.into_inner()).gpu = gpu.as_ref().map(|_| History::default());
    let mut next = Instant::now() + SAMPLE_INTERVAL;
    loop {
        if !wait(stop, next.saturating_duration_since(Instant::now())) {
            break;
        }
        let now = Instant::now();
        if now < next {
            continue; // 予定より早く起きた (合図は使っていないが念のため)
        }
        // スリープ明けなどで大きく遅れたら、遅れを取り戻そうとせず今から数え直す
        next = if now - next > SAMPLE_INTERVAL * 2 {
            now + SAMPLE_INTERVAL
        } else {
            next + SAMPLE_INTERVAL
        };
        let c = cpu.sample();
        let g = gpu.as_mut().map(GpuSampler::sample);
        let mut s = stats.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = c {
            s.cpu.push(c);
        }
        if let (Some(h), Some(g)) = (s.gpu.as_mut(), g) {
            h.push(g);
        }
    }
}

fn drive_loop(stats: &Mutex<Stats>, selection: &Mutex<Vec<char>>, wake: &Receiver<()>) {
    // メディアのないドライブで「ディスクを挿入してください」を出さない
    // SAFETY: このスレッドのエラーモードの設定のみ
    unsafe {
        let _ = SetThreadErrorMode(SEM_FAILCRITICALERRORS, None);
    }
    loop {
        let letters = selection.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let drives = query_drives(&letters);
        let mut s = stats.lock().unwrap_or_else(|e| e.into_inner());
        s.drive_slots = drives.len();
        s.drives = drives;
        drop(s);
        if !wait(wake, DRIVE_INTERVAL) {
            break;
        }
    }
}

// ───────────── ドライブ ─────────────

fn drive_root(letter: char) -> Vec<u16> {
    to_wide(&format!("{letter}:\\"))
}

/// 存在するドライブと種類 (固定・リムーバブル・ネットワーク等)。I/O を伴わないので UI から呼べる。
pub fn available_drives() -> Vec<(char, DriveKind)> {
    // SAFETY: ドライブの一覧と種類の参照のみ
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| {
            let letter = (b'A' + i) as char;
            let root = drive_root(letter);
            // SAFETY: 文字列は呼び出し中有効
            let kind = match unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } {
                DRIVE_FIXED => DriveKind::Fixed,
                DRIVE_REMOVABLE => DriveKind::Removable,
                DRIVE_REMOTE => DriveKind::Network,
                _ => DriveKind::Other,
            };
            (letter, kind)
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveKind {
    Fixed,
    Removable,
    Network,
    Other,
}

/// 表示の対象のドライブ文字 (空の選択なら固定ドライブすべて)。I/O を伴わない。
fn target_drives(selection: &[char]) -> Vec<char> {
    available_drives()
        .into_iter()
        .filter(|(letter, kind)| {
            if selection.is_empty() {
                *kind == DriveKind::Fixed
            } else {
                selection.contains(letter)
            }
        })
        .map(|(letter, _)| letter)
        .collect()
}

/// 指定のドライブ (空なら固定ドライブすべて) の容量。取れないもの (メディアなし等) は除く。
fn query_drives(selection: &[char]) -> Vec<Drive> {
    target_drives(selection)
        .into_iter()
        .filter_map(|letter| {
            let root = drive_root(letter);
            let (mut free, mut total) = (0u64, 0u64);
            // SAFETY: 文字列は呼び出し中有効、出力先は自前の変数
            unsafe {
                GetDiskFreeSpaceExW(
                    PCWSTR(root.as_ptr()),
                    Some(&mut free),
                    Some(&mut total),
                    None,
                )
            }
            .ok()?;
            (total > 0).then_some(Drive {
                letter,
                total,
                free,
            })
        })
        .collect()
}

// ───────────── CPU ─────────────

/// システム全体の CPU 使用率。前回からの (カーネル + ユーザー − アイドル) / (カーネル + ユーザー)。
struct CpuSampler {
    last: Option<(u64, u64)>,
}

impl CpuSampler {
    fn new() -> Self {
        let mut s = Self { last: None };
        s.sample();
        s
    }

    fn sample(&mut self) -> Option<f32> {
        let (mut idle, mut kernel, mut user) = Default::default();
        // SAFETY: 出力先は自前の変数
        unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
        let ticks = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
        // カーネル時間はアイドル時間を含む
        let (idle, busy_total) = (ticks(idle), ticks(kernel) + ticks(user));
        let previous = self.last.replace((idle, busy_total))?;
        let total = busy_total.saturating_sub(previous.1);
        if total == 0 {
            return Some(0.0);
        }
        let idle = idle.saturating_sub(previous.0);
        Some((1.0 - idle as f64 / total as f64).clamp(0.0, 1.0) as f32)
    }
}

// ───────────── GPU ─────────────

/// GPU の使用率。パフォーマンスカウンター「GPU Engine」の Utilization Percentage を
/// エンジンごとに (プロセスをまたいで) 合計し、最も使われているエンジンの値を使う
/// (タスク マネージャーの GPU の値と同じ考え方)。
struct GpuSampler {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
    /// 取得用の領域 (毎回確保し直さない)
    buffer: Vec<u64>,
}

impl GpuSampler {
    fn new() -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        let mut counter = PDH_HCOUNTER::default();
        // SAFETY: クエリとカウンターの生成。失敗時はクエリを閉じる
        unsafe {
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) != 0 {
                return None;
            }
            if PdhAddEnglishCounterW(
                query,
                w!("\\GPU Engine(*)\\Utilization Percentage"),
                0,
                &mut counter,
            ) != 0
            {
                PdhCloseQuery(query);
                return None;
            }
            // 率のカウンターは 2 回目の収集から値が出る
            PdhCollectQueryData(query);
        }
        Some(Self {
            query,
            counter,
            buffer: Vec::new(),
        })
    }

    fn sample(&mut self) -> f32 {
        // SAFETY: 自前のクエリの収集と、確保した領域への書き出し
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return 0.0;
            }
            let (mut bytes, mut count) = (0u32, 0u32);
            let status = PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut bytes,
                &mut count,
                None,
            );
            if status != PDH_MORE_DATA || bytes == 0 {
                return 0.0;
            }
            let words = (bytes as usize).div_ceil(size_of::<u64>());
            if self.buffer.len() < words {
                self.buffer.resize(words, 0);
            }
            let items = self.buffer.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            if PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut bytes,
                &mut count,
                Some(items),
            ) != 0
            {
                return 0.0;
            }
            let items = std::slice::from_raw_parts(items, count as usize);
            let mut engines: Vec<(String, f64)> = Vec::new();
            for item in items {
                // 0 = 有効、1 = 新しいデータ。それ以外 (計算できない等) は飛ばす
                if item.FmtValue.CStatus > 1 {
                    continue;
                }
                let name = item.szName.to_string().unwrap_or_default();
                let value = item.FmtValue.Anonymous.doubleValue;
                let key = engine_key(&name).to_owned();
                match engines.iter_mut().find(|(k, _)| *k == key) {
                    Some((_, sum)) => *sum += value,
                    None => engines.push((key, value)),
                }
            }
            let max = engines.iter().map(|(_, v)| *v).fold(0.0, f64::max);
            (max / 100.0).clamp(0.0, 1.0) as f32
        }
    }
}

impl Drop for GpuSampler {
    fn drop(&mut self) {
        // SAFETY: 自前のクエリを閉じる
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}

/// インスタンス名 `pid_1234_luid_0x..._0x..._phys_0_eng_3_engtype_3D` からプロセスの部分を除いた
/// エンジンの識別子 (`luid_...` 以降)。
fn engine_key(instance: &str) -> &str {
    instance.find("luid_").map_or(instance, |i| &instance[i..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_key_drops_process() {
        assert_eq!(
            engine_key("pid_1234_luid_0x00000000_0x0000C4B2_phys_0_eng_3_engtype_3D"),
            "luid_0x00000000_0x0000C4B2_phys_0_eng_3_engtype_3D"
        );
        assert_eq!(engine_key("other"), "other");
    }

    #[test]
    fn used_ratio() {
        let d = Drive {
            letter: 'C',
            total: 1000,
            free: 250,
        };
        assert_eq!(d.used_ratio(), 0.75);
        let empty = Drive { total: 0, ..d };
        assert_eq!(empty.used_ratio(), 0.0);
    }
}
