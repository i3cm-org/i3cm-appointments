//! Freezing what is long over. A frozen appointment stays readable and can be copied, but nobody
//! changes, answers or deletes it any more; the kernel knows no way back.

use crate::time::stamp;
use crate::{APPOINTMENT, CONFIG, Host, all, attrs, error};
use chrono::Duration;
use serde_json::{Value, json};
use std::collections::HashSet;

/// Days after its end when an appointment is frozen, unless the configuration says otherwise.
const DAYS: i64 = 90;
/// Longer than any calendar reaches back.
const MAX_DAYS: i64 = 36500;
/// Appointments per run; what is left waits for the next one.
pub const PORTION: usize = 100;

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
        "the appointment is long over and can no longer be changed",
        "Copy it to make a new one.",
        json!({}),
    ))
}

/// Schedule, as the module's account: freezes appointments whose last occurrence ended long ago.
pub fn past(host: &dyn Host) -> Result<Value, String> {
    let sys = host.as_carrier("system")?;
    if sys.me() != host.me() {
        return Err(error(
            "appointments.schedule_only",
            409,
            "only the module's schedule freezes appointments",
            "Nothing to do: it runs by itself.",
            json!({}),
        ));
    }
    let config = sys.query(CONFIG, &json!({ "limit": 1 }))?;
    let days = attrs(&config["items"][0], CONFIG)
        .and_then(|c| c.get("freezeAfterDays")?.as_i64())
        .unwrap_or(DAYS);
    if days <= 0 {
        return Ok(json!({ "frozen": 0, "off": true }));
    }
    let before = sys.now() - Duration::days(days.min(MAX_DAYS));
    // a day is over everywhere on earth half a day after it is in UTC
    let day = (before - Duration::hours(12)).date_naive();
    // The kernel has no savepoints: one appointment that work of another module holds open would
    // fail the whole run, so these are left out beforehand.
    let held: HashSet<String> = all(&*sys, APPOINTMENT, "@appointments:heldOpen", usize::MAX)?
        .iter()
        .filter_map(|v| v["id"].as_str().map(String::from))
        .collect();
    let wh = format!(
        "_frozen = false and (seriesEnd < '{at}' or (recurrence.empty() and (end < '{at}' or lastDay < '{day}')))",
        at = stamp(before)
    );
    let mut ops: Vec<Value> = vec![];
    let mut after = Value::Null;
    loop {
        let mut f = json!({ "where": wh, "limit": 500 });
        if !after.is_null() {
            f["after"] = after;
        }
        let page = sys.query(APPOINTMENT, &f)?;
        let ids = page["items"].as_array().into_iter().flatten();
        ops.extend(
            ids.filter_map(|v| v["id"].as_str())
                .filter(|id| !held.contains(*id))
                .map(|id| json!({ "op": "freeze", "id": id })),
        );
        after = page["next"].clone();
        if ops.len() >= PORTION || after.is_null() {
            break;
        }
    }
    let more = ops.len() > PORTION || !after.is_null();
    ops.truncate(PORTION);
    if !ops.is_empty() {
        sys.order(&json!(ops))?;
    }
    Ok(json!({ "frozen": ops.len(), "more": more }))
}
