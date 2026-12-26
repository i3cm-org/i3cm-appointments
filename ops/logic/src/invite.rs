//! Appointments: inviting, changing single occurrences, answering, and the rules on the end state.

use crate::freeze::{is_frozen, still_open};
use crate::time::{Span, Times, normal_key, stamp, zone_named};
use crate::{
    ANSWER, APPOINTMENT, GUEST, Host, attrs, calendar, changed, created, end, error, first, ids,
    link, local, not_an_appointment, param, text, written_by_module,
};
use serde_json::{Map, Value, json};

/// The attributes that make up when an appointment takes place. Writing one of them asks everyone
/// to answer again.
const TIME: [&str; 6] = ["start", "end", "firstDay", "lastDay", "zone", "recurrence"];
const MAX_ATTENDEES: usize = 200;

pub fn revision(a: &Map<String, Value>) -> i64 {
    a.get("revision").and_then(Value::as_i64).unwrap_or(0)
}

fn limit(participants: usize) -> Result<(), String> {
    if participants <= MAX_ATTENDEES {
        return Ok(());
    }
    Err(error(
        "appointments.too_many_attendees",
        400,
        "too many attendees",
        "Invite a group: open a calendar for it.",
        json!({ "max": MAX_ATTENDEES }),
    ))
}

/// Operations for a new appointment in the caller's own calendar.
fn new_appointment(
    host: &dyn Host,
    values: Map<String, Value>,
    attendees: &[String],
    guests: &[(String, Option<String>)],
) -> Result<(String, Vec<Value>), String> {
    limit(attendees.len() + guests.len())?;
    let own = calendar::own(host)?;
    let own_id = own["id"].as_str().unwrap_or_default();
    let room = calendar::room(&own, "ownRoom")?;
    let a = local("appointment");
    let mut ops = vec![
        json!({ "op": "create", "ref": a, "room": room, "types": { APPOINTMENT: values } }),
        link("appointments:Appointment.organizer", &a, own_id),
    ];
    ops.extend(
        attendees
            .iter()
            .filter(|c| *c != own_id)
            .map(|c| link("appointments:Appointment.attendees", &a, c)),
    );
    for (name, email) in guests {
        let g = local("guest");
        let mut v = json!({ "name": name });
        if let Some(e) = email {
            v["email"] = json!(e);
        }
        ops.push(json!({ "op": "create", "ref": g, "room": room, "types": { GUEST: v } }));
        ops.push(link("appointments:Guest.visit", &g, &a));
    }
    Ok((a, ops))
}

pub fn schedule(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let mut v = Map::new();
    v.insert("title".into(), json!(param(params, "title")?));
    for k in [
        "description",
        "location",
        "start",
        "end",
        "firstDay",
        "lastDay",
        "zone",
        "recurrence",
        "free",
    ] {
        if !params[k].is_null() {
            v.insert(k.into(), params[k].clone());
        }
    }
    if v.contains_key("start") && !v.contains_key("zone") {
        let zone = host.zone()?;
        // a tenant may name an offset only; that is no zone a series could follow
        if zone_named(&zone).is_ok() {
            v.insert("zone".into(), json!(zone));
        }
    }
    let tentative = params["tentative"] == json!(true);
    v.insert(
        "status".into(),
        json!(if tentative { "tentative" } else { "confirmed" }),
    );
    let concerns = ids(params, "concerns")?;
    if !concerns.is_empty() {
        v.insert("concerns".into(), json!(concerns));
    }
    Times::read(&v)?;
    let mut guests = vec![];
    for g in params["guests"].as_array().into_iter().flatten() {
        guests.push((
            param(g, "name")?.to_string(),
            g["email"].as_str().map(String::from),
        ));
    }
    let (a, ops) = new_appointment(host, v, &ids(params, "attendees")?, &guests)?;
    let out = host.order(&Value::Array(ops))?;
    Ok(json!({ "id": created(&out, &a)? }))
}

