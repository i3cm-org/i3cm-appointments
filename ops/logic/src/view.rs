//! What others and the caller see: busy times without content, and the caller's agenda.

use crate::calendar::Person;
use crate::freeze::is_frozen;
use crate::invite::{may_change, revision};
use crate::time::{Span, Times, Window, joined, stamp, zone_named};
use crate::{
    ANSWER, APPOINTMENT, CALENDAR, GUEST, Host, all, attrs, calendar, end, error, first, ids,
    not_an_appointment, param, text,
};
use chrono_tz::Tz;
use serde_json::{Map, Value, json};
use std::collections::HashMap;

const MAX_DAYS: i64 = 92;
const MAX_CALENDARS: usize = 50;
const MAX_APPOINTMENTS: usize = 2000;

fn window(host: &dyn Host, params: &Value) -> Result<Window, String> {
    let zone = zone_named(&host.zone()?).unwrap_or(Tz::UTC);
    Window::read(params, zone, MAX_DAYS)
}

/// The filter for what may take place in the window; series are all in and computed later.
pub fn in_window(w: &Window, cancelled: bool) -> String {
    let when = format!(
        "((recurrence.exists() and (seriesEnd.empty() or seriesEnd > '{from}')) or (start < '{}' and end > '{from}') or (firstDay <= '{}' and lastDay >= '{}'))",
        stamp(w.to),
        w.last,
        w.first,
        from = stamp(w.from)
    );
    if cancelled {
        when
    } else {
        format!("status != 'cancelled' and {when}")
    }
}

fn candidates(host: &dyn Host, w: &Window, cancelled: bool) -> Result<Vec<Value>, String> {
    all(
        host,
        APPOINTMENT,
        &in_window(w, cancelled),
        MAX_APPOINTMENTS,
    )
}

/// A valid answer, and the attendee calendar it came through.
pub struct Given {
    pub reply: String,
    pub via: String,
}

/// The valid answers of an appointment, by calendar: those given to its current revision, through an
/// invitation that still stands.
pub fn given(
    host: &dyn Host,
    view: &Value,
    a: &Map<String, Value>,
    attendees: &[String],
) -> Result<HashMap<String, Given>, String> {
    let mut out = HashMap::new();
    for x in end(host, view, "answers")? {
        let x = host.get(&x)?;
        if let (Some(v), Some(c)) = (attrs(&x, ANSWER), first(&x, "calendar"))
            && revision(v) == revision(a)
            && let Some(via) = text(v, "via").filter(|v| attendees.iter().any(|c| c == v))
        {
            let reply = text(v, "reply").unwrap_or_default().to_string();
            let via = via.to_string();
            out.insert(c, Given { reply, via });
        }
    }
    Ok(out)
}

fn answers(
    host: &dyn Host,
    view: &Value,
    a: &Map<String, Value>,
    attendees: &[String],
) -> Result<HashMap<String, String>, String> {
    let given = given(host, view, a, attendees)?;
    Ok(given.into_iter().map(|(c, g)| (c, g.reply)).collect())
}

/// The group a calendar belongs to; `None` for that of a person.
pub fn group_of(calendar: &Value) -> Option<String> {
    let group = attrs(calendar, CALENDAR)?.get("group") == Some(&json!(true));
    first(calendar, "owner").filter(|_| group)
}

