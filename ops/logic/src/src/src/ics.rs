//! An appointment as an iCalendar file (RFC 5545), for calendar programs and later for mail.
//!
//! Times of a series are written in their zone by its IANA name, without a `VTIMEZONE`: the common
//! calendar programs know these names. Single appointments are written in UTC.

use crate::invite::revision;
use crate::time::{Span, Times, time, zone_named};
use crate::{
    APPOINTMENT, CALENDAR, GUEST, Host, attrs, end, first, not_an_appointment, param, text,
};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace(';', "\\;")
        .replace(',', "\\,")
        .replace("\r\n", "\\n")
        .replace(['\n', '\r'], "\\n")
}

/// A parameter value in quotes; the format has no way to write a quote or a control character.
fn quoted(s: &str) -> String {
    format!(
        "\"{}\"",
        s.replace('"', "'").replace(|c: char| c.is_control(), " ")
    )
}

/// A content line cut into lines of at most 75 octets, never inside a character.
fn fold(line: &str) -> String {
    let mut out = String::new();
    let mut used = 0;
    for c in line.chars() {
        if used + c.len_utf8() > 75 {
            out.push_str("\r\n ");
            used = 1;
        }
        out.push(c);
        used += c.len_utf8();
    }
    out + "\r\n"
}

fn utc(t: DateTime<Utc>) -> String {
    t.format("%Y%m%dT%H%M%SZ").to_string()
}

pub fn file(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = param(params, "id")?;
    let view = host.get(id)?;
    let a = attrs(&view, APPOINTMENT).ok_or_else(not_an_appointment)?;
    let times = Times::read(a)?;
    let series = first(&view, "changedFrom");
    // the zone matters only where the time of day must follow it
    let series_zone = times.zone.filter(|_| times.rule.is_some());
    let at = |t: DateTime<Utc>| match series_zone {
        Some(z) => format!(
            ";TZID={}:{}",
            z.name(),
            t.with_timezone(&z).format("%Y%m%dT%H%M%S")
        ),
        None => format!(":{}", utc(t)),
    };
    // a start in the form of `skipped`, as a value of a date property
    let key = |k: &str| match time(Some(&json!(k))) {
        Some(t) => at(t),
        None => format!(";VALUE=DATE:{}", k.replace('-', "")),
    };
    let mut l = vec![
        "BEGIN:VCALENDAR".to_string(),
        "VERSION:2.0".into(),
        "PRODID:-//i3cm//appointments//EN".into(),
        "BEGIN:VEVENT".into(),
    ];
    l.push(format!("UID:{}@i3cm", series.as_deref().unwrap_or(id)));
    l.push(format!("DTSTAMP:{}", utc(host.now())));
    match times.base {
        Span::Timed { start, end } => {
            l.push(format!("DTSTART{}", at(start)));
            l.push(format!("DTEND{}", at(end)));
        }
        Span::Days { first, last } => {
            l.push(format!("DTSTART;VALUE=DATE:{}", first.format("%Y%m%d")));
            // the format names the day after the last one
            l.push(format!(
                "DTEND;VALUE=DATE:{}",
                last.succ_opt().unwrap_or(last).format("%Y%m%d")
            ));
        }
    }
    if let Some(s) = &series {
        // named in the zone of the series when the caller reads it
        let k = text(a, "originalStart").unwrap_or_default();
        let zone = host
            .get(s)
            .ok()
            .and_then(|v| text(attrs(&v, APPOINTMENT)?, "zone").and_then(|z| zone_named(z).ok()));
        l.push(match (time(Some(&json!(k))), zone) {
            (Some(t), Some(z)) => format!(
                "RECURRENCE-ID;TZID={}:{}",
                z.name(),
                t.with_timezone(&z).format("%Y%m%dT%H%M%S")
            ),
            _ => format!("RECURRENCE-ID{}", key(k)),
        });
    }
    if let Some(r) = &times.rule {
        l.push(format!("RRULE:{}", r.text(times.until_text().as_deref())));
        l.extend(times.skipped.iter().map(|k| format!("EXDATE{}", key(k))));
    }
    l.push(format!("SEQUENCE:{}", revision(a)));
    l.push(format!(
        "STATUS:{}",
        text(a, "status").unwrap_or("confirmed").to_uppercase()
    ));
    l.push(format!(
        "TRANSP:{}",
        if a.get("free") == Some(&json!(true)) {
            "TRANSPARENT"
        } else {
            "OPAQUE"
        }
    ));
    for (name, k) in [
        ("SUMMARY", "title"),
        ("LOCATION", "location"),
        ("DESCRIPTION", "description"),
    ] {
        if let Some(v) = text(a, k) {
            l.push(format!("{name}:{}", escape(v)));
        }
    }
    let mut people = vec![];
    if let Some(o) = first(&view, "organizer") {
        people.push(("ORGANIZER", o));
    }
    people.extend(
        end(host, &view, "attendees")?
            .into_iter()
            .map(|c| ("ATTENDEE", c)),
    );
    for (role, c) in people {
        // a calendar the caller cannot read stays unnamed
        let name = host
            .get(&c)
            .ok()
            .and_then(|v| text(attrs(&v, CALENDAR)?, "name").map(String::from));
        let cn = name
            .map(|n| format!(";CN={}", quoted(&n)))
            .unwrap_or_default();
        l.push(format!("{role}{cn}:urn:uuid:{c}"));
    }
    for g in end(host, &view, "guests")? {
        let g = host.get(&g)?;
        let Some(g) = attrs(&g, GUEST) else { continue };
        if let Some(mail) = text(g, "email") {
            l.push(format!(
                "ATTENDEE;CN={}:mailto:{mail}",
                quoted(text(g, "name").unwrap_or_default()),
                mail = mail.replace(|c: char| c.is_control(), "")
            ));
        }
    }
    l.push("END:VEVENT".into());
    l.push("END:VCALENDAR".into());
    Ok(
        json!({ "mediaType": "text/calendar; charset=utf-8", "text": l.iter().map(|x| fold(x)).collect::<String>() }),
    )
}
