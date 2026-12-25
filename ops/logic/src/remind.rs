//! Reminders by mail: each person sets how long before an appointment, and a schedule sends what is
//! due. What a person was reminded of is kept by occurrence, so that a late invitation and a new time
//! are still told, and nothing is told twice.

use crate::time::{Span, Times, Window, instant, time, zone_named};
use crate::view::{Given, given, in_window};
use crate::{
    APPOINTMENT, CALENDAR, CONFIG, Host, REMINDER, all, all_ends, attrs, calendar, created, end,
    error, first, link, local, text,
};
use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveTime, Utc};
use chrono_tz::Tz;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

/// Minutes before the start a person may choose: five minutes to a week.
const ALLOWED: std::ops::RangeInclusive<i64> = 5..=10_080;
/// Minutes a mail may go out early: a run sends some twenty, and a large meeting takes several runs.
const EARLY: i64 = 5;
/// Items of one call of `mail:sendRendered` (it takes 50 at most).
const BATCH: usize = 5;
/// An order has ten seconds, and one that took too long would take as long the next time. After so many
/// seconds a run stops reading, stops working out who is to be told, and begins no batch that may take
/// longer. The next run starts elsewhere, so that everyone gets their turn.
const READ: i64 = 3;
const GATHER: i64 = 5;
const DONE: i64 = 6;
/// Letters of a title or place that go into a mail.
const LETTERS: usize = 200;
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

/// The mailbox reminders are sent from, or what the administration has yet to set up. A call of the
/// module `mail` that is refused fails the whole run, and without a server to send through it takes
/// mails that never go out: so this is asked first.
fn mailbox(sys: &dyn Host) -> Result<Result<String, &'static str>, String> {
    let config = sys.query(CONFIG, &json!({ "limit": 1 }))?;
    let Some(id) = attrs(&config["items"][0], CONFIG).and_then(|c| text(c, "reminderMailbox"))
    else {
        return Ok(Err("off"));
    };
    if !sys.may(id, "read")? {
        return Ok(Err("mailbox"));
    }
    let view = sys.get(id)?;
    let Some(m) = attrs(&view, "mail:Mailbox") else {
        return Ok(Err("mailbox"));
    };
    let allowed = match first(&view, "room") {
        Some(room) => sys.may(&room, "create@mail:SendRight")?,
        None => false,
    };
    let from = ["sendFrom", "smtpAccount", "account"]
        .iter()
        .find_map(|k| text(m, k));
    Ok(if !allowed {
        Err("right")
    } else if text(m, "smtpServer").is_none() {
        Err("smtp")
    } else if !from.is_some_and(plain) {
        Err("sender")
    } else {
        Ok(id.to_string())
    })
}

