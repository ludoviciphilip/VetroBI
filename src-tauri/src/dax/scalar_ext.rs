// SPDX-License-Identifier: 0BSD
//! Scalar functions added for DAX compatibility: time of day, extra trig,
//! statistical distributions and a few financial functions. All are pure
//! functions of already-evaluated arguments.

use crate::dax::functions::{civil_to_serial, parse_iso_to_serial};
use crate::dax::DaxValue;
use chrono::{Datelike, Timelike};
use std::f64::consts::{FRAC_PI_2, PI};

const DAY_SECONDS: i64 = 86_400;

/// "HH:MM[:SS] [AM|PM]", optionally after a date; seconds since midnight.
fn parse_time_text(text: &str) -> Option<i64> {
    let text = text.trim();
    let (date, rest) = match text.find([' ', 'T']) {
        Some(i) if !text[..i].contains(':') => (&text[..i], text[i + 1..].trim()),
        _ => ("", text),
    };
    if !date.is_empty() && crate::dax::functions::parse_flexible_ymd(date).is_none() {
        return None;
    }
    if date.is_empty() && !rest.contains(':') {
        return crate::dax::functions::parse_flexible_ymd(rest).map(|_| 0);
    }
    let upper = rest.to_uppercase();
    let (clock, pm) = match (upper.strip_suffix("AM"), upper.strip_suffix("PM")) {
        (Some(c), _) => (c.trim(), Some(false)),
        (_, Some(c)) => (c.trim(), Some(true)),
        _ => (upper.as_str(), None),
    };
    let parts: Vec<&str> = clock.split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    let mut hour: i64 = parts[0].parse().ok()?;
    let minute: i64 = parts[1].parse().ok()?;
    let second: f64 = parts.get(2).map_or(Some(0.0), |s| s.parse().ok())?;
    if let Some(pm) = pm {
        if !(1..=12).contains(&hour) {
            return None;
        }
        hour = hour % 12 + if pm { 12 } else { 0 };
    }
    if !(0..24).contains(&hour) || !(0..60).contains(&minute) || !(0.0..60.0).contains(&second) {
        return None;
    }
    Some(hour * 3600 + minute * 60 + second.floor() as i64)
}

/// Seconds since midnight of a date/time value.
fn time_of_day(value: &DaxValue) -> Result<i64, String> {
    let fraction = |serial: f64| ((serial - serial.floor()) * DAY_SECONDS as f64).round() as i64 % DAY_SECONDS;
    match value {
        DaxValue::Text(s) => parse_time_text(s).ok_or_else(|| format!("Não é uma data/hora: \"{s}\"")),
        other => Ok(fraction(other.as_f64().unwrap_or(0.0))),
    }
}

fn now_serial(utc: bool) -> f64 {
    let now = if utc { chrono::Utc::now().naive_utc() } else { chrono::Local::now().naive_local() };
    let day = civil_to_serial(now.year(), now.month(), now.day());
    day + now.num_seconds_from_midnight() as f64 / DAY_SECONDS as f64
}

/// Local (or UTC) date as `YYYY-MM-DD`, the representation TODAY/DATE use.
fn today(utc: bool) -> DaxValue {
    DaxValue::Text(crate::dax::functions::serial_to_iso(now_serial(utc).floor()))
}