/// When calendars are busy. The caller must read the calendars; the times come from the module's
/// reading account and carry neither ids nor content.
pub fn busy(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let asked = ids(params, "calendars")?;
    if asked.is_empty() || asked.len() > MAX_CALENDARS {
        return Err(error(
            "appointments.bad_param",
            400,
            "pass 1 to 50 calendars",
            "Pass calendars as a list of ids.",
            json!({ "max": MAX_CALENDARS }),
        ));
    }
    let w = window(host, params)?;
    for c in &asked {
        host.get(c)?;
    }
    // whoever moves an appointment asks who is busy apart from it; only its organizer may, since the
    // difference tells who takes part
    let except = match &params["except"] {
        Value::Null => None,
        _ => Some(param(params, "except")?),
    };
    if let Some(id) = except {
        host.get(id)?;
        may_change(host, id)?;
    }
    let sys = host.as_carrier("busy")?;
    // which attendees are groups, and whose: someone of the calendars asked for may have answered for one
    let mut groups: HashMap<String, Option<String>> = HashMap::new();
    let mut people: Vec<Person> = asked.iter().cloned().map(Person::new).collect();
    let mut spans: HashMap<&str, Vec<Span>> = HashMap::new();
    for view in candidates(&*sys, &w, false)? {
        let Some(a) = attrs(&view, APPOINTMENT) else {
            continue;
        };
        if a.get("free") == Some(&json!(true)) || except.is_some_and(|x| view["id"] == x) {
            continue;
        }
        // one appointment that cannot be read must not hide everyone's busy times
        let Ok(at) = Times::read(a).map(|t| t.within(&w)) else {
            continue;
        };
        if at.is_empty() {
            continue;
        }
        let organizer = first(&view, "organizer").unwrap_or_default();
        let attendees = end(&*sys, &view, "attendees")?;
        let mut asks = attendees.iter().any(|c| asked.contains(c));
        for c in &attendees {
            if asks {
                break;
            }
            asks = match groups.get(c) {
                Some(g) => g.is_some(),
                None => {
                    let g = group_of(&sys.get(c)?);
                    let is = g.is_some();
                    groups.insert(c.clone(), g);
                    is
                }
            };
        }
        let replies = if asks {
            given(&*sys, &view, a, &attendees)?
        } else {
            HashMap::new()
        };
        for (c, person) in asked.iter().zip(&mut people) {
            let answer = replies.get(c);
            let reply = answer.map(|g| g.reply.as_str());
            let taken = if *c == organizer {
                true
            } else if attendees.contains(c) {
                reply != Some("declined")
            } else {
                // invited through a group: busy once the person says so, and as long as it belongs to it
                match answer.filter(|g| g.reply != "declined") {
                    Some(g) => {
                        if !groups.contains_key(&g.via) {
                            groups.insert(g.via.clone(), group_of(&sys.get(&g.via)?));
                        }
                        match &groups[&g.via] {
                            Some(owner) => person.belongs(&*sys, owner)?,
                            None => false,
                        }
                    }
                    None => false,
                }
            };
            if taken {
                spans.entry(c).or_default().extend(&at);
            }
        }
    }
    let out: Vec<Value> = asked
        .iter()
        .map(|c| {
            let busy: Vec<Value> = joined(spans.remove(c.as_str()).unwrap_or_default())
                .iter()
                .map(Span::json)
                .collect();
            json!({ "calendar": c, "busy": busy })
        })
        .collect();
    Ok(json!({ "calendars": out }))
}

/// The occurrences of a period in the caller's calendars (its own and those of its groups), or in
/// the calendars named, with the caller's rights.
pub fn agenda(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let w = window(host, params)?;
    let calendars = calendar::mine(host)?;
    let mine: Vec<String> = calendars
        .iter()
        .filter_map(|c| c["id"].as_str().map(String::from))
        .collect();
    let me = host.me();
    let own = calendars
        .into_iter()
        .find(|c| first(c, "owner").as_deref() == Some(&me))
        .and_then(|c| c["id"].as_str().map(String::from));
    let mut of = ids(params, "calendars")?;
    if of.is_empty() {
        of.clone_from(&mine);
    }
    let mut items = vec![];
    for view in candidates(host, &w, params["cancelled"] == json!(true))? {
        let Some(a) = attrs(&view, APPOINTMENT) else {
            continue;
        };
        let organizer = first(&view, "organizer").unwrap_or_default();
        let attendees = end(host, &view, "attendees")?;
        if !of.iter().any(|c| *c == organizer || attendees.contains(c)) {
            continue;
        }
        let Ok(times) = Times::read(a) else {
            continue;
        };
        let at = times.within(&w);
        if at.is_empty() {
            continue;
        }
        let organizes = Some(&organizer) == own.as_ref();
        let invited = !organizes && attendees.iter().any(|c| mine.contains(c));
        let reply = match &own {
            Some(o) if invited => answers(host, &view, a, &attendees)?.remove(o),
            _ => None,
        };
        for s in at {
            let mut item = json!({
                "id": view["id"], "title": a.get("title"), "location": a.get("location"), "status": a.get("status"),
                "series": times.rule.is_some(), "organizer": organizer, "organizes": organizes,
                "invited": invited, "reply": reply, "outstanding": invited && reply.is_none() && !is_frozen(&view), "occurrence": s.key(),
                "frozen": is_frozen(&view),
            });
            if let (Some(i), Value::Object(t)) = (item.as_object_mut(), s.json()) {
                i.extend(t);
            }
            items.push((s, item));
        }
    }
    let begin = |s: &Span| match s {
        Span::Timed { start, .. } => (
            start.with_timezone(&w.zone).date_naive(),
            1,
            start.timestamp(),
        ),
        Span::Days { first, .. } => (*first, 0, 0),
    };
    items.sort_by_key(|(s, _)| begin(s));
    Ok(json!({ "calendar": own, "items": items.into_iter().map(|(_, i)| i).collect::<Vec<_>>() }))
}

