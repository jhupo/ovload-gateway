// Modified for Ovload on 2026-10-27: workspace integration.

//! Admin API 的展示层辅助：数值格式化
//!
//! 当前 wire 仍保留 display 字段；统一由本模块提供，避免 accounts/observability
//! 各自维护格式化规则

use ovload_core::metering::Decimal;

/// 千分位格式化
#[must_use]
pub fn format_number(value: u64) -> String {
    let text = value.to_string();
    let mut output = String::with_capacity(text.len() + text.len() / 3);
    for (index, character) in text.chars().rev().enumerate() {
        if index > 0 && index % 3 == 0 {
            output.push(',');
        }
        output.push(character);
    }
    output.chars().rev().collect()
}

/// 紧凑格式化：≥1000 时用 K/M/B/T/P 后缀，否则千分位
#[must_use]
pub fn format_compact_number(value: u64) -> String {
    if value < 1_000 {
        return format_number(value);
    }
    for (suffix, threshold) in [
        ("P", 1_000_000_000_000_000_u64),
        ("T", 1_000_000_000_000_u64),
        ("B", 1_000_000_000_u64),
        ("M", 1_000_000_u64),
        ("K", 1_000_u64),
    ] {
        if value >= threshold {
            let scaled = value as f64 / threshold as f64;
            return format!("{scaled:.1}{suffix}").replace(".0", "");
        }
    }
    format_number(value)
}

/// 货币展示格式化
/// USD rounds up to thousandths and keeps at least two decimal places.
#[must_use]
pub fn format_decimal_currency(amount: &str, currency: &str) -> String {
    if currency != "USD" {
        return format!("{currency} {amount}");
    }

    const ROUNDING_UNIT: u128 = 10_000_000;
    const DISPLAY_SCALE: u128 = 1_000;
    let scaled = amount.parse::<Decimal>().unwrap_or_default().scaled();
    let rounded = scaled.div_ceil(ROUNDING_UNIT);
    let whole = rounded / DISPLAY_SCALE;
    let fraction = rounded % DISPLAY_SCALE;
    if fraction.is_multiple_of(10) {
        format!("${whole}.{:02}", fraction / 10)
    } else {
        format!("${whole}.{fraction:03}")
    }
}