/// Whether the module `mail` takes a text as the address of a sender.
fn plain(address: &str) -> bool {
    let bad = |c: char| !c.is_ascii_graphic() || "<>,;:\"()[]\\".contains(c);
    address
        .split_once('@')
        .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty() && !b.contains('@'))
        && !address.contains(bad)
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
pub fn shown(
    host: &dyn Host,
    sys: &dyn Host,
    me: &str,
    calendar: Option<&str>,
) -> Result<Value, String> {
    let found = match calendar {
        Some(c) => of(sys, c)?,
        None => None,
    };
    let a = found.as_ref().and_then(|r| attrs(r, REMINDER));
    Ok(json!({
        "minutes": a.and_then(|a| a.get("minutes")),
        "problem": a.and_then(|a| text(a, "problem")),
        "ready": mailbox(&*host.as_carrier("reminder")?)?.is_ok(),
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

/// An occurrence that may be due.
#[derive(Clone, Copy)]
struct Coming {
    begin: DateTime<Utc>,
    span: Span,
    /// The appointment, by its place in `Who`.
    of: usize,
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

/// An appointment with who takes part.
struct Who {
    view: Value,
    a: Map<String, Value>,
    organizer: String,
    attendees: Vec<String>,
    /// Whether a group is among them.
    group: Option<bool>,
    given: Option<HashMap<String, Given>>,
}

/// Where among the ids, which are random, a run starts: each minute somewhere else. The steps of the
/// golden ratio leave no gap open for long, so that runs that end early reach everything together.
fn start(now: DateTime<Utc>) -> String {
    let minute = now.timestamp() / 60;
    let at = (minute as u32).wrapping_mul(0x9E37_79B9);
    format!("{at:08x}-0000-4000-8000-000000000000")
}

/// What a run has read so far.
struct Run<'a> {
    sys: &'a dyn Host,
    since: DateTime<Utc>,
    zone: Tz,
    appointments: Vec<Who>,
    coming: Vec<Coming>,
    /// The owner of a calendar that belongs to a group.
    groups: HashMap<String, Option<String>>,
    /// Someone was passed over for want of time.
    late: bool,
    /// When working out who is to be told ends.
    gather: i64,
}

impl Run<'_> {
    fn spent(&self) -> i64 {
        (self.sys.now() - self.since).num_seconds()
    }

    /// Reads all that begins before `to`, soonest first; answers whether something was left out.
    fn read(&mut self, to: DateTime<Utc>) -> Result<bool, String> {
        let w = Window::between(self.since, to, self.zone);
        let wh = in_window(&w, false);
        let from = start(self.since);
        let mut after = json!(from);
        let mut round = false;
        let mut cut = false;
        let mut read = false;
        'pages: loop {
            // the first page always: what came before may have taken long already
            if read && self.spent() >= READ {
                cut = true;
                break;
            }
            let mut f = json!({ "where": wh, "limit": 500 });
            if !after.is_null() {
                f["after"] = after;
            }
            let page = self.sys.query(APPOINTMENT, &f)?;
            read = true;
            // a page read is used, however long it took: else a slow run would never get anywhere
            let until = GATHER.max(self.spent() + 1);
            for view in page["items"].as_array().into_iter().flatten() {
                if round && view["id"].as_str().unwrap_or_default() > from.as_str() {
                    break 'pages;
                }
                if self.spent() >= until {
                    cut = true;
                    break 'pages;
                }
                self.take(view, &w)?;
            }
            after = page["next"].clone();
            if after.is_null() {
                if round {
                    break;
                }
                round = true;
            }
        }
        self.coming.sort_by_key(|c| c.begin);
        Ok(cut)
    }

    fn take(&mut self, view: &Value, w: &Window) -> Result<(), String> {
        let Some(a) = attrs(view, APPOINTMENT) else {
            return Ok(());
        };
        // one appointment that cannot be read must not keep everyone from being reminded
        let Ok(times) = Times::read(a) else {
            return Ok(());
        };
        let of = self.appointments.len();
        for span in times.within(w) {
            let begin = begin(&span, self.zone);
            if begin > self.since && begin < w.to {
                self.coming.push(Coming { begin, span, of });
            }
        }
        if self.coming.last().is_some_and(|c| c.of == of) {
            // who takes part is read for these few only
            let view = &self.sys.get(view["id"].as_str().unwrap_or_default())?;
            self.appointments.push(Who {
                a: a.clone(),
                organizer: first(view, "organizer").unwrap_or_default(),
                attendees: end(self.sys, view, "attendees")?,
                group: None,
                given: None,
                view: view.clone(),
            });
        }
        Ok(())
    }

    /// The group an attendee calendar belongs to.
    fn group(&mut self, calendar: &str) -> Result<Option<String>, String> {
        if let Some(g) = self.groups.get(calendar) {
            return Ok(g.clone());
        }
        let view = self.sys.get(calendar)?;
        let group = attrs(&view, CALENDAR).and_then(|c| c.get("group")) == Some(&json!(true));
        let g = first(&view, "owner").filter(|_| group);
        self.groups.insert(calendar.to_string(), g.clone());
        Ok(g)
    }

    /// Whether the owner of a calendar takes part, and whether the answer is still open. Someone
    /// invited through a group takes part once they said so, as for busy times, and as long as they
    /// belong to it: who left the group no longer reads the appointment.
    fn concerns(&mut self, of: usize, person: &mut Person) -> Result<Option<bool>, String> {
        let who = &self.appointments[of];
        if who.organizer == person.calendar {
            return Ok(Some(false));
        }
        let invited = who.attendees.contains(&person.calendar);
        if !invited {
            let any = match who.group {
                Some(g) => g,
                None => {
                    let mut any = false;
                    for c in who.attendees.clone() {
                        any = any || self.group(&c)?.is_some();
                    }
                    self.appointments[of].group = Some(any);
                    any
                }
            };
            if !any {
                return Ok(None);
            }
        }
        // answers are read one by one: only where they decide
        if self.appointments[of].given.is_none() && self.spent() >= self.gather {
            self.late = true;
            return Ok(None);
        }
        let who = &mut self.appointments[of];
        if who.given.is_none() {
            who.given = Some(given(self.sys, &who.view, &who.a, &who.attendees)?);
        }
        let answer = who.given.as_ref().and_then(|g| g.get(&person.calendar));
        let Some(answer) = answer else {
            return Ok(invited.then_some(true));
        };
        if answer.reply == "declined" {
            return Ok(None);
        }
        let via = answer.via.clone();
        if !invited {
            match self.group(&via)? {
                Some(g) if person.belongs(self.sys, &g)? => {}
                _ => return Ok(None),
            }
        }
        Ok(Some(false))
    }
}

struct Person {
    calendar: String,
    groups: Option<HashSet<String>>,
}

impl Person {
    /// Whether the owner of the calendar is in a group, also through another group.
    fn belongs(&mut self, sys: &dyn Host, group: &str) -> Result<bool, String> {
        if self.groups.is_none() {
            let mut seen = HashSet::new();
            let mut open: Vec<String> = first(&sys.get(&self.calendar)?, "owner")
                .into_iter()
                .collect();
            while let Some(x) = open.pop() {
                for m in all_ends(sys, &x, "groupMemberships")? {
                    if let Some(g) = first(&sys.get(&m)?, "group")
                        && seen.insert(g.clone())
                    {
                        open.push(g);
                    }
                }
            }
            self.groups = Some(seen);
        }
        Ok(self.groups.as_ref().is_some_and(|g| g.contains(group)))
    }
}

/// An occurrence as `sent` names it. The start is part of it, so a new time is told again.
fn key(id: &Value, span: &Span) -> String {
    format!("{} {}", id.as_str().unwrap_or_default(), span.key())
}

/// A text on one line, cut short: it goes into a subject, and mail refuses what is too long.
fn line(s: &str) -> String {
    let flat: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let flat = flat.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(LETTERS) {
        Some((at, _)) => format!("{}…", &flat[..at]),
        None => flat,
    }
}

/// Whether an entry of `sent` is of something still to come; the others are dropped.
fn ahead(key: &str, now: DateTime<Utc>, zone: Tz) -> bool {
    let at = key.rsplit(' ').next().unwrap_or_default();
    match at.parse::<NaiveDate>() {
        Ok(d) => morning(d, zone) > now,
        Err(_) => time(Some(&json!(at))).is_some_and(|t| t > now),
    }
}

/// Schedule: sends each person one mail with all that is due and not told yet.
pub fn due(host: &dyn Host) -> Result<Value, String> {
    // two runs at a time would fail each other at the mailbox
    if host.as_carrier("system")?.me() != host.me() {
        return Err(error(
            "appointments.module_only",
            409,
            "only the schedule of the module runs this",
            "Reminders go out by themselves.",
            json!({}),
        ));
    }
    let sys = host.as_carrier("reminder")?;
    let now = sys.now();
    let mailbox = match mailbox(&*sys)? {
        Ok(id) => id,
        Err(problem) => return Ok(json!({ "sent": 0, "problem": problem })),
    };
    let mut wanted = all(&*sys, REMINDER, "minutes.exists()", usize::MAX)?;
    let lead = |r: &Value| attrs(r, REMINDER).and_then(|a| a.get("minutes")?.as_i64());
    let Some(most) = wanted.iter().filter_map(lead).max() else {
        return Ok(json!({ "sent": 0, "failed": 0, "more": false }));
    };
    let from = start(now);
    let at = wanted.partition_point(|r| r["id"].as_str().unwrap_or_default() < from.as_str());
    wanted.rotate_left(at);

    let zone = zone_named(&sys.zone()?).unwrap_or(Tz::UTC);
    let reach = |m: i64| now + Duration::minutes(m.min(*ALLOWED.end()) + EARLY);
    let mut run = Run {
        sys: &*sys,
        since: now,
        zone,
        appointments: vec![],
        coming: vec![],
        groups: HashMap::new(),
        late: false,
        gather: 0,
    };
    let mut more = run.read(reach(most))?;
    run.gather = GATHER.max(run.spent() + 1);

    let mut ready: Vec<(Vec<Due>, Vec<Value>, &Value, String)> = vec![];
    for r in &wanted {
        if run.spent() >= run.gather {
            more = true;
            break;
        }
        let (Some(a), Some(m), Some(calendar)) =
            (attrs(r, REMINDER), lead(r), first(r, "calendar"))
        else {
            continue;
        };
        let told: HashSet<&str> = a
            .get("sent")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let mut person = Person {
            calendar,
            groups: None,
        };
        let mut news = vec![];
        for n in 0..run.coming.len() {
            let Coming { begin, span, of } = run.coming[n];
            if begin >= reach(m) {
                break;
            }
            let key = key(&run.appointments[of].view["id"], &span);
            if told.contains(key.as_str()) {
                continue;
            }
            if let Some(outstanding) = run.concerns(of, &mut person)? {
                let a = &run.appointments[of].a;
                news.push(Due {
                    begin,
                    key,
                    span,
                    title: line(text(a, "title").unwrap_or("–")),
                    location: text(a, "location").map(line),
                    outstanding,
                });
            }
        }
        if news.is_empty() {
            continue;
        }
        let sent = told
            .into_iter()
            .filter(|k| ahead(k, now, zone))
            .map(|k| json!(k))
            .chain(news.iter().map(|d| json!(d.key)))
            .collect();
        ready.push((news, sent, r, person.calendar));
    }
    more = more || run.late;
    ready.sort_by_key(|(news, ..)| news[0].begin);

    let (mut sent, mut failed, mut longest) = (0, 0, 1);
    let mut ready = ready.iter();
    let mut begun = false;
    loop {
        let began = run.spent();
        if begun && began + 2 * longest > DONE {
            more = more || ready.next().is_some();
            break;
        }
        begun = true;
        // without an address nothing is noted: it is told once there is one
        let mut reached = vec![];
        for (news, told, r, calendar) in ready.by_ref() {
            // nor is an account that cannot be read a reason to tell nobody
            if let Ok(Some(to)) = recipient(&*sys, calendar) {
                reached.push((news, told, r, to));
            }
            if reached.len() == BATCH {
                break;
            }
        }
        if reached.is_empty() {
            break;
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
            // What mail refuses, an address as a rule, it refuses the next time as well: it is noted
            // and shown to the person, and not tried again for the same appointment.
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
        longest = longest.max(run.spent() - began);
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
