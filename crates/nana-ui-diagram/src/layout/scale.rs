//! Pure axis-tick and civil-time helpers used by diagram layouts.
//!
//! Extracted from `nana-ui-charts` so `nana-ui-diagram` (and therefore
//! `diagram` / `rich-text`) stays decoupled from chart models and `bytemuck`.

use nana_ui_core::date::{civil_from_days, days_from_civil, days_in_month as core_days_in_month};

/// A value axis' extent after rounding, and its ticks.
#[derive(Debug, Clone, PartialEq)]
pub struct LinearTicks {
    pub min: f64,
    pub max: f64,
    /// The tick interval.
    pub step: f64,
    /// Tick values from `min` to `max` inclusive, ascending.
    pub ticks: Vec<f64>,
}

const MS_PER_SECOND: i64 = 1_000;
const MS_PER_MINUTE: i64 = 60_000;
const MS_PER_HOUR: i64 = 3_600_000;
const MS_PER_DAY: i64 = 86_400_000;
/// Years beyond any Unix ms instant; civil arithmetic clamps to it.
const MAX_YEAR: i128 = 1_000_000_000_000;
/// Mean Gregorian year, for picking a step only.
const MS_PER_YEAR: f64 = 365.2425 * MS_PER_DAY as f64;
const MS_PER_MONTH: f64 = MS_PER_YEAR / 12.0;

/// `x * 10^exponent`, dividing for negative exponents so a decimal such as
/// `3 * 10^-1` comes out as the nearest `f64` to `0.3`.
fn scale10(x: f64, exponent: i32) -> f64 {
    if exponent >= 0 {
        x * 10f64.powi(exponent)
    } else {
        x / 10f64.powi(-exponent)
    }
}

/// Rounds `q` to the nearest integer when it is within float noise of it.
fn snap(q: f64) -> f64 {
    let r = q.round();
    if (q - r).abs() <= 1e-9 * r.abs().max(1.0) {
        r
    } else {
        q
    }
}

/// The power of ten at or below a positive `value`.
fn quantity_exponent(value: f64) -> i32 {
    let exponent = value.log10().floor() as i32;
    if scale10(value, -exponent) >= 10.0 {
        exponent + 1
    } else {
        exponent
    }
}

/// A nice number as an integer mantissa times a power of ten, so its
/// multiples are formed exactly instead of by accumulating a float step.
#[derive(Debug, Clone, Copy)]
struct Nice {
    mantissa: f64,
    exponent: i32,
}

impl Nice {
    fn of(value: f64) -> Option<Self> {
        if !(value.is_finite() && value > 0.0) {
            return None;
        }
        let exponent = quantity_exponent(value);
        let fraction = scale10(value, -exponent);
        if !fraction.is_finite() {
            return None;
        }
        let mantissa = match fraction {
            f if f < 1.5 => 1.0,
            f if f < 2.5 => 2.0,
            f if f < 4.0 => 3.0,
            f if f < 7.0 => 5.0,
            _ => 10.0,
        };
        let nice = Self { mantissa, exponent };
        let value = nice.value();
        (value.is_finite() && value > 0.0).then_some(nice)
    }

    fn value(self) -> f64 {
        self.multiple(1.0)
    }

    fn multiple(self, k: f64) -> f64 {
        scale10(k * self.mantissa, self.exponent)
    }
}