/// The right to write the appointment itself. `write` alone asks for every type of the object, also
/// those other modules attached to it, such as a task.
pub const WRITE: &str = "write@appointments:Appointment";

pub fn may_change(host: &dyn Host, id: &str) -> Result<(), String> {
    if host.may(id, WRITE)? {
        return Ok(());
    }
    Err(error(
        "appointments.not_organizer",
        409,
        "only whoever invites changes the appointment",
        "Answer the invitation instead.",
        json!({}),
    ))
}

/// A series the caller may write, its times, and the occurrence at `key`.
fn occurrence(host: &dyn Host, params: &Value, key: &str) -> Result<(Value, Times, Span), String> {
    let id = param(params, "id")?;
    let view = host.get(id)?;
    let times = Times::of(&view)?;
    let key = param(params, key)?;
    let span = times.occurrence(key).ok_or_else(|| {
        error(
            "appointments.no_occurrence",
            409,
            "the series has no occurrence at this start",
            "Pass a start as agendaData lists it.",
            json!({ "start": key }),
        )
    })?;
    may_change(host, id)?;
    still_open(&view)?;
    Ok((view, times, span))
}

fn skip_op(view: &Value, times: &Times, span: &Span) -> Value {
    let mut skipped = times.skipped.clone();
    skipped.push(span.key());
    skipped.sort_unstable();
    json!({ "op": "update", "id": view["id"], "types": { APPOINTMENT: { "skipped": skipped } } })
}

pub fn skip(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let (view, times, span) = occurrence(host, params, "start")?;
    host.order(&json!([skip_op(&view, &times, &span)]))?;
    Ok(json!({ "id": view["id"], "skipped": span.key() }))
}

/// What a new appointment takes over from the series it comes out of, and what `params` say anew.
fn taken_over(old: &Map<String, Value>, params: &Value) -> Map<String, Value> {
    let mut v = Map::new();
    for k in [
        "title",
        "description",
        "location",
        "zone",
        "free",
        "status",
        "concerns",
    ] {
        if let Some(x) = old.get(k).filter(|x| !x.is_null()) {
            v.insert(k.into(), x.clone());
        }
    }
    for k in [
        "title",
        "description",
        "location",
        "start",
        "end",
        "firstDay",
        "lastDay",
    ] {
        if !params[k].is_null() {
            v.insert(k.into(), params[k].clone());
        }
    }
    v
}

/// The guests of an appointment, without their replies.
fn guests_of(host: &dyn Host, view: &Value) -> Result<Vec<(String, Option<String>)>, String> {
    let mut guests = vec![];
    for g in end(host, view, "guests")? {
        let g = host.get(&g)?;
        if let Some(a) = attrs(&g, GUEST) {
            guests.push((
                text(a, "name").unwrap_or_default().to_string(),
                text(a, "email").map(String::from),
            ));
        }
    }
    Ok(guests)
}

pub fn change(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let (view, times, span) = occurrence(host, params, "originalStart")?;
    let old = attrs(&view, APPOINTMENT).ok_or_else(not_an_appointment)?;
    let mut v = taken_over(old, params);
    v.insert("originalStart".into(), json!(span.key()));
    Times::read(&v)?;
    let guests = guests_of(host, &view)?;
    let (a, mut ops) = new_appointment(host, v, &end(host, &view, "attendees")?, &guests)?;
    ops.push(link(
        "appointments:Appointment.changedFrom",
        &a,
        view["id"].as_str().unwrap_or_default(),
    ));
    ops.push(skip_op(&view, &times, &span));
    let out = host.order(&Value::Array(ops))?;
    Ok(json!({ "id": created(&out, &a)?, "changedFrom": view["id"], "originalStart": span.key() }))
}

