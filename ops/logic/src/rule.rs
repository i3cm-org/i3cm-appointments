//! Recurrence rules (a subset of RFC 5545) over wall-clock time.
//!
//! Supported: `FREQ=DAILY|WEEKLY|MONTHLY|YEARLY`, `INTERVAL`, `COUNT`, `UNTIL`, `BYDAY` (weekdays for
//! `WEEKLY`; with an ordinal such as `1MO` or `-1FR` for `MONTHLY`) and `BYMONTHDAY` for `MONTHLY`
//! (also negative, counted from the end of the month). Weeks start on Monday. A day that does not
//! exist (31 in a month of 30 days) is left out, as the RFC asks. The rule yields days; the time of
//! day and the zone are added by the caller, so summer time never shifts a series.

use chrono::{DateTime, Datelike, Days, Months, NaiveDate, NaiveDateTime, Utc, Weekday};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

/// Where a series ends by date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Until {
    /// The last day, inclusive.
    Day(NaiveDate),
    /// A point in time, inclusive.
    Instant(DateTime<Utc>),
    /// A wall-clock time in the zone of the series, inclusive.
    Local(NaiveDateTime),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    freq: Freq,
    interval: u32,
    by_day: Vec<(i32, Weekday)>,
    by_month_day: Vec<i32>,
    pub until: Option<Until>,
    pub count: Option<u32>,
}

fn weekday(s: &str) -> Option<Weekday> {
    Some(match s {
        "MO" => Weekday::Mon,
        "TU" => Weekday::Tue,
        "WE" => Weekday::Wed,
        "TH" => Weekday::Thu,
        "FR" => Weekday::Fri,
        "SA" => Weekday::Sat,
        "SU" => Weekday::Sun,
        _ => return None,
    })
}

fn by_day(v: &str) -> Option<(i32, Weekday)> {
    let cut = v.len().checked_sub(2)?;
    let (n, d) = (v.get(..cut)?, v.get(cut..)?);
    let nth = if n.is_empty() {
        0
    } else {
        n.parse().ok().filter(|n: &i32| *n != 0 && n.abs() <= 5)?
    };
    Some((nth, weekday(d)?))
}

fn until(v: &str) -> Option<Until> {
    if let Some(z) = v.strip_suffix('Z') {
        let t = NaiveDateTime::parse_from_str(z, "%Y%m%dT%H%M%S").ok()?;
        return Some(Until::Instant(t.and_utc()));
    }
    if let Ok(t) = NaiveDateTime::parse_from_str(v, "%Y%m%dT%H%M%S") {
        return Some(Until::Local(t));
    }
    NaiveDate::parse_from_str(v, "%Y%m%d").ok().map(Until::Day)
}

fn list<T>(v: &str, one: impl Fn(&str) -> Option<T>) -> Option<Vec<T>> {
    v.split(',').map(|x| one(x.trim())).collect()
}

/// The last day of the month `d` lies in.
fn month_length(d: NaiveDate) -> Option<u32> {
    let next = d.with_day(1)?.checked_add_months(Months::new(1))?;
    Some(next.pred_opt()?.day())
}

impl Rule {
    /// Reads a rule; the error names the part that cannot be used.
    pub fn parse(text: &str) -> Result<Rule, String> {
        let text = text.trim();
        let text = text.strip_prefix("RRULE:").unwrap_or(text);
        let mut freq = None;
        let mut rule = Rule {
            freq: Freq::Daily,
            interval: 1,
            by_day: vec![],
            by_month_day: vec![],
            until: None,
            count: None,
        };
        let mut seen = vec![];
        for part in text.split(';').filter(|p| !p.is_empty()) {
            let bad = || part.to_string();
            let (k, v) = part.split_once('=').ok_or_else(bad)?;
            if seen.contains(&k) {
                return Err(bad());
            }
            seen.push(k);
            match k {
                "FREQ" => {
                    freq = Some(match v {
                        "DAILY" => Freq::Daily,
                        "WEEKLY" => Freq::Weekly,
                        "MONTHLY" => Freq::Monthly,
                        "YEARLY" => Freq::Yearly,
                        _ => return Err(bad()),
                    })
                }
                "INTERVAL" => {
                    rule.interval = v
                        .parse()
                        .ok()
                        .filter(|n| (1..=1000).contains(n))
                        .ok_or_else(bad)?
                }
                "COUNT" => rule.count = Some(v.parse().ok().filter(|n| *n >= 1).ok_or_else(bad)?),
                "UNTIL" => rule.until = Some(until(v).ok_or_else(bad)?),
                "BYDAY" => rule.by_day = list(v, by_day).ok_or_else(bad)?,
                "BYMONTHDAY" => {
                    rule.by_month_day = list(v, |x| {
                        x.parse().ok().filter(|n: &i32| *n != 0 && n.abs() <= 31)
                    })
                    .ok_or_else(bad)?
                }
                "WKST" if v == "MO" => {}
                _ => return Err(bad()),
            }
        }
        rule.freq = freq.ok_or("FREQ")?;
        if rule.until.is_some() && rule.count.is_some() {
            return Err("COUNT with UNTIL".into());
        }
        let ordinals = rule.by_day.iter().any(|(n, _)| *n != 0);
        let fits = match rule.freq {
            Freq::Weekly => rule.by_month_day.is_empty() && !ordinals,
            Freq::Monthly => rule.by_day.is_empty() || rule.by_month_day.is_empty(),
            Freq::Daily | Freq::Yearly => rule.by_day.is_empty() && rule.by_month_day.is_empty(),
        };
        if !fits {
            return Err("BYDAY or BYMONTHDAY".into());
        }
        Ok(rule)
    }

