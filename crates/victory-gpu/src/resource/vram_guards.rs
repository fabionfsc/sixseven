/// The headroom kept for work outside the speculative texture queue.
const REAL_MARGIN: u64 = 256 << 20;

pub(super) fn real_line(budget: u64) -> u64 {
    budget.saturating_sub(REAL_MARGIN)
}

pub(super) fn headroom(budget: u64, used: u64, enabled: bool) -> u64 {
    if enabled {
        real_line(budget).saturating_sub(used)
    } else {
        u64::MAX
    }
}

pub(super) fn shared_headroom(budget: u64, used: u64) -> u64 {
    (budget / 4 * 3).saturating_sub(used)
}

#[cfg(test)]
mod tests {
    use super::*;
    const MIB: u64 = 1 << 20;

    #[test]
    fn dxgi_budget_drops_close_admission_until_headroom_returns() {
        let used = 7_000 * MIB;
        assert_eq!(headroom(8_000 * MIB, used, true), 744 * MIB);
        assert_eq!(headroom(7_256 * MIB, used, true), 0);
        assert_eq!(headroom(6_800 * MIB, used, true), 0);
        assert_eq!(headroom(7_320 * MIB, used, true), 64 * MIB);
    }

    #[test]
    fn growth_accounts_for_a_whole_block_and_shared_fallback() {
        let available = headroom(7_288 * MIB, 7_000 * MIB, true);
        assert!(4 * MIB <= available);
        assert!(64 * MIB > available);
        assert_eq!(shared_headroom(8_000 * MIB, 5_992 * MIB), 8 * MIB);
        assert_eq!(shared_headroom(8_000 * MIB, 6_010 * MIB), 0);
    }

    #[test]
    fn tiny_budgets_saturate_and_the_override_disables_the_guard() {
        assert_eq!(headroom(128 * MIB, 0, true), 0);
        assert_eq!(headroom(0, u64::MAX, true), 0);
        assert_eq!(headroom(0, u64::MAX, false), u64::MAX);
    }
}
