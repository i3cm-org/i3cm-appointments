//! When an appointment takes place: its times, and the occurrences of a series.

use crate::rule::{Rule, Until};
use crate::{APPOINTMENT, attrs, error, text};
use chrono::{
    DateTime, Days, Duration, LocalResult, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone, Utc,
};
use chrono_tz::Tz;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// Most days a computation walks through a series before it gives up.
const MAX_STEPS: usize = 40_000;

/// One time an appointment takes place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Span {
    Timed {
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    },
    /// Whole days, both inclusive.
    Days { first: NaiveDate, last: NaiveDate },
}

impl Span {
    /// The start as `skipped` and `originalStart` write it.
    pub fn key(&self) -> String {
        match self {
            Span::Timed { start, .. } => stamp(*start),
            Span::Days { first, .. } => first.to_string(),
        }
    }

    pub fn json(&self) -> Value {
        match self {
            Span::Timed { start, end } => json!({ "start": stamp(*start), "end": stamp(*end) }),
            Span::Days { first, last } => {
                json!({ "firstDay": first.to_string(), "lastDay": last.to_string() })
            }
        }
    }
}

/// A period asked for: points in time, and the days they touch for appointments over whole days.
#[derive(Debug, Clone, Copy)]
pub struct Window {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub first: NaiveDate,
    pub last: NaiveDate,
    pub zone: Tz,
}

impl Window {
    /// `from` inclusive, `to` exclusive, at most `max_days` long; days counted in `zone`.
    pub fn read(params: &Value, zone: Tz, max_days: i64) -> Result<Window, String> {
        let (from, to) = match (time(params.get("from")), time(params.get("to"))) {
            (Some(a), Some(b)) if a < b && b - a <= Duration::days(max_days) => (a, b),
            _ => {
                return Err(error(
                    "appointments.bad_period",
                    400,
                    "the period cannot be used",
                    "Pass from and to as RFC 3339 times, from before to, not further apart than maxDays.",
                    json!({ "maxDays": max_days }),
                ));
            }
        };
        Ok(Window::between(from, to, zone))
    }

    pub fn between(from: DateTime<Utc>, to: DateTime<Utc>, zone: Tz) -> Window {
        Window {
            from,
            to,
            first: from.with_timezone(&zone).date_naive(),
            last: (to - Duration::seconds(1))
                .with_timezone(&zone)
                .date_naive(),
            zone,
        }
    }

    pub fn meets(&self, s: &Span) -> bool {
        match s {
            Span::Timed { start, end } => *start < self.to && *end > self.from,
            Span::Days { first, last } => *first <= self.last && *last >= self.first,
        }
    }
}

pub fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub fn time(v: Option<&Value>) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(v?.as_str()?)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

fn day(v: Option<&Value>) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(v?.as_str()?, "%Y-%m-%d").ok()
}

/// The instant of a wall-clock time. A time summer time leaves out moves forward by the length of
/// the gap; one that exists twice is the earlier instant.
pub fn instant(zone: Tz, local: NaiveDateTime) -> DateTime<Utc> {
    match zone.from_local_datetime(&local) {
        LocalResult::Single(t) => t.with_timezone(&Utc),
        LocalResult::Ambiguous(a, b) => a.min(b).with_timezone(&Utc),
        LocalResult::None => {
            // the offset that held before the gap gives the shifted instant
            // (a zone that changed sides of the date line left out a whole day)
            [3, 30]
                .into_iter()
                .map(Duration::hours)
                .find_map(|d| {
                    Some(
                        zone.from_local_datetime(&(local - d))
                            .earliest()?
                            .with_timezone(&Utc)
                            + d,
                    )
                })
                .unwrap_or_else(|| local.and_utc())
        }
    }
}

pub fn zone_named(name: &str) -> Result<Tz, String> {
    name.parse().map_err(|_| {
        error(
            "appointments.bad_zone",
            400,
            "the time zone is not known",
            "Use an IANA name such as Europe/Berlin.",
            json!({ "zone": name }),
        )
    })
}

/// The times of an appointment, read from its attributes and checked.
#[derive(Debug, Clone)]
pub struct Times {
    pub base: Span,
    pub rule: Option<Rule>,
    pub zone: Option<Tz>,
    pub skipped: Vec<String>,
}

fn bad_time(description: &str, hint: &str) -> String {
    error("appointments.bad_time", 409, description, hint, json!({}))
}

impl Times {
    pub fn of(view: &Value) -> Result<Times, String> {
        Self::read(attrs(view, APPOINTMENT).ok_or_else(crate::not_an_appointment)?)
    }