/// Rounds a value axis to nice ticks.
pub fn nice_linear(
    data_min: f64,
    data_max: f64,
    split_number: usize,
    fixed_min: Option<f64>,
    fixed_max: Option<f64>,
) -> LinearTicks {
    let split = if split_number == 0 { 5 } else { split_number } as f64;
    let mut fix_min = fixed_min.filter(|v| v.is_finite());
    let mut fix_max = fixed_max.filter(|v| v.is_finite());
    let mut lo = fix_min.unwrap_or(data_min);
    let mut hi = fix_max.unwrap_or(data_max);
    if !(hi - lo).is_finite() {
        (lo, hi, fix_min, fix_max) = (0.0, 1.0, None, None);
    }
    if lo > hi {
        std::mem::swap(&mut lo, &mut hi);
        std::mem::swap(&mut fix_min, &mut fix_max);
    }
    if lo == hi {
        if fix_min.is_some() && fix_max.is_some() {
            (fix_min, fix_max) = (None, None);
        }
        if lo == 0.0 {
            if fix_max.is_some() {
                lo = -1.0;
            } else {
                hi = 1.0;
            }
        } else {
            let half = lo.abs() / 2.0;
            if fix_min.is_none() {
                lo -= half;
            }
            if fix_max.is_none() {
                hi += half;
            }
        }
    }

    let Some(step) = Nice::of((hi - lo) / split) else {
        return LinearTicks {
            min: lo,
            max: hi,
            step: hi - lo,
            ticks: vec![lo, hi],
        };
    };
    let step_value = step.value();
    let (q_lo, q_hi) = (snap(lo / step_value), snap(hi / step_value));
    let k_start = if fix_min.is_some() {
        q_lo.ceil()
    } else {
        q_lo.floor()
    };
    let k_end = if fix_max.is_some() {
        q_hi.floor()
    } else {
        q_hi.ceil()
    };
    let min = fix_min.unwrap_or_else(|| step.multiple(k_start));
    let max = fix_max.unwrap_or_else(|| step.multiple(k_end));
    if k_end - k_start >= 1e6 {
        return LinearTicks {
            min,
            max,
            step: step_value,
            ticks: vec![min, max],
        };
    }

    let tolerance = step_value * 1e-9;
    let mut ticks = Vec::with_capacity((k_end - k_start).max(0.0) as usize + 3);
    if fix_min.is_some() {
        ticks.push(min);
    }
    let mut k = k_start;
    while k <= k_end {
        let value = step.multiple(k);
        let inside = (fix_min.is_none() || value > min + tolerance)
            && (fix_max.is_none() || value < max - tolerance);
        if inside && ticks.last().is_none_or(|&last| value > last) {
            ticks.push(value);
        }
        k += 1.0;
    }
    if fix_max.is_some() && ticks.last().is_none_or(|&last| max > last) {
        ticks.push(max);
    }
    LinearTicks {
        min,
        max,
        step: step_value,
        ticks,
    }
}

/// The default label of a number on an axis whose ticks are `step` apart.
pub fn format_number(value: f64, step: f64) -> String {
    if !value.is_finite() {
        return "-".to_owned();
    }
    let step = if step.is_finite() && step != 0.0 {
        step.abs()
    } else {
        value.abs()
    };
    let decimals = (0..10)
        .find(|&d| {
            let scaled = scale10(step, d);
            scaled >= 0.5 && (scaled - scaled.round()).abs() <= 1e-6 * scaled
        })
        .unwrap_or(10) as usize;
    let digits = format!("{:.decimals$}", value.abs());
    let (int, frac) = digits
        .split_once('.')
        .map_or((digits.as_str(), None), |(i, f)| (i, Some(f)));
    let negative = value < 0.0 && digits.bytes().any(|b| b.is_ascii_digit() && b != b'0');

    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if negative {
        out.push('-');
    }
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if let Some(frac) = frac {
        out.push('.');
        out.push_str(frac);
    }
    out
}

/// A candidate time step.
#[derive(Debug, Clone, Copy)]
enum TimeStep {
    /// A fixed duration, aligned to its multiples in local time.
    Fixed(i64),
    /// Days of the month `1, 1 + n, …`, restarting each month.
    Days(i64),
    Months(i64),
    Years(i64),
}

impl TimeStep {
    fn nominal_ms(self) -> f64 {
        match self {
            Self::Fixed(ms) => ms as f64,
            Self::Days(n) => (n * MS_PER_DAY) as f64,
            Self::Months(n) => n as f64 * MS_PER_MONTH,
            Self::Years(n) => n as f64 * MS_PER_YEAR,
        }
    }
}

