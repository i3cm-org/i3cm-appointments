//! Reminders by mail: each person sets how long before an appointment, and a schedule sends what is
//! due. What a person was reminded of is kept by occurrence, so that a late invitation and a new time
//! are still told, and nothing is told twice.

use crate::invite::revision;
use crate::time::{Span, Times, Window, instant, time, zone_named};
use crate::view::{answers, candidates};
use crate::{
    APPOINTMENT, CONFIG, Host, REMINDER, all, all_ends, attrs, calendar, created, end, error,
    first, link, local, text,
};
use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveTime, Utc};
use chrono_tz::Tz;
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// Minutes before the start a person may choose: five minutes to a week.
const ALLOWED: std::ops::RangeInclusive<i64> = 5..=10_080;
/// Minutes a mail may go out early: a run sends some thirty, and a large meeting takes several runs.
const EARLY: i64 = 5;
/// Items of one call of `mail:sendRendered` (it takes 50 at most).
const BATCH: usize = 10;
/// An order has ten seconds, and one that took too long would take as long the next time: after so many
/// seconds no further batch begins. The rest waits for the next run.
const ENOUGH: i64 = 4;
/// Lines in one mail; the rest is counted.
const LINES: usize = 20;
/// The hour whole days count from: nobody wants to be woken at midnight.
const MORNING: u32 = 8;

/// The reminder of a calendar, as the module's account reads it.
fn of(sys: &dyn Host, calendar: &str) -> Result<Option<Value>, String> {
    match all_ends(sys, calendar, "reminder")?.first() {
        Some(id) => Ok(Some(sys.get(id)?)),
        None => Ok(None),
    }
}

fn mailbox(sys: &dyn Host) -> Result<Option<String>, String> {
    let config = sys.query(CONFIG, &json!({ "limit": 1 }))?;
    Ok(attrs(&config["items"][0], CONFIG)
        .and_then(|c| text(c, "reminderMailbox"))
        .map(String::from))
}

/// Where a reminder to an account goes: not to one that is switched off.
fn address(account: &Value) -> Option<&str> {
    let a = attrs(account, "base:Account")?;
    if a.get("deactivated") == Some(&json!(true)) {
        return None;
    }
    text(a, "email")
}

/// What the settings show: the minutes, whether mail can go out at all, and what went wrong last.
pub fn shown(sys: &dyn Host, me: &str, calendar: Option<&str>) -> Result<Value, String> {
    let found = match calendar {
        Some(c) => of(sys, c)?,
        None => None,
    };
    let a = found.as_ref().and_then(|r| attrs(r, REMINDER));
    Ok(json!({
        "minutes": a.and_then(|a| a.get("minutes")),
        "problem": a.and_then(|a| text(a, "problem")),
        "ready": mailbox(sys)?.is_some(),
        "address": address(&sys.get(me)?).is_some(),
    }))
}

/// The caller sets when to be reminded; without `minutes` never again.
pub fn set(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let own = calendar::own(host)?;
    let id = own["id"].as_str().unwrap_or_default();
    let sys = host.as_carrier("system")?;
    let old = of(&*sys, id)?;
    let minutes = &params["minutes"];
    if minutes.is_null() {
        if let Some(r) = old {
            sys.order(&json!([{ "op": "delete", "id": r["id"] }]))?;
        }
        return Ok(json!({ "minutes": null }));
    }
    if !minutes.as_i64().is_some_and(|m| ALLOWED.contains(&m)) {
        return Err(error(
            "appointments.bad_minutes",
            400,
            "this lead time cannot be used",
            "Pass 5 to 10080 minutes, or none to end the reminders.",
            json!({ "min": ALLOWED.start(), "max": ALLOWED.end() }),
        ));
    }
    let language = if params["language"]
        .as_str()
        .is_some_and(|l| l.starts_with("de"))
    {
        "de"
    } else {
        "en"
    };
    let v = json!({ "minutes": minutes, "language": language });
    if let Some(r) = old {
        sys.order(&json!([{ "op": "update", "id": r["id"], "types": { REMINDER: v } }]))?;
    } else {
        let n = local("reminder");
        let out = sys.order(&json!([
            { "op": "create", "ref": n, "room": calendar::room(&own, "ownRoom")?, "types": { REMINDER: v } },
            link("appointments:Reminder.calendar", &n, id),
        ]))?;
        created(&out, &n)?;
    }
    Ok(json!({ "minutes": minutes }))
}

/// The address of the owner of a calendar.
fn recipient(sys: &dyn Host, calendar: &str) -> Result<Option<String>, String> {
    match first(&sys.get(calendar)?, "owner") {
        Some(owner) => Ok(address(&sys.get(&owner)?).map(String::from)),
        None => Ok(None),
    }
}

/// One occurrence someone is to be told of.
struct Due {
    begin: DateTime<Utc>,
    key: String,
    span: Span,
    title: String,
    location: Option<String>,
    outstanding: bool,
}