/// Gives a series another time of day from one of its occurrences on. What took place keeps its time
/// and its answers: the series ends before that occurrence, and a new one with the same people goes
/// on. From the first occurrence on, the series itself changes. Either way everyone answers anew.
/// Occurrences left out stay left out, and those moved on their own keep the time they were given.
pub fn retime(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let (view, times, from) = occurrence(host, params, "from")?;
    let id = view["id"].as_str().unwrap_or_default();
    let old = attrs(&view, APPOINTMENT).ok_or_else(not_an_appointment)?;
    let mut v = taken_over(old, params);
    let new = Times::read(&v)?.base;
    if new == from {
        return Err(error(
            "appointments.same_time",
            409,
            "the series takes place at this time already",
            "Pass another time. Title and place alone are written to the series itself.",
            json!({ "from": from.key() }),
        ));
    }
    let organizer = first(&view, "organizer");
    let mut apart: Vec<(String, String, Map<String, Value>)> = vec![];
    for x in end(host, &view, "changedOccurrences")? {
        let m = host.get(&x)?;
        let key = attrs(&m, APPOINTMENT).and_then(|a| text(a, "originalStart"));
        // one can be frozen before its series, by a redaction
        if let (Some(k), Some(own)) = (key, attrs(&m, APPOINTMENT))
            && k >= from.key().as_str()
            && !is_frozen(&m)
            && first(&m, "organizer") == organizer
        {
            // a new title or place reaches it, unless it had one of its own
            let mut set = Map::new();
            for t in ["title", "location"] {
                if !params[t].is_null() && text(own, t) == text(old, t) {
                    set.insert(t.into(), params[t].clone());
                }
            }
            apart.push((x, k.to_string(), set));
        }
    }
    let (next, rule, moved) = times.retimed(&from, new, &times.skipped).ok_or_else(|| {
        error(
            "appointments.other_day",
            409,
            "the new time lies on another day",
            "Pass a start on the day of the occurrence; a series over whole days has no time of day.",
            json!({ "from": from.key() }),
        )
    })?;
    v.insert("recurrence".into(), json!(rule));
    if from == times.base {
        let mut set = Map::new();
        for k in ["title", "description", "location", "start", "end"] {
            if !params[k].is_null() {
                set.insert(k.into(), params[k].clone());
            }
        }
        set.insert("recurrence".into(), json!(rule));
        if !times.skipped.is_empty() {
            set.insert("skipped".into(), json!(next.skipped));
        }
        let mut ops = vec![json!({ "op": "update", "id": id, "types": { APPOINTMENT: set } })];
        for (x, k, mut set) in apart {
            if let Some(k) = moved.get(&k) {
                set.insert("originalStart".into(), json!(k));
                ops.push(json!({ "op": "update", "id": x, "types": { APPOINTMENT: set } }));
            }
        }
        host.order(&Value::Array(ops))?;
        return Ok(json!({ "id": id, "recurrence": rule }));
    }
    let (_, until) = times.cut(&from.key()).ok_or_else(not_an_appointment)?;
    if !next.skipped.is_empty() {
        v.insert("skipped".into(), json!(next.skipped));
    }
    let guests = guests_of(host, &view)?;
    let (a, mut ops) = new_appointment(host, v, &end(host, &view, "attendees")?, &guests)?;
    for (x, k, mut set) in apart {
        if let Some(k) = moved.get(&k) {
            set.insert("originalStart".into(), json!(k));
            ops.push(json!({ "op": "update", "id": x, "types": { APPOINTMENT: set } }));
            ops.push(json!({ "op": "unlink", "id": x, "end": "changedFrom", "target": id }));
            ops.push(link("appointments:Appointment.changedFrom", &x, &a));
        }
    }
    let out = host.order(&Value::Array(ops))?;
    let ended = times.rule.as_ref().map(|r| r.text(Some(&until)));
    end_with(host, id, old, &ended.unwrap_or_default())?;
    Ok(json!({ "id": created(&out, &a)?, "endedSeries": id, "recurrence": rule }))
}