pub fn try_eval(fname: &str, args: &[DaxValue]) -> Result<Option<DaxValue>, String> {
    let arg = |i: usize| args.get(i);
    let num = |i: usize| -> Result<f64, String> {
        match arg(i) {
            None | Some(DaxValue::Blank) => Ok(0.0),
            Some(v) => v
                .as_f64()
                .or_else(|| match v {
                    DaxValue::Text(s) => parse_iso_to_serial(s),
                    _ => None,
                })
                .ok_or_else(|| format!("{fname}: argumento não numérico")),
        }
    };
    let flag = |i: usize| arg(i).is_some_and(DaxValue::as_bool);
    let number = |v: f64| -> Result<DaxValue, String> {
        if v.is_finite() {
            Ok(DaxValue::number_smart(v))
        } else {
            Err(format!("{fname}: argumentos fora do domínio"))
        }
    };
    let domain = |ok: bool| if ok { Ok(()) } else { Err(format!("{fname}: argumentos fora do domínio")) };

    let value = match fname {
        "TIME" => {
            let (h, m, s) = (num(0)?.trunc(), num(1)?.trunc(), num(2)?.trunc());
            domain([h, m, s].iter().all(|v| (0.0..=32_767.0).contains(v)))?;
            let seconds = (h as i64 * 3600 + m as i64 * 60 + s as i64) % DAY_SECONDS;
            DaxValue::DateTime(seconds as f64 / DAY_SECONDS as f64)
        }
        "TIMEVALUE" => match arg(0) {
            None | Some(DaxValue::Blank) => DaxValue::Blank,
            Some(v) => DaxValue::DateTime(time_of_day(v)? as f64 / DAY_SECONDS as f64),
        },
        "HOUR" | "MINUTE" | "SECOND" => match arg(0) {
            None | Some(DaxValue::Blank) => DaxValue::Blank,
            Some(v) => {
                let t = time_of_day(v)?;
                DaxValue::Integer(match fname {
                    "HOUR" => t / 3600,
                    "MINUTE" => t % 3600 / 60,
                    _ => t % 60,
                })
            }
        },
        "NOW" => DaxValue::DateTime(now_serial(false)),
        "UTCNOW" => DaxValue::DateTime(now_serial(true)),
        "TODAY" => today(false),
        "UTCTODAY" => today(true),

        "COT" => number(1.0 / num(0)?.tan())?,
        "ACOT" => number(FRAC_PI_2 - num(0)?.atan())?,
        "COTH" => number(1.0 / num(0)?.tanh())?,
        "ACOTH" => {
            let x = num(0)?;
            domain(x.abs() > 1.0)?;
            number(0.5 * ((x + 1.0) / (x - 1.0)).ln())?
        }

        "NORM.DIST" => {
            let (x, mean, sd) = (num(0)?, num(1)?, num(2)?);
            domain(sd > 0.0)?;
            let z = (x - mean) / sd;
            number(if flag(3) { norm_cdf(z) } else { norm_pdf(z) / sd })?
        }
        "NORM.S.DIST" => {
            let z = num(0)?;
            number(if flag(1) { norm_cdf(z) } else { norm_pdf(z) })?
        }
        "NORM.INV" => {
            let (p, mean, sd) = (num(0)?, num(1)?, num(2)?);
            domain(p > 0.0 && p < 1.0 && sd > 0.0)?;
            number(mean + sd * norm_inv(p))?
        }
        "NORM.S.INV" => {
            let p = num(0)?;
            domain(p > 0.0 && p < 1.0)?;
            number(norm_inv(p))?
        }
        "T.DIST" => {
            let (x, df) = (num(0)?, num(1)?.trunc());
            domain(df >= 1.0)?;
            number(if flag(2) {
                t_cdf(x, df)
            } else {
                (ln_gamma((df + 1.0) / 2.0) - ln_gamma(df / 2.0) - 0.5 * (df * PI).ln()
                    - (df + 1.0) / 2.0 * (1.0 + x * x / df).ln())
                .exp()
            })?
        }
        "T.DIST.RT" => {
            let (x, df) = (num(0)?, num(1)?.trunc());
            domain(df >= 1.0)?;
            number(t_cdf(-x, df))?
        }
        "T.DIST.2T" => {
            let (x, df) = (num(0)?, num(1)?.trunc());
            domain(df >= 1.0 && x >= 0.0)?;
            number(2.0 * t_cdf(-x, df))?
        }
        "T.INV" => {
            let (p, df) = (num(0)?, num(1)?.trunc());
            domain(p > 0.0 && p < 1.0 && df >= 1.0)?;
            number(t_inv(p, df))?
        }
        "T.INV.2T" => {
            let (p, df) = (num(0)?, num(1)?.trunc());
            domain(p > 0.0 && p <= 1.0 && df >= 1.0)?;
            number(t_inv(1.0 - p / 2.0, df))?
        }
        "CHISQ.DIST" => {
            let (x, df) = (num(0)?, num(1)?.trunc());
            domain(x >= 0.0 && df >= 1.0)?;
            number(if flag(2) {
                gamma_p(df / 2.0, x / 2.0)
            } else {
                ((df / 2.0 - 1.0) * x.ln() - x / 2.0 - df / 2.0 * 2f64.ln() - ln_gamma(df / 2.0)).exp()
            })?
        }
        "CHISQ.DIST.RT" => {
            let (x, df) = (num(0)?, num(1)?.trunc());
            domain(x >= 0.0 && df >= 1.0)?;
            number(gamma_q(df / 2.0, x / 2.0))?
        }
        "CHISQ.INV" | "CHISQ.INV.RT" => {
            let (p, df) = (num(0)?, num(1)?.trunc());
            domain((0.0..=1.0).contains(&p) && df >= 1.0)?;
            let right = fname == "CHISQ.INV.RT";
            domain(if right { p > 0.0 } else { p < 1.0 })?;
            number(invert(0.0, df.max(1.0), |x| {
                if right {
                    p - gamma_q(df / 2.0, x / 2.0)
                } else {
                    gamma_p(df / 2.0, x / 2.0) - p
                }
            }))?
        }
        "BETA.DIST" => {
            let (x, a, b) = (num(0)?, num(1)?, num(2)?);
            let lo = num(4)?;
            let hi = if arg(5).is_some() { num(5)? } else { 1.0 };
            domain(a > 0.0 && b > 0.0 && hi > lo && x >= lo && x <= hi)?;
            let u = (x - lo) / (hi - lo);
            number(if flag(3) {
                beta_inc(a, b, u)
            } else {
                (ln_gamma(a + b) - ln_gamma(a) - ln_gamma(b) + (a - 1.0) * u.ln() + (b - 1.0) * (1.0 - u).ln()).exp()
                    / (hi - lo)
            })?
        }
        "BETA.INV" => {
            let (p, a, b) = (num(0)?, num(1)?, num(2)?);
            let lo = num(3)?;
            let hi = if arg(4).is_some() { num(4)? } else { 1.0 };
            domain(p > 0.0 && p <= 1.0 && a > 0.0 && b > 0.0 && hi > lo)?;
            let (mut low, mut high) = (0.0, 1.0);
            for _ in 0..200 {
                let mid = 0.5 * (low + high);
                if beta_inc(a, b, mid) < p {
                    low = mid;
                } else {
                    high = mid;
                }
            }
            number(lo + (hi - lo) * 0.5 * (low + high))?
        }
        "EXPON.DIST" => {
            let (x, lambda) = (num(0)?, num(1)?);
            domain(x >= 0.0 && lambda > 0.0)?;
            number(if flag(2) { -(-lambda * x).exp_m1() } else { lambda * (-lambda * x).exp() })?
        }
        "POISSON.DIST" => {
            let (x, mean) = (num(0)?.trunc(), num(1)?);
            domain(x >= 0.0 && mean >= 0.0)?;
            number(if flag(2) {
                gamma_q(x + 1.0, mean)
            } else if mean == 0.0 {
                f64::from(u8::from(x == 0.0))
            } else {
                (x * mean.ln() - mean - ln_gamma(x + 1.0)).exp()
            })?
        }
        "CONFIDENCE.NORM" | "CONFIDENCE.T" => {
            let (alpha, sd, size) = (num(0)?, num(1)?, num(2)?.trunc());
            domain(alpha > 0.0 && alpha < 1.0 && sd > 0.0 && size >= 1.0)?;
            let critical = if fname == "CONFIDENCE.NORM" {
                norm_inv(1.0 - alpha / 2.0)
            } else {
                domain(size >= 2.0)?;
                t_inv(1.0 - alpha / 2.0, size - 1.0)
            };
            number(critical * sd / size.sqrt())?
        }

        "CUMIPMT" | "CUMPRINC" => {
            let (rate, nper, pv) = (num(0)?, num(1)?, num(2)?);
            let (start, end, kind) = (num(3)?.ceil(), num(4)?.trunc(), num(5)?);
            domain(rate > 0.0 && nper > 0.0 && pv > 0.0 && start >= 1.0 && end >= start && end <= nper)?;
            domain(kind == 0.0 || kind == 1.0)?;
            let factor = (1.0 + rate).powf(nper);
            let payment = -pv * factor * rate / ((1.0 + rate * kind) * (factor - 1.0));
            let (mut balance, mut interest_sum, mut principal_sum) = (pv, 0.0, 0.0);
            for period in 1..=end as u32 {
                // With payments in advance the first one is all principal.
                let interest = if kind == 1.0 && period == 1 { 0.0 } else { -balance * rate };
                let principal = payment - interest;
                balance += principal;
                if f64::from(period) >= start {
                    interest_sum += interest;
                    principal_sum += principal;
                }
            }
            number(if fname == "CUMIPMT" { interest_sum } else { principal_sum })?
        }
        "ISPMT" => {
            let (rate, per, nper, pv) = (num(0)?, num(1)?, num(2)?, num(3)?);
            domain(nper != 0.0)?;
            number(pv * rate * (per / nper - 1.0))?
        }
        "PDURATION" => {
            let (rate, pv, fv) = (num(0)?, num(1)?, num(2)?);
            domain(rate > 0.0 && pv > 0.0 && fv > 0.0)?;
            number((fv.ln() - pv.ln()) / rate.ln_1p())?
        }
        "RRI" => {
            let (nper, pv, fv) = (num(0)?, num(1)?, num(2)?);
            domain(nper > 0.0 && pv != 0.0 && fv / pv >= 0.0)?;
            number((fv / pv).powf(1.0 / nper) - 1.0)?
        }
        _ => return Ok(None),
    };
    Ok(Some(value))
}