/// An occurrence that may be due, with who takes part.
struct Coming {
    begin: DateTime<Utc>,
    span: Span,
    id: String,
    a: Map<String, Value>,
    organizer: String,
    attendees: Vec<String>,
    replies: HashMap<String, String>,
}

fn begin(s: &Span, zone: Tz) -> DateTime<Utc> {
    match s {
        Span::Timed { start, .. } => *start,
        Span::Days { first, .. } => morning(*first, zone),
    }
}

fn morning(day: NaiveDate, zone: Tz) -> DateTime<Utc> {
    let at = NaiveTime::from_hms_opt(MORNING, 0, 0).unwrap_or_default();
    instant(zone, day.and_time(at))
}

/// Everything that begins before `to`, soonest first.
fn coming(sys: &dyn Host, to: DateTime<Utc>, zone: Tz) -> Result<Vec<Coming>, String> {
    let now = sys.now();
    let w = Window::between(now, to, zone);
    let mut out = vec![];
    for view in candidates(sys, &w, false)? {
        let Some(a) = attrs(&view, APPOINTMENT) else {
            continue;
        };
        // one appointment that cannot be read must not keep everyone from being reminded
        let Ok(times) = Times::read(a) else { continue };
        let at: Vec<Span> = times
            .within(&w)
            .into_iter()
            .filter(|s| (now + Duration::seconds(1)..to).contains(&begin(s, zone)))
            .collect();
        if at.is_empty() {
            continue;
        }
        let attendees = end(sys, &view, "attendees")?;
        let replies = if attendees.is_empty() {
            HashMap::new()
        } else {
            answers(sys, &view, a, &attendees)?
        };
        for span in at {
            out.push(Coming {
                begin: begin(&span, zone),
                span,
                id: view["id"].as_str().unwrap_or_default().to_string(),
                a: a.clone(),
                organizer: first(&view, "organizer").unwrap_or_default(),
                attendees: attendees.clone(),
                replies: replies.clone(),
            });
        }
    }
    out.sort_by_key(|c| c.begin);
    Ok(out)
}

impl Coming {
    /// Whether the owner of a calendar takes part, and whether the answer is still open. Someone
    /// invited through a group takes part once they said so, as for busy times.
    fn concerns(&self, calendar: &str) -> Option<bool> {
        if self.organizer == calendar {
            return Some(false);
        }
        let reply = self.replies.get(calendar).map(String::as_str);
        match reply {
            Some("declined") => None,
            Some(_) => Some(false),
            None => self.attendees.iter().any(|c| c == calendar).then_some(true),
        }
    }

    fn due(&self, outstanding: bool) -> Due {
        Due {
            begin: self.begin,
            key: format!("{} {} {}", self.id, revision(&self.a), self.span.key()),
            span: self.span,
            title: line(text(&self.a, "title").unwrap_or("–")),
            location: text(&self.a, "location").map(line),
            outstanding,
        }
    }
}