/// Writes the rule a series ends with, as the module's account: the time does not count as changed,
/// and the answers stay valid.
fn end_with(host: &dyn Host, id: &str, a: &Map<String, Value>, rule: &str) -> Result<(), String> {
    let mut ended = a.clone();
    ended.insert("recurrence".into(), json!(rule));
    // occurrences left out after the end have nothing left to leave out, but do no harm
    let over = Times::read(&ended)?.series_end().map(stamp);
    host.as_carrier("system")?.order(&json!([{ "op": "update", "id": id, "types": { APPOINTMENT: { "recurrence": rule, "seriesEnd": over, "timeChangedAt": stamp(host.now()) } } }]))?;
    Ok(())
}

/// Ends a series before `from`: a rule that ends there, and the occurrences from then on that were
/// moved on their own cancelled. The module's account writes the rule, so the time does not count
/// as changed and the answers stay valid.
pub fn end_series(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = param(params, "id")?;
    let view = host.get(id)?;
    let a = attrs(&view, APPOINTMENT).ok_or_else(not_an_appointment)?;
    let times = Times::read(a)?;
    may_change(host, id)?;
    still_open(&view)?;
    let Some(old) = &times.rule else {
        return Err(error(
            "appointments.no_series",
            409,
            "the appointment does not repeat",
            "Cancel it: set status to cancelled.",
            json!({}),
        ));
    };
    let from = param(params, "from")?;
    let (cut, until) = times.cut(from).ok_or_else(|| {
        error(
            "appointments.nothing_left",
            409,
            "the series cannot end there",
            "Pass a time or a day after its first occurrence, or cancel it: set status to cancelled.",
            json!({ "from": from }),
        )
    })?;
    // a series that ends earlier anyway keeps its end; COUNT may end it earlier as well
    let mut rule = old.text(Some(&until));
    let mut ended = a.clone();
    ended.insert("recurrence".into(), json!(rule));
    if let (Some(new), Some(over)) = (Times::read(&ended)?.series_end(), times.series_end())
        && over <= new
    {
        rule = text(a, "recurrence").unwrap_or_default().to_string();
    }
    let mut later = vec![];
    for x in end(host, &view, "changedOccurrences")? {
        let v = host.get(&x)?;
        let Some(m) = attrs(&v, APPOINTMENT) else {
            continue;
        };
        let after = text(m, "originalStart").is_some_and(|k| k >= cut.as_str());
        // one can be frozen before its series, by a redaction
        if after
            && !is_frozen(&v)
            && text(m, "status") != Some("cancelled")
            && first(&v, "organizer") == first(&view, "organizer")
        {
            later.push(json!({ "op": "update", "id": x, "types": { APPOINTMENT: { "status": "cancelled" } } }));
        }
    }
    if !later.is_empty() {
        host.order(&json!(later))?;
    }
    end_with(host, id, a, &rule)?;
    Ok(json!({ "id": id, "recurrence": rule, "cancelled": later.len() }))
}

/// Hook before a create or update: `revision`, `seriesEnd`, `timeChangedAt` and the answer of a guest belong to the module's
/// account; otherwise an old answer could be made valid again, or one invented.
pub fn guard_fields(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let types = &params["op"]["types"];
    // the kernel's form of an address lets line breaks through
    if types[GUEST]["email"]
        .as_str()
        .is_some_and(|m| m.chars().any(|c| c.is_control() || c.is_whitespace()))
    {
        return Err(error(
            "appointments.bad_email",
            400,
            "the address cannot be used",
            "Pass one plain mail address.",
            json!({}),
        ));
    }
    let writes = |t: &str, keys: &[&str]| {
        types[t]
            .as_object()
            .is_some_and(|w| keys.iter().any(|k| w.contains_key(*k)))
    };
    let reserved = writes(APPOINTMENT, &["revision", "seriesEnd", "timeChangedAt"])
        || writes(GUEST, &["reply", "repliedAt", "revision"]);
    if reserved && host.as_carrier("system")?.me() != host.me() {
        return Err(error(
            "appointments.field_reserved",
            409,
            "only the module writes this",
            "Leave out revision, seriesEnd, timeChangedAt, reply and repliedAt.",
            json!({}),
        ));
    }
    Ok(json!({ "ok": true }))
}

