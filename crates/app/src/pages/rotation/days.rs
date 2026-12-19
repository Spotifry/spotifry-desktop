//! The grid of days: one dot per day, a column per week, Monday on top.

use jiff::ToSpan;
use jiff::civil::Date;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DaysLayout {
    /// The Monday the first column starts on.
    pub start: Date,
    /// Empty weeks before the first day's week, so a few days fill the width.
    pub pad: usize,
    /// Weeks of the oldest days left out, so the latest fit.
    pub skip: usize,
}

fn lead(d: Date) -> i64 {
    i64::from(d.weekday().to_monday_zero_offset())
}

fn add(d: Date, days: i64) -> Date {
    d.checked_add(days.days()).unwrap_or(d)
}

pub fn layout(first: Date, days: usize, shown_weeks: usize) -> DaysLayout {
    let lead = lead(first);
    let real = (lead as usize + days).div_ceil(7);
    let pad = shown_weeks.saturating_sub(real);
    let skip = real.saturating_sub(shown_weeks);
    DaysLayout {
        start: add(first, -lead - 7 * pad as i64 + 7 * skip as i64),
        pad,
        skip,
    }
}

/// 0 for no listening (drawn in the empty colour), else how far from the base to the accent.
pub fn dot(v: u64, most: u64) -> f32 {
    if v == 0 {
        return 0.0;
    }
    0.28 + 0.72 * (v as f32 / most.max(1) as f32).sqrt().min(1.0)
}

/// The month names over the grid: the 1st of each month, at its week's column, at least 3 columns apart.
pub fn month_marks(start: Date, first: Date, days: usize, shown_weeks: usize) -> Vec<(usize, &'static str)> {
    let last = add(first, days as i64 - 1);
    let mut at = start.first_of_month();
    if at < start {
        at = add(at.last_of_month(), 1);
    }
    let mut out: Vec<(usize, &'static str)> = vec![];
    while at <= last {
        let col = (start.until(at).map_or(0, |s| i64::from(s.get_days())) / 7) as usize;
        if col < shown_weeks && out.last().is_none_or(|(c, _)| col >= c + 3) {
            out.push((col, MONTHS[at.month() as usize - 1]));
        }
        at = add(at.last_of_month(), 1);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn few_days_fill_the_width() {
        let l = layout(date(2026, 12, 16), 2, 10);
        assert_eq!((l.pad, l.skip), (9, 0));
        assert_eq!(l.start, date(2026, 10, 12));
    }
    #[test]
    fn many_days_keep_the_latest() {
        let l = layout(date(2026, 1, 5), 365, 20);
        assert_eq!(l.pad, 0);
        assert_eq!(l.skip, 33); // real weeks (0+365+6)/7 = 53
    }
    #[test]
    fn brightness() {
        assert!((dot(0, 10) - 0.0).abs() < 1e-6);
        assert!((dot(10, 10) - 1.0).abs() < 1e-6);
        assert!((dot(1, 4) - (0.28 + 0.72 * 0.5)).abs() < 1e-6);
    }
    #[test]
    fn months_three_weeks_apart() {
        let m = month_marks(date(2026, 10, 12), date(2026, 10, 12), 80, 12);
        assert_eq!(m.iter().map(|x| x.1).collect::<Vec<_>>(), ["Nov", "Dec"]);
    }
}