/// A text on one line: it goes into a subject.
fn line(s: &str) -> String {
    let flat: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    flat.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether an entry of `sent` is of something still to come; the others are dropped.
fn ahead(key: &str, now: DateTime<Utc>, zone: Tz) -> bool {
    let at = key.rsplit(' ').next().unwrap_or_default();
    match at.parse::<NaiveDate>() {
        Ok(d) => morning(d, zone) > now,
        Err(_) => time(Some(&json!(at))).is_some_and(|t| t > now),
    }
}

/// Schedule: sends each person one mail with all that is due and not told yet. Whoever else starts
/// it only does earlier what the next run would do.
pub fn due(host: &dyn Host) -> Result<Value, String> {
    let sys = host.as_carrier("reminder")?;
    let Some(mailbox) = mailbox(&*sys)? else {
        return Ok(json!({ "sent": 0, "off": true }));
    };
    let wanted = all(&*sys, REMINDER, "minutes.exists()", usize::MAX)?;
    let lead = |r: &Value| attrs(r, REMINDER).and_then(|a| a.get("minutes")?.as_i64());
    let Some(most) = wanted.iter().filter_map(lead).max() else {
        return Ok(json!({ "sent": 0, "failed": 0, "more": false }));
    };
    // A call of the module mail that is refused fails the whole run; what an administrator has yet to
    // set up is told instead.
    if !sys.may(&mailbox, "read")? {
        return Ok(json!({ "sent": 0, "problem": "mailbox" }));
    }
    let allowed = match first(&sys.get(&mailbox)?, "room") {
        Some(room) => sys.may(&room, "create@mail:SendRight")?,
        None => false,
    };
    if !allowed {
        return Ok(json!({ "sent": 0, "problem": "right" }));
    }
    let now = sys.now();
    let zone = zone_named(&sys.zone()?).unwrap_or(Tz::UTC);
    let reach = |m: i64| now + Duration::minutes(m.min(*ALLOWED.end()) + EARLY);
    let coming = coming(&*sys, reach(most), zone)?;

    let mut ready: Vec<(Vec<Due>, Vec<Value>, &Value, String)> = vec![];
    for r in &wanted {
        let (Some(a), Some(m), Some(calendar)) =
            (attrs(r, REMINDER), lead(r), first(r, "calendar"))
        else {
            continue;
        };
        let told: Vec<&str> = a
            .get("sent")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let news: Vec<Due> = coming
            .iter()
            .take_while(|c| c.begin < reach(m))
            .filter_map(|c| Some(c.due(c.concerns(&calendar)?)))
            .filter(|d| !told.contains(&d.key.as_str()))
            .collect();
        if news.is_empty() {
            continue;
        }
        let sent = told
            .into_iter()
            .filter(|k| ahead(k, now, zone))
            .map(|k| json!(k))
            .chain(news.iter().map(|d| json!(d.key)))
            .collect();
        ready.push((news, sent, r, calendar));
    }
    ready.sort_by_key(|(news, ..)| news[0].begin);

    let (mut sent, mut failed, mut more) = (0, 0, false);
    for (n, batch) in ready.chunks(BATCH).enumerate() {
        if n > 0 && (sys.now() - now).num_seconds() >= ENOUGH {
            more = true;
            break;
        }
        // without an address nothing is noted: it is told once there is one
        let mut reached = vec![];
        for (news, told, r, calendar) in batch {
            if let Some(to) = recipient(&*sys, calendar)? {
                reached.push((news, told, r, to));
            }
        }
        if reached.is_empty() {
            continue;
        }
        let items: Vec<Value> = reached
            .iter()
            .map(|(news, _, r, to)| {
                let german = attrs(r, REMINDER).and_then(|a| text(a, "language")) == Some("de");
                let (subject, body) = letter(news, german, zone);
                json!({ "to": [to], "subject": subject, "parts": { "text": body } })
            })
            .collect();
        let out = sys.foreign(
            "mail:sendRendered",
            &json!({ "mailbox": mailbox, "items": items }),
        )?;
        let mut notes = vec![];
        for (i, (_, told, r, _)) in reached.iter().enumerate() {
            // An address mail refuses is refused the next time as well: it is noted and shown to
            // the person, and not tried again for the same appointment.
            let e = &out["results"][i]["error"];
            let problem = if e.is_null() {
                sent += 1;
                Value::Null
            } else {
                failed += 1;
                json!(e["error_id"].as_str().unwrap_or("mail"))
            };
            notes.push(json!({ "op": "update", "id": r["id"], "types": { REMINDER: { "sent": told, "problem": problem } } }));
        }
        sys.order(&json!(notes))?;
    }
    Ok(json!({ "sent": sent, "failed": failed, "more": more }))
}

/// Subject and text of a mail.
fn letter(news: &[Due], german: bool, zone: Tz) -> (String, String) {
    let say = |de: &'static str, en: &'static str| if german { de } else { en };
    let subject = match news {
        [d] => format!(
            "{}: {}, {}",
            say("Erinnerung", "Reminder"),
            d.title,
            when(&d.span, german, zone, true)
        ),
        _ => format!(
            "{}: {} {}",
            say("Erinnerung", "Reminder"),
            news.len(),
            say("Termine", "appointments")
        ),
    };
    let mut body = String::new();
    for d in news.iter().take(LINES) {
        body += &format!("{}\n{}\n", d.title, when(&d.span, german, zone, false));
        if let Some(l) = &d.location {
            body += &format!("{}: {l}\n", say("Ort", "Location"));
        }
        if d.outstanding {
            body += say(
                "Sie haben noch nicht geantwortet.\n",
                "You have not answered yet.\n",
            );
        }
        body += "\n";
    }
    if news.len() > LINES {
        body += &format!(
            "{} {}\n\n",
            news.len() - LINES,
            say(
                "weitere Termine stehen im Kalender.",
                "more appointments are in the calendar."
            )
        );
    }
    body += say(
        "Erinnerungen stellen Sie im Kalender unter „Einstellungen“ ein oder ab.\n",
        "You change or end reminders in the calendar under “Settings”.\n",
    );
    (subject, body)
}

fn when(s: &Span, german: bool, zone: Tz, short: bool) -> String {
    let day = |d: NaiveDate| {
        let n = d.weekday().num_days_from_monday() as usize;
        if german {
            let names = ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"];
            format!("{} {}", names[n], d.format("%d.%m.%Y"))
        } else {
            d.format("%a %-d %b %Y").to_string()
        }
    };
    match s {
        Span::Days { first, last } if first == last || short => day(*first),
        Span::Days { first, last } => format!("{} – {}", day(*first), day(*last)),
        Span::Timed { start, end } => {
            let (a, b) = (start.with_timezone(&zone), end.with_timezone(&zone));
            let from = format!("{}, {}", day(a.date_naive()), a.format("%H:%M"));
            if short {
                from
            } else if a.date_naive() == b.date_naive() {
                format!("{from} – {} ({})", b.format("%H:%M"), b.format("%Z"))
            } else {
                format!(
                    "{from} – {}, {} ({})",
                    day(b.date_naive()),
                    b.format("%H:%M"),
                    b.format("%Z")
                )
            }
        }
    }
}