/// The guests of an appointment; a reply counts while it was given to the current revision.
fn guests_of(host: &dyn Host, view: &Value, a: &Map<String, Value>) -> Result<Vec<Value>, String> {
    let mut out = vec![];
    for id in end(host, view, "guests")? {
        let Ok(v) = host.get(&id) else { continue };
        if let Some(g) = attrs(&v, GUEST) {
            let reply = text(g, "reply").filter(|_| revision(g) == revision(a));
            out.push(json!({ "id": id, "name": text(g, "name"), "email": text(g, "email"), "reply": reply }));
        }
    }
    Ok(out)
}

/// One appointment with who is invited and the answers that count, with the caller's rights.
pub fn appointment(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = param(params, "id")?;
    let view = host.get(id)?;
    let a = attrs(&view, APPOINTMENT).ok_or_else(not_an_appointment)?;
    let invited = end(host, &view, "attendees")?;
    let mut replies = answers(host, &view, a, &invited)?;
    // a calendar the caller cannot read stays in the list without a name
    let row = |c: &String, reply: Option<String>| {
        let seen = host.get(c).ok();
        let of = seen.as_ref().and_then(|v| attrs(v, CALENDAR));
        json!({
            "calendar": c, "name": of.and_then(|x| text(x, "name")),
            "group": of.and_then(|x| x.get("group")) == Some(&json!(true)), "reply": reply,
        })
    };
    let attendees: Vec<Value> = invited
        .iter()
        .map(|c| {
            let reply = replies.remove(c);
            row(c, reply)
        })
        .collect();
    // what is left was answered through a group
    let mut through: Vec<(String, String)> = replies.into_iter().collect();
    through.sort_unstable();
    let through: Vec<Value> = through
        .iter()
        .map(|(c, r)| row(c, Some(r.clone())))
        .collect();
    let guests = guests_of(host, &view, a)?;
    let may_change = !is_frozen(&view) && host.may(id, "write")?;
    // the occurrences moved on their own that still stand: what is done to the series means them as well
    let mut moved = vec![];
    for x in end(host, &view, "changedOccurrences")? {
        let Ok(v) = host.get(&x) else { continue };
        let Some(m) = attrs(&v, APPOINTMENT) else {
            continue;
        };
        if text(m, "status") != Some("cancelled")
            && !is_frozen(&v)
            && first(&v, "organizer") == first(&view, "organizer")
        {
            moved.push(json!({
                "id": x, "title": text(m, "title"), "location": text(m, "location"),
                "attendees": end(host, &v, "attendees")?, "guests": if may_change { guests_of(host, &v, m)? } else { vec![] },
            }));
        }
    }
    // where whoever changes the appointment creates a further guest
    let room = match first(&view, "organizer") {
        Some(c) if may_change => first(&host.get(&c)?, "ownRoom"),
        _ => None,
    };
    let mut out = json!({
        "id": id, "title": text(a, "title"), "location": text(a, "location"), "status": a.get("status"), "moved": moved,
        "series": text(a, "recurrence").is_some(), "mayChange": may_change, "frozen": is_frozen(&view), "room": room,
        "attendees": attendees, "throughGroups": through, "guests": guests,
        "description": text(a, "description"), "free": a.get("free") == Some(&json!(true)), "concerns": a.get("concerns"),
    });
    for k in ["start", "end", "firstDay", "lastDay", "recurrence"] {
        if let Some(v) = text(a, k) {
            out[k] = json!(v);
        }
    }
    Ok(out)
}