/// Lanczos approximation (g = 7), x > 0.
fn ln_gamma(x: f64) -> f64 {
    const G: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    if x < 0.5 {
        return (PI / (PI * x).sin()).ln() - ln_gamma(1.0 - x);
    }
    let x = x - 1.0;
    let sum = G.iter().enumerate().skip(1).fold(G[0], |acc, (i, g)| acc + g / (x + i as f64));
    let t = x + 7.5;
    0.5 * (2.0 * PI).ln() + (x + 0.5) * t.ln() - t + sum.ln()
}

/// Regularized lower incomplete gamma P(a, x).
fn gamma_p(a: f64, x: f64) -> f64 {
    if x <= 0.0 {
        0.0
    } else if x < a + 1.0 {
        gamma_series(a, x)
    } else {
        1.0 - gamma_fraction(a, x)
    }
}

/// Regularized upper incomplete gamma Q(a, x), accurate in both tails.
fn gamma_q(a: f64, x: f64) -> f64 {
    if x <= 0.0 {
        1.0
    } else if x < a + 1.0 {
        1.0 - gamma_series(a, x)
    } else {
        gamma_fraction(a, x)
    }
}

fn gamma_series(a: f64, x: f64) -> f64 {
    let (mut term, mut sum, mut n) = (1.0 / a, 1.0 / a, a);
    for _ in 0..10_000 {
        n += 1.0;
        term *= x / n;
        sum += term;
        if term.abs() < sum.abs() * 1e-17 {
            break;
        }
    }
    sum * (-x + a * x.ln() - ln_gamma(a)).exp()
}

