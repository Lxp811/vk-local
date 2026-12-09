// 补投调度退避（平移自 main.cjs scheduleFlush）：
// delay = min(60000 × 2^min(failure_streak, 4), 600000)；无积压时固定 60s 待命。

pub fn next_delay_ms(failure_streak: u32, has_queue: bool) -> u64 {
    if !has_queue {
        return 60_000;
    }
    let exp = failure_streak.min(4);
    60_000u64.saturating_mul(1u64 << exp).min(600_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    // 期望值按 JS 公式 Math.min(60000 * 2 ** Math.min(n, 4), 600000) 逐一对表
    #[test]
    fn backoff_matches_electron_formula() {
        assert_eq!(next_delay_ms(0, true), 60_000);
        assert_eq!(next_delay_ms(1, true), 120_000);
        assert_eq!(next_delay_ms(3, true), 480_000);
        assert_eq!(next_delay_ms(4, true), 600_000); // 2^4=16 → 960000 被封顶
        assert_eq!(next_delay_ms(9, true), 600_000); // 深失败持续封顶
        assert_eq!(next_delay_ms(0, false), 60_000); // 无积压待命
    }
}
