//! Freezing what is long over. A frozen appointment stays readable and can be copied, but nobody
//! changes, answers or deletes it any more; the kernel knows no way back.

use crate::time::stamp;
use crate::{APPOINTMENT, CONFIG, Host, attrs, end, error, first};
use chrono::Duration;
use serde_json::{Value, json};
use std::collections::HashMap;

/// Days after its end when an appointment is frozen, unless the configuration says otherwise.
const DAYS: i64 = 90;
/// What the configuration may say besides 0.
const ALLOWED: std::ops::RangeInclusive<i64> = 30..=36500;
/// Appointments, answers and guests per run; what is left waits for the next one. An order has ten
/// seconds, and one that took too long would take as long the next time.
pub const PORTION: usize = 500;

/// Appointments looked at per run. Some are passed over every time, such as the moved occurrences of a
/// series without an end.
const SEEN: usize = 2000;

pub fn is_frozen(view: &Value) -> bool {
    view["frozen"] == json!(true)
}

/// Refuses what would change a frozen appointment, with a hint on how to go on.
pub fn still_open(view: &Value) -> Result<(), String> {
    if !is_frozen(view) {
        return Ok(());
    }
    Err(error(
        "appointments.frozen",
        409,
        "the appointment is long over and can no longer be changed or deleted",
        "It stays as it was; copy it to make a new one.",
        json!({}),
    ))
}

/// Hook before a write of the configuration: freezing cannot be undone, so a slip must not freeze
/// what has just taken place.
pub fn guard_config(params: &Value) -> Result<Value, String> {
    let days = &params["op"]["types"][CONFIG]["freezeAfterDays"];
    if days.is_null()
        || days
            .as_i64()
            .is_some_and(|n| n == 0 || ALLOWED.contains(&n))
    {
        return Ok(json!({ "ok": true }));
    }
    Err(error(
        "appointments.bad_days",
        400,
        "this number of days cannot be used",
        "Pass 30 to 36500 days, or 0 to freeze nothing.",
        json!({ "min": ALLOWED.start(), "max": ALLOWED.end() }),
    ))
}

/// Schedule: freezes appointments whose last occurrence ended long ago, with rights that suffice for
/// nothing else. Whoever else starts it only does earlier what the next run would do.
pub fn past(host: &dyn Host) -> Result<Value, String> {
    let sys = host.as_carrier("freezer")?;
    let config = sys.query(CONFIG, &json!({ "limit": 1 }))?;
    let days = attrs(&config["items"][0], CONFIG)
        .and_then(|c| c.get("freezeAfterDays")?.as_i64())
        .unwrap_or(DAYS);
    if days == 0 {
        return Ok(json!({ "frozen": 0, "off": true }));
    }
    let before = sys.now() - Duration::days(days.clamp(*ALLOWED.start(), *ALLOWED.end()));
    // a day is over everywhere on earth half a day after it is in UTC
    let day = (before - Duration::hours(12)).date_naive();
    // what was entered late, or moved into the past by mistake, can be put right as long
    let wh = format!(
        "_frozen = false and _createdAt < '{at}' and (timeChangedAt.empty() or timeChangedAt < '{at}') and (seriesEnd < '{at}' or (recurrence.empty() and (end < '{at}' or lastDay < '{day}')))",
        at = stamp(before)
    );
    let mut ops: Vec<Value> = vec![];
    let mut weight = 0;
    let mut more = false;
    let mut series: HashMap<String, bool> = HashMap::new();
    // Ids are random. Each run starts somewhere else and goes round once, so that those passed over do
    // not keep it from the others.
    let from = somewhere();
    let mut round = false;
    let mut seen = 0;
    let mut after = json!(from);
    'pages: loop {
        let mut f = json!({ "where": wh, "limit": 500, "references": true });
        if !after.is_null() {
            f["after"] = after;
        }
        let page = sys.query(APPOINTMENT, &f)?;
        for v in page["items"].as_array().into_iter().flatten() {
            let id = v["id"].as_str().unwrap_or_default();
            if round && id > from.as_str() {
                break 'pages;
            }
            if seen == SEEN {
                more = true;
                break 'pages;
            }
            seen += 1;
            // An occurrence moved on its own waits for its series: a frozen one could no
            // longer be cancelled together with it.
            if let Some(s) = first(v, "changedFrom") {
                let done = match series.get(&s) {
                    Some(d) => *d,
                    None => {
                        let d = is_frozen(&sys.get(&s)?);
                        series.insert(s, d);
                        d
                    }
                };
                if !done {
                    continue;
                }
            }
            // The kernel has no savepoints: one appointment that is blocked, or that work of another
            // module holds open, would fail the whole run, and the next one as well.
            if !sys.may(id, "freeze")? {
                continue;
            }
            let parts = end(&*sys, v, "answers")?.len() + end(&*sys, v, "guests")?.len();
            if !ops.is_empty() && weight + 1 + parts > PORTION {
                more = true;
                break 'pages;
            }
            weight += 1 + parts;
            ops.push(json!({ "op": "freeze", "id": id }));
        }
        after = page["next"].clone();
        if after.is_null() {
            if round {
                break;
            }
            round = true;
        }
    }
    if !ops.is_empty() {
        sys.order(&json!(ops))?;
    }
    Ok(json!({ "frozen": ops.len(), "more": more }))
}

/// An id nobody has, anywhere among those there are.
fn somewhere() -> String {
    use std::hash::BuildHasher;
    let n = std::hash::RandomState::new().hash_one(0u8);
    format!("{:08x}-0000-4000-8000-000000000000", n >> 32)
}