pub fn respond(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = param(params, "id")?;
    let reply = param(params, "reply")?;
    if !["accepted", "tentative", "declined"].contains(&reply) {
        return Err(error(
            "appointments.bad_reply",
            400,
            "unknown answer",
            "Answer accepted, tentative or declined.",
            json!({ "reply": reply }),
        ));
    }
    let view = host.get(id)?;
    let a = attrs(&view, APPOINTMENT).ok_or_else(not_an_appointment)?;
    still_open(&view)?;
    if text(a, "status") == Some("cancelled") {
        return Err(error(
            "appointments.cancelled",
            409,
            "the appointment is cancelled",
            "There is nothing to answer.",
            json!({}),
        ));
    }
    let own = calendar::own(host)?;
    let own_id = own["id"].as_str().unwrap_or_default();
    let via = calendar::invited(host, &view, own_id)?.ok_or_else(|| {
        error(
            "appointments.not_invited",
            409,
            "you are not invited",
            "Only attendees answer.",
            json!({}),
        )
    })?;
    let mut v = json!({ "reply": reply, "repliedAt": stamp(host.now()), "revision": revision(a), "via": via });
    v["comment"] = params["comment"].as_str().map_or(Value::Null, |c| json!(c));
    let sys = host.as_carrier("system")?;
    let seen = sys.get(id)?;
    for x in end(&*sys, &seen, "answers")? {
        if first(&sys.get(&x)?, "calendar").as_deref() == Some(own_id) {
            sys.order(&json!([{ "op": "update", "id": x, "types": { ANSWER: v } }]))?;
            return Ok(json!({ "id": id, "answer": x, "reply": reply }));
        }
    }
    let organizer = first(&seen, "organizer").ok_or_else(not_an_appointment)?;
    let room = calendar::room(&sys.get(&organizer)?, "ownRoom")?;
    let n = local("answer");
    if v["comment"].is_null() {
        v.as_object_mut().map(|m| m.remove("comment"));
    }
    let out = sys.order(&json!([
        { "op": "create", "ref": n, "room": room, "types": { ANSWER: v } },
        link("appointments:Answer.appointment", &n, id),
        link("appointments:Answer.calendar", &n, own_id),
    ]))?;
    Ok(json!({ "id": id, "answer": created(&out, &n)?, "reply": reply }))
}

/// Hook after a create or update: a time someone wrote counts `revision` (an update) and tells when
/// a series ends. What the module's account writes
/// does not, so the hook ends its own chain.
pub fn on_step(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let written = params["op"]["types"][APPOINTMENT].as_object();
    let id = params["id"].as_str().unwrap_or_default();
    if !written.is_some_and(|w| TIME.iter().any(|k| w.contains_key(*k))) {
        return Ok(json!({ "id": id, "changed": false }));
    }
    let sys = host.as_carrier("system")?;
    if sys.me() == host.me() {
        return Ok(json!({ "id": id, "changed": false }));
    }
    let view = sys.get(id)?;
    let a = attrs(&view, APPOINTMENT).ok_or_else(not_an_appointment)?;
    let new = params["op"]["op"] != "update";
    let n = if new { 0 } else { revision(a) + 1 };
    // a time that makes no sense is refused at the end of the order
    let over = Times::read(a).ok().and_then(|t| t.series_end()).map(stamp);
    if new && over.is_none() {
        return Ok(json!({ "id": id, "changed": false }));
    }
    let mut set = json!({ "revision": n, "seriesEnd": over });
    if !new {
        set["timeChangedAt"] = json!(stamp(host.now()));
    }
    sys.order(&json!([{ "op": "update", "id": id, "types": { APPOINTMENT: set } }]))?;
    Ok(json!({ "id": id, "changed": true, "revision": n }))
}