fn gamma_fraction(a: f64, x: f64) -> f64 {
    const TINY: f64 = 1e-300;
    let mut b = x + 1.0 - a;
    let mut c = 1.0 / TINY;
    let mut d = 1.0 / b;
    let mut h = d;
    for i in 1..10_000 {
        let an = -f64::from(i) * (f64::from(i) - a);
        b += 2.0;
        d = an * d + b;
        d = 1.0 / if d.abs() < TINY { TINY } else { d };
        c = b + an / c;
        if c.abs() < TINY {
            c = TINY;
        }
        h *= d * c;
        if (d * c - 1.0).abs() < 1e-16 {
            break;
        }
    }
    h * (-x + a * x.ln() - ln_gamma(a)).exp()
}

/// Regularized incomplete beta I_x(a, b).
fn beta_inc(a: f64, b: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let front = (ln_gamma(a + b) - ln_gamma(a) - ln_gamma(b) + a * x.ln() + b * (-x).ln_1p()).exp();
    if x < (a + 1.0) / (a + b + 2.0) {
        front * beta_fraction(a, b, x) / a
    } else {
        1.0 - front * beta_fraction(b, a, 1.0 - x) / b
    }
}

fn beta_fraction(a: f64, b: f64, x: f64) -> f64 {
    const TINY: f64 = 1e-300;
    let guard = |v: f64| if v.abs() < TINY { TINY } else { v };
    let mut c = 1.0;
    let mut d = 1.0 / guard(1.0 - (a + b) * x / (a + 1.0));
    let mut h = d;
    for m in 1..10_000 {
        let m = f64::from(m);
        let even = m * (b - m) * x / ((a + 2.0 * m - 1.0) * (a + 2.0 * m));
        d = 1.0 / guard(1.0 + even * d);
        c = guard(1.0 + even / c);
        h *= d * c;
        let odd = -(a + m) * (a + b + m) * x / ((a + 2.0 * m) * (a + 2.0 * m + 1.0));
        d = 1.0 / guard(1.0 + odd * d);
        c = guard(1.0 + odd / c);
        h *= d * c;
        if (d * c - 1.0).abs() < 1e-16 {
            break;
        }
    }
    h
}