const TIME_STEPS: [TimeStep; 34] = [
    TimeStep::Fixed(1),
    TimeStep::Fixed(2),
    TimeStep::Fixed(5),
    TimeStep::Fixed(10),
    TimeStep::Fixed(20),
    TimeStep::Fixed(50),
    TimeStep::Fixed(100),
    TimeStep::Fixed(200),
    TimeStep::Fixed(500),
    TimeStep::Fixed(MS_PER_SECOND),
    TimeStep::Fixed(2 * MS_PER_SECOND),
    TimeStep::Fixed(5 * MS_PER_SECOND),
    TimeStep::Fixed(10 * MS_PER_SECOND),
    TimeStep::Fixed(15 * MS_PER_SECOND),
    TimeStep::Fixed(30 * MS_PER_SECOND),
    TimeStep::Fixed(MS_PER_MINUTE),
    TimeStep::Fixed(2 * MS_PER_MINUTE),
    TimeStep::Fixed(5 * MS_PER_MINUTE),
    TimeStep::Fixed(10 * MS_PER_MINUTE),
    TimeStep::Fixed(15 * MS_PER_MINUTE),
    TimeStep::Fixed(30 * MS_PER_MINUTE),
    TimeStep::Fixed(MS_PER_HOUR),
    TimeStep::Fixed(2 * MS_PER_HOUR),
    TimeStep::Fixed(3 * MS_PER_HOUR),
    TimeStep::Fixed(4 * MS_PER_HOUR),
    TimeStep::Fixed(6 * MS_PER_HOUR),
    TimeStep::Fixed(12 * MS_PER_HOUR),
    TimeStep::Fixed(MS_PER_DAY),
    TimeStep::Days(2),
    TimeStep::Days(7),
    TimeStep::Months(1),
    TimeStep::Months(2),
    TimeStep::Months(3),
    TimeStep::Months(6),
];

fn pick_time_step(approx_ms: f64) -> TimeStep {
    if let Some(step) = TIME_STEPS.into_iter().find(|s| s.nominal_ms() >= approx_ms) {
        return step;
    }
    let years = approx_ms / MS_PER_YEAR;
    let mut decade = 1i64;
    loop {
        for n in [decade, 2 * decade, 5 * decade] {
            if n as f64 >= years {
                return TimeStep::Years(n);
            }
        }
        decade *= 10;
    }
}

/// Calendar ticks (Unix ms) for `min..=max`, about `approx_count` of them.
pub fn time_ticks(min: i64, max: i64, approx_count: usize, utc_offset_minutes: i32) -> Vec<i64> {
    let (min, max) = (min.min(max), min.max(max));
    let offset = i64::from(utc_offset_minutes) * MS_PER_MINUTE;
    if min == max {
        return vec![min];
    }
    let approx_ms = (max as f64 - min as f64) / approx_count.max(1) as f64;
    let step = pick_time_step(approx_ms);
    let civil = |ms| civil_from_unix_ms(ms, utc_offset_minutes);
    let at =
        |year, month, day| unix_ms_from_civil(year, month, day, 0, 0, 0, 0, utc_offset_minutes);
    let month_index = |ms| {
        let (year, month, ..) = civil(ms);
        year * 12 + i64::from(month) - 1
    };

    let mut ticks = Vec::new();
    let mut push = |value: i64| {
        if (min..=max).contains(&value) {
            ticks.push(value);
        }
    };
    match step {
        TimeStep::Fixed(ms) => {
            let local_max = max.saturating_add(offset);
            let mut local = min.saturating_add(offset).div_euclid(ms).saturating_mul(ms);
            while local <= local_max {
                push(local - offset);
                local = match local.checked_add(ms) {
                    Some(next) => next,
                    None => break,
                };
            }
        }
        TimeStep::Days(n) => {
            for month in month_index(min)..=month_index(max) {
                let (year, month) = (month.div_euclid(12), month.rem_euclid(12) as u32 + 1);
                let days = days_in_month(year, month);
                for day in (1..=days)
                    .step_by(n as usize)
                    .filter(|&d| days + 1 - d >= n as u32 || d == 1)
                {
                    push(at(year, month, day));
                }
            }
        }
        TimeStep::Months(n) => {
            let mut month = month_index(min).div_euclid(n) * n;
            while month <= month_index(max) {
                push(at(month.div_euclid(12), month.rem_euclid(12) as u32 + 1, 1));
                month += n;
            }
        }
        TimeStep::Years(n) => {
            let (last, ..) = civil(max);
            let mut year = civil(min).0.div_euclid(n) * n;
            while year <= last {
                push(at(year, 1, 1));
                year = match year.checked_add(n) {
                    Some(next) => next,
                    None => break,
                };
            }
        }
    }
    ticks
}