/// Transaction hook: the rules on the end state of every appointment of the order.
pub fn check(host: &dyn Host, params: &Value) -> Result<Value, String> {
    for e in changed(params).filter(|e| e["deleted"] != json!(true)) {
        let view = host.get(e["id"].as_str().unwrap_or_default())?;
        // the type may have been detached again
        let Some(a) = attrs(&view, APPOINTMENT) else {
            continue;
        };
        Times::read(a)?;
        let key = text(a, "originalStart");
        if key.is_some() != first(&view, "changedFrom").is_some()
            || key.is_some_and(|k| normal_key(k).as_deref() != Some(k))
        {
            return Err(error(
                "appointments.bad_original",
                409,
                "originalStart and changedFrom belong together",
                "Use appointments:changeOccurrence.",
                json!({}),
            ));
        }
        if key.is_some() && text(a, "recurrence").is_some() {
            return Err(error(
                "appointments.bad_original",
                409,
                "a moved occurrence is no series",
                "Clear recurrence.",
                json!({}),
            ));
        }
        let organizer = first(&view, "organizer").unwrap_or_default();
        if let Some(s) = first(&view, "changedFrom") {
            // whoever is invited reads the series and could link to it
            let series = host.get(&s)?;
            let left_out = attrs(&series, APPOINTMENT)
                .and_then(|x| x.get("skipped")?.as_array())
                .is_some_and(|x| x.iter().any(|x| x.as_str() == key));
            if first(&series, "organizer").as_deref() != Some(&organizer) || !left_out {
                return Err(error(
                    "appointments.bad_original",
                    409,
                    "the appointment does not belong to this series",
                    "Use appointments:changeOccurrence.",
                    json!({}),
                ));
            }
        }
        let room = calendar::room(&host.get(&organizer)?, "ownRoom")?;
        let lies = view["placements"].as_array().is_some_and(|p| {
            p.iter()
                .any(|p| p["origin"] == "own" && p["room"] == room.as_str())
        });
        if !lies {
            return Err(error(
                "appointments.not_organizer",
                409,
                "the appointment does not lie in the calendar of its organizer",
                "Invite from your own calendar, e.g. with appointments:schedule.",
                json!({}),
            ));
        }
        let attendees = end(host, &view, "attendees")?;
        limit(attendees.len() + end(host, &view, "guests")?.len())?;
        if attendees.contains(&organizer) {
            return Err(error(
                "appointments.organizer_invited",
                409,
                "whoever invites takes part already",
                "Leave the organizer out of attendees.",
                json!({}),
            ));
        }
    }
    Ok(json!({ "ok": true }))
}

/// Transaction hook: only the module writes answers, so nobody answers for someone else. Deleting
/// an appointment takes its answers along without this hook.
pub fn check_answers(host: &dyn Host, params: &Value) -> Result<Value, String> {
    for e in changed(params) {
        if !written_by_module(host, e) {
            return Err(error(
                "appointments.answer_reserved",
                409,
                "only the module writes answers",
                "Use appointments:respond.",
                json!({}),
            ));
        }
    }
    Ok(json!({ "ok": true }))
}

pub fn guard_delete(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let view = host.get(params["id"].as_str().unwrap_or_default())?;
    // the kernel would delete a frozen object; what is over stays
    still_open(&view)?;
    let open = attrs(&view, APPOINTMENT).is_some_and(|a| text(a, "status") != Some("cancelled"));
    if open && (first(&view, "attendees").is_some() || first(&view, "guests").is_some()) {
        return Err(error(
            "appointments.cancel_first",
            409,
            "others are invited",
            "Set status to cancelled, so that they see it; delete afterwards.",
            json!({}),
        ));
    }
    Ok(json!({ "ok": true }))
}