    pub fn read(a: &Map<String, Value>) -> Result<Times, String> {
        let set = |k: &str| a.get(k).is_some_and(|v| !v.is_null());
        let timed = set("start") || set("end");
        let days = set("firstDay") || set("lastDay");
        let base = match (timed, days) {
            (true, false) => match (time(a.get("start")), time(a.get("end"))) {
                (Some(start), Some(end)) if start < end => Span::Timed { start, end },
                _ => {
                    return Err(bad_time(
                        "the appointment does not end after it starts",
                        "Set start and end, end after start.",
                    ));
                }
            },
            (false, true) => match (day(a.get("firstDay")), day(a.get("lastDay"))) {
                (Some(first), Some(last)) if first <= last => Span::Days { first, last },
                _ => {
                    return Err(bad_time(
                        "the last day lies before the first",
                        "Set firstDay and lastDay, both inclusive.",
                    ));
                }
            },
            _ => {
                return Err(bad_time(
                    "the appointment needs one kind of time",
                    "Set either start and end, or firstDay and lastDay.",
                ));
            }
        };
        let zone = text(a, "zone").map(zone_named).transpose()?;
        let skipped: Vec<String> = a
            .get("skipped")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(String::from))
            .collect();
        let rule = match text(a, "recurrence") {
            None => None,
            Some(r) => Some(Rule::parse(r).map_err(|part| {
                error(
                    "appointments.bad_rule",
                    409,
                    "the recurrence rule cannot be used",
                    "See the supported rules in docs/developer/types.md.",
                    json!({ "part": part }),
                )
            })?),
        };
        let t = Times {
            base,
            rule,
            zone,
            skipped,
        };
        t.check_series()?;
        Ok(t)
    }

    fn check_series(&self) -> Result<(), String> {
        let timed = matches!(self.base, Span::Timed { .. });
        // the exact form only: another spelling would leave out nothing, and any text could follow
        if self
            .skipped
            .iter()
            .any(|k| normal_key(k).as_ref() != Some(k) || k.contains('T') != timed)
        {
            return Err(bad_time(
                "skipped names something that is no start",
                "Write UTC times without fractions, or days in an all-day series.",
            ));
        }
        if self.rule.is_none() {
            if !self.skipped.is_empty() {
                return Err(bad_time(
                    "only a series leaves out occurrences",
                    "Clear skipped, or set a recurrence.",
                ));
            }
            return Ok(());
        }
        if timed && self.zone.is_none() {
            return Err(bad_time(
                "a series with times needs a time zone",
                "Set zone, e.g. Europe/Berlin.",
            ));
        }
        if self.all(self.first_day()).next().map(|s| s.key()) != Some(self.base.key()) {
            return Err(bad_time(
                "the series does not begin with its own start",
                "Let the rule include the day the appointment starts, and UNTIL not lie before it.",
            ));
        }
        Ok(())
    }

    /// The day the first occurrence begins, in the zone of the series.
    fn first_day(&self) -> NaiveDate {
        match self.base {
            Span::Timed { start, .. } => start
                .with_timezone(&self.zone.unwrap_or(Tz::UTC))
                .date_naive(),
            Span::Days { first, .. } => first,
        }
    }

    /// The day from which on an occurrence can still touch `day`.
    fn reach(&self, day: NaiveDate) -> NaiveDate {
        let long = match self.base {
            Span::Timed { start, end } => (end - start).num_days() + 2,
            Span::Days { first, last } => (last - first).num_days() + 1,
        };
        day.checked_sub_signed(Duration::days(long))
            .unwrap_or(NaiveDate::MIN)
    }

    /// The end of the rule in the form of a calendar file: UTC for times, a day for whole days.
    pub fn until_text(&self) -> Option<String> {
        let until = self.rule.as_ref()?.until?;
        let zone = self.zone.unwrap_or(Tz::UTC);
        Some(match self.base {
            Span::Days { .. } => match until {
                Until::Day(d) => d,
                Until::Local(t) => t.date(),
                Until::Instant(t) => t.date_naive(),
            }
            .format("%Y%m%d")
            .to_string(),
            Span::Timed { .. } => match until {
                Until::Day(d) => instant(zone, d.and_hms_opt(23, 59, 59).unwrap_or_default()),
                Until::Local(t) => instant(zone, t),
                Until::Instant(t) => t,
            }
            .format("%Y%m%dT%H%M%SZ")
            .to_string(),
        })
    }

    /// When a series with an end is over; `None` for one without, and for a single appointment.
    pub fn series_end(&self) -> Option<DateTime<Utc>> {
        let rule = self.rule.as_ref()?;
        if rule.count.is_none() && rule.until.is_none() {
            return None;
        }
        // near the end only, where the rule allows it
        let near = match rule.until {
            Some(Until::Day(d)) => d,
            Some(Until::Local(t)) => t.date(),
            Some(Until::Instant(t)) => t.date_naive(),
            None => self.first_day(),
        };
        let back = near
            .checked_sub_days(Days::new(1500))
            .unwrap_or(near)
            .max(self.first_day());
        let walk = |from: NaiveDate| {
            let mut n = 0;
            let last = self.all(from).take(MAX_STEPS).inspect(|_| n += 1).last();
            (last, n)
        };
        let (last, n) = match walk(back) {
            (None, _) => walk(self.first_day()),
            x => x,
        };
        // a series too long to walk through counts as one without an end
        if n >= MAX_STEPS {
            return None;
        }
        Some(match last? {
            Span::Timed { end, .. } => end,
            // days end somewhere on earth half a day later than in UTC
            Span::Days { last, .. } => last
                .checked_add_days(Days::new(2))?
                .and_time(chrono::NaiveTime::MIN)
                .and_utc(),
        })
    }

    /// Occurrences in order, the ones left out included; those well before `near` may be missing. A
    /// single appointment has one.
    fn all(&self, near: NaiveDate) -> Box<dyn Iterator<Item = Span> + '_> {
        let Some(rule) = &self.rule else {
            return Box::new(std::iter::once(self.base));
        };
        match self.base {
            Span::Days { first, last } => {
                let more = (last - first).num_days().unsigned_abs();
                Box::new(
                    rule.days(first, near)
                        .take_while(move |d| match rule.until {
                            Some(Until::Day(u)) => *d <= u,
                            Some(Until::Instant(u)) => *d <= u.date_naive(),
                            Some(Until::Local(u)) => *d <= u.date(),
                            None => true,
                        })
                        .map_while(move |d| {
                            Some(Span::Days {
                                first: d,
                                last: d.checked_add_days(Days::new(more))?,
                            })
                        }),
                )
            }
            Span::Timed { start, end } => {
                let zone = self.zone.unwrap_or(Tz::UTC);
                let local = start.with_timezone(&zone).naive_local();
                let long = end - start;
                Box::new(
                    rule.days(local.date(), near)
                        .map(move |d| {
                            // the start itself: an hour that exists twice does not tell which it is
                            let own = d == local.date();
                            (
                                d,
                                if own {
                                    start
                                } else {
                                    instant(zone, d.and_time(local.time()))
                                },
                            )
                        })
                        .take_while(move |(d, t)| match rule.until {
                            Some(Until::Day(u)) => *d <= u,
                            Some(Until::Instant(u)) => *t <= u,
                            Some(Until::Local(u)) => d.and_time(local.time()) <= u,
                            None => true,
                        })
                        .map(move |(_, t)| Span::Timed {
                            start: t,
                            end: t + long,
                        }),
                )
            }
        }
    }

    /// The occurrences that touch the window, without those left out.
    pub fn within(&self, w: &Window) -> Vec<Span> {
        self.all(self.reach(w.first))
            .take(MAX_STEPS)
            .take_while(|s| match s {
                Span::Timed { start, .. } => *start < w.to,
                Span::Days { first, .. } => *first <= w.last,
            })
            .filter(|s| w.meets(s) && !self.skipped.contains(&s.key()))
            .collect()
    }

    /// Where a series is cut so that nothing takes place from `from` on, a time or a day: the first
    /// start that is too late, in the form of `skipped`, and the end of the rule. `None` for
    /// something else, or when nothing would be left.
    pub fn cut(&self, from: &str) -> Option<(String, String)> {
        let v = Value::String(from.to_string());
        let (at, on) = (time(Some(&v)), day(Some(&v)));
        let zone = self.zone.unwrap_or(Tz::UTC);
        match self.base {
            Span::Timed { start, .. } => {
                let at =
                    at.or_else(|| Some(instant(zone, on?.and_time(chrono::NaiveTime::MIN))))?;
                let last = at - Duration::seconds(1);
                (last >= start).then(|| (stamp(at), last.format("%Y%m%dT%H%M%SZ").to_string()))
            }
            Span::Days { first, .. } => {
                let on = on?;
                (on > first)
                    .then(|| Some((on.to_string(), on.pred_opt()?.format("%Y%m%d").to_string())))?
            }
        }
    }

    /// The last day the rule may yield, in the zone of the series: an end by a time of day would cut
    /// off the last occurrence once the series starts later in the day.
    fn until_day(&self) -> Option<NaiveDate> {
        let until = self.rule.as_ref()?.until?;
        let zone = self.zone.unwrap_or(Tz::UTC);
        let (Span::Timed { start, .. }, false) = (self.base, matches!(until, Until::Day(_))) else {
            return match until {
                Until::Day(d) => Some(d),
                Until::Local(t) => Some(t.date()),
                Until::Instant(t) => Some(t.date_naive()),
            };
        };
        let clock = start.with_timezone(&zone).time();
        let (d, fits) = match until {
            Until::Local(t) => (t.date(), clock <= t.time()),
            Until::Instant(t) => {
                let d = t.with_timezone(&zone).date_naive();
                (d, instant(zone, d.and_time(clock)) <= t)
            }
            Until::Day(d) => (d, true),
        };
        if fits { Some(d) } else { d.pred_opt() }
    }

    /// The series from its occurrence `from` on, at the time `new` of the same day: its times, its
    /// rule as text, and for each of the starts `keys` that lies in it the start it has now. `None`
    /// when `new` lies on another day, or for a series over whole days.
    pub fn retimed(
        &self,
        from: &Span,
        new: Span,
        keys: &[String],
    ) -> Option<(Times, String, BTreeMap<String, String>)> {
        let zone = self.zone?;
        let on = |s: &Span| match s {
            Span::Timed { start, .. } => Some(start.with_timezone(&zone).date_naive()),
            Span::Days { .. } => None,
        };
        if on(from)? != on(&new)? {
            return None;
        }
        let mut rule = self.rule.clone()?;
        if let Some(c) = rule.count {
            let passed = self
                .all(self.first_day())
                .take(MAX_STEPS)
                .take_while(|s| s < from)
                .count();
            rule.count = Some(c.checked_sub(u32::try_from(passed).ok()?)?);
        }
        rule.until = self.until_day().map(Until::Day);
        let until = self.until_day().map(|d| d.format("%Y%m%d").to_string());
        let text = rule.text(until.as_deref());
        let mut times = Times {
            base: new,
            rule: Some(rule),
            zone: Some(zone),
            skipped: vec![],
        };
        // both run over the same days
        let last = keys.iter().max();
        let moved: BTreeMap<String, String> = self
            .all(self.first_day())
            .take(MAX_STEPS)
            .skip_while(|s| s < from)
            .zip(times.all(times.first_day()))
            .map(|(a, b)| (a.key(), b.key()))
            .take_while(|(a, _)| last.is_some_and(|l| a <= l))
            .filter(|(a, _)| keys.contains(a))
            .collect();
        times.skipped = self
            .skipped
            .iter()
            .filter_map(|k| moved.get(k).cloned())
            .collect();
        Some((times, text, moved))
    }

    /// The occurrence that starts at `key`, unless it is left out already.
    pub fn occurrence(&self, key: &str) -> Option<Span> {
        self.rule.as_ref()?;
        let key = normal_key(key)?;
        if self.skipped.contains(&key) {
            return None;
        }
        let v = Value::String(key.clone());
        let near = time(Some(&v))
            .map(|t| t.date_naive())
            .or_else(|| day(Some(&v)))?;
        // keys of one form sort by time
        self.all(self.reach(near))
            .take(MAX_STEPS)
            .take_while(|s| s.key() <= key)
            .find(|s| s.key() == key)
    }
}

/// A start in the form of `skipped`: UTC without fractions, or a day.
pub fn normal_key(key: &str) -> Option<String> {
    let v = Value::String(key.to_string());
    time(Some(&v))
        .map(stamp)
        .or_else(|| day(Some(&v)).map(|d| d.to_string()))
}

/// Overlapping and adjoining spans joined, so that the result does not tell how many there are.
pub fn joined(mut spans: Vec<Span>) -> Vec<Span> {
    spans.sort_unstable();
    let mut out: Vec<Span> = vec![];
    for s in spans {
        match (out.last_mut(), s) {
            (Some(Span::Timed { end, .. }), Span::Timed { start, end: e }) if start <= *end => {
                *end = e.max(*end)
            }
            (Some(Span::Days { last, .. }), Span::Days { first, last: l })
                if last.succ_opt().is_none_or(|n| first <= n) =>
            {
                *last = l.max(*last)
            }
            _ => out.push(s),
        }
    }
    out
}
