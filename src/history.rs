//! 稼働グラフ用の固定長の履歴 (リングバッファ)。確保は作る時の 1 回だけ。

/// 保持する件数 (1 秒ごとに 1 件で約 60 秒分)
pub const HISTORY: usize = 60;

#[derive(Clone, Debug, PartialEq)]
pub struct History {
    values: [f32; HISTORY],
    /// 次に書く位置
    head: usize,
    len: usize,
}

impl Default for History {
    fn default() -> Self {
        Self {
            values: [0.0; HISTORY],
            head: 0,
            len: 0,
        }
    }
}

impl History {
    /// 0.0～1.0 の値を追加する (範囲外・非数は丸める)。満杯なら最も古い値を捨てる。
    pub fn push(&mut self, value: f32) {
        let v = if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.values[self.head] = v;
        self.head = (self.head + 1) % HISTORY;
        self.len = (self.len + 1).min(HISTORY);
    }

    pub fn latest(&self) -> Option<f32> {
        (self.len > 0).then(|| self.values[(self.head + HISTORY - 1) % HISTORY])
    }

    /// 古い順に並べた値。
    pub fn values(&self) -> Vec<f32> {
        let start = (self.head + HISTORY - self.len) % HISTORY;
        (0..self.len)
            .map(|i| self.values[(start + i) % HISTORY])
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_last_values_in_order() {
        let mut h = History::default();
        assert_eq!(h.latest(), None);
        assert!(h.values().is_empty());
        h.push(0.25);
        h.push(2.0);
        h.push(f32::NAN);
        assert_eq!(h.values(), vec![0.25, 1.0, 0.0]);
        for i in 0..HISTORY + 5 {
            h.push(i as f32 / 100.0);
        }
        assert_eq!(h.values().len(), HISTORY);
        let v = h.values();
        assert_eq!(v[0], 5.0 / 100.0);
        assert_eq!(h.latest(), Some((HISTORY + 4) as f32 / 100.0));
    }
}