    /// The days of period `n` (day, week, month or year) counted from the one `first` lies in, in
    /// order; `None` once the calendar ends.
    fn period(&self, first: NaiveDate, n: u32) -> Option<Vec<NaiveDate>> {
        let step = n.checked_mul(self.interval)?;
        let mut days = match self.freq {
            Freq::Daily => vec![first.checked_add_days(Days::new(step.into()))?],
            Freq::Weekly => {
                let back = first.weekday().num_days_from_monday();
                let monday = first
                    .checked_sub_days(Days::new(back.into()))?
                    .checked_add_days(Days::new(u64::from(step) * 7))?;
                let on = |d: Weekday| {
                    monday.checked_add_days(Days::new(d.num_days_from_monday().into()))
                };
                if self.by_day.is_empty() {
                    vec![on(first.weekday())?]
                } else {
                    self.by_day.iter().filter_map(|(_, d)| on(*d)).collect()
                }
            }
            Freq::Monthly => {
                let month = first.with_day(1)?.checked_add_months(Months::new(step))?;
                let len = month_length(month)?;
                let mut out = vec![];
                for (nth, d) in &self.by_day {
                    let on: Vec<NaiveDate> = (1..=len)
                        .filter_map(|x| month.with_day(x))
                        .filter(|x| x.weekday() == *d)
                        .collect();
                    match nth {
                        0 => out.extend(on),
                        n if *n > 0 => out.extend(on.get(*n as usize - 1)),
                        n => out.extend(
                            on.len()
                                .checked_sub(n.unsigned_abs() as usize)
                                .map(|i| on[i]),
                        ),
                    }
                }
                for d in &self.by_month_day {
                    let x = if *d > 0 { *d } else { len as i32 + 1 + d };
                    out.extend(u32::try_from(x).ok().and_then(|x| month.with_day(x)));
                }
                if self.by_day.is_empty() && self.by_month_day.is_empty() {
                    out.extend(month.with_day(first.day()));
                }
                out
            }
            Freq::Yearly => {
                let year = first.year().checked_add(i32::try_from(step).ok()?)?;
                if year > 9999 {
                    return None;
                }
                NaiveDate::from_ymd_opt(year, first.month(), first.day())
                    .into_iter()
                    .collect()
            }
        };
        days.sort_unstable();
        days.dedup();
        Some(days)
    }

    /// The rule as text, written anew from what was understood, with the end given.
    pub fn text(&self, until: Option<&str>) -> String {
        let mut out = format!(
            "FREQ={}",
            match self.freq {
                Freq::Daily => "DAILY",
                Freq::Weekly => "WEEKLY",
                Freq::Monthly => "MONTHLY",
                Freq::Yearly => "YEARLY",
            }
        );
        if self.interval > 1 {
            out += &format!(";INTERVAL={}", self.interval);
        }
        let day = |(n, d): &(i32, Weekday)| {
            let d = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"][d.num_days_from_monday() as usize];
            if *n == 0 {
                d.to_string()
            } else {
                format!("{n}{d}")
            }
        };
        for (name, list) in [
            ("BYDAY", self.by_day.iter().map(day).collect::<Vec<_>>()),
            (
                "BYMONTHDAY",
                self.by_month_day.iter().map(i32::to_string).collect(),
            ),
        ] {
            if !list.is_empty() {
                out += &format!(";{name}={}", list.join(","));
            }
        }
        match (until, self.count) {
            (Some(u), _) => out + ";UNTIL=" + u,
            (None, Some(c)) => format!("{out};COUNT={c}"),
            _ => out,
        }
    }

    /// The period a computation for `near` may begin with: one before the one `near` lies in. A rule
    /// with `COUNT` counts from its beginning.
    fn skip_to(&self, first: NaiveDate, near: NaiveDate) -> u32 {
        if self.count.is_some() || near <= first {
            return 0;
        }
        let days = (near - first).num_days();
        let months = i64::from(near.year() - first.year()) * 12 + i64::from(near.month())
            - i64::from(first.month());
        let passed = match self.freq {
            Freq::Daily => days,
            Freq::Weekly => days / 7,
            Freq::Monthly => months,
            Freq::Yearly => months / 12,
        };
        u32::try_from(passed / i64::from(self.interval) - 1).unwrap_or(0)
    }

    /// The days of the series in order, `COUNT` applied and `UNTIL` not; those well before `near` may
    /// be missing. Lazy: take only what is needed.
    pub fn days(&self, first: NaiveDate, near: NaiveDate) -> impl Iterator<Item = NaiveDate> + '_ {
        (self.skip_to(first, near)..)
            .map_while(move |n| self.period(first, n))
            .flatten()
            .take_while(|d| d.year() <= 9999)
            .filter(move |d| *d >= first)
            .take(self.count.map_or(usize::MAX, |c| c as usize))
    }
}