fn norm_pdf(z: f64) -> f64 {
    (-0.5 * z * z).exp() / (2.0 * PI).sqrt()
}

fn norm_cdf(z: f64) -> f64 {
    let tail = 0.5 * gamma_q(0.5, z * z / 2.0);
    if z > 0.0 {
        1.0 - tail
    } else {
        tail
    }
}

fn norm_inv(p: f64) -> f64 {
    // Solve in the lower tail, where the CDF keeps its relative precision.
    if p > 0.5 {
        return -norm_inv(1.0 - p);
    }
    let (mut lo, mut hi) = (-40.0, 0.0);
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if norm_cdf(mid) < p {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

fn t_cdf(x: f64, df: f64) -> f64 {
    let tail = 0.5 * beta_inc(df / 2.0, 0.5, df / (df + x * x));
    if x > 0.0 {
        1.0 - tail
    } else {
        tail
    }
}

fn t_inv(p: f64, df: f64) -> f64 {
    if p == 0.5 {
        return 0.0;
    }
    if p > 0.5 {
        return -t_inv(1.0 - p, df);
    }
    -invert(0.0, 1.0, |x| p - t_cdf(-x, df))
}

/// Root of an increasing function on [lo, ∞): grows the bracket, then bisects.
fn invert(mut lo: f64, mut hi: f64, f: impl Fn(f64) -> f64) -> f64 {
    for _ in 0..1100 {
        if f(hi) >= 0.0 {
            break;
        }
        lo = hi;
        hi *= 2.0;
    }
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if f(mid) < 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}