fn days_in_month(year: i64, month: u32) -> u32 {
    u32::from(core_days_in_month(year.rem_euclid(400) as i32, month as u8))
}

/// Calendar fields of a Unix ms instant in the zone `utc_offset_minutes`
/// east of UTC: `(year, month 1..=12, day 1..=31, hour, minute, second,
/// millisecond)`. Proleptic Gregorian.
pub fn civil_from_unix_ms(ms: i64, utc_offset_minutes: i32) -> (i64, u32, u32, u32, u32, u32, u32) {
    let local = ms.saturating_add(i64::from(utc_offset_minutes) * MS_PER_MINUTE);
    let (year, month, day) = civil_from_days(local.div_euclid(MS_PER_DAY));
    let in_day = local.rem_euclid(MS_PER_DAY);
    (
        year,
        month,
        day,
        (in_day / MS_PER_HOUR) as u32,
        (in_day % MS_PER_HOUR / MS_PER_MINUTE) as u32,
        (in_day % MS_PER_MINUTE / MS_PER_SECOND) as u32,
        (in_day % MS_PER_SECOND) as u32,
    )
}

/// Inverse of [`civil_from_unix_ms`] for a local date and time.
#[allow(clippy::too_many_arguments)]
pub fn unix_ms_from_civil(
    year: i64,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
    millisecond: u32,
    utc_offset_minutes: i32,
) -> i64 {
    let months = i128::from(year) * 12 + i128::from(month) - 1;
    let year = months.div_euclid(12).clamp(-MAX_YEAR, MAX_YEAR) as i64;
    let days = i128::from(days_from_civil(year, months.rem_euclid(12) as u32 + 1, 1))
        + i128::from(day)
        - 1;
    let ms = days * i128::from(MS_PER_DAY)
        + i128::from(hour) * i128::from(MS_PER_HOUR)
        + i128::from(minute) * i128::from(MS_PER_MINUTE)
        + i128::from(second) * i128::from(MS_PER_SECOND)
        + i128::from(millisecond)
        - i128::from(utc_offset_minutes) * i128::from(MS_PER_MINUTE);
    ms.clamp(i64::MIN.into(), i64::MAX.into()) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(year: i64, month: u32, day: u32, hour: u32, minute: u32) -> i64 {
        unix_ms_from_civil(year, month, day, hour, minute, 0, 0, 0)
    }

    #[test]
    fn linear_and_format_match_expected_steps() {
        let t = nice_linear(0.0, 1.0, 5, None, None);
        assert_eq!((t.min, t.max, t.step), (0.0, 1.0, 0.2));
        assert_eq!(t.ticks, vec![0.0, 0.2, 0.4, 0.6, 0.8, 1.0]);
        assert_eq!(format_number(1_234_567.891, 0.01), "1,234,567.89");
        assert_eq!(format_number(-0.0, 1.0), "0");
        assert_eq!(format_number(f64::NAN, 1.0), "-");
    }

    #[test]
    fn time_ticks_and_civil_round_trip() {
        let ticks = time_ticks(utc(2024, 1, 28, 0, 0), utc(2024, 2, 4, 0, 0), 7, 0);
        let days: Vec<u32> = ticks.iter().map(|&v| civil_from_unix_ms(v, 0).2).collect();
        assert_eq!(days, [28, 29, 30, 31, 1, 2, 3, 4]);
        assert_eq!(
            civil_from_unix_ms(951_782_400_000, 0),
            (2000, 2, 29, 0, 0, 0, 0)
        );
    }
}
