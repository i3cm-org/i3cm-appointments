//! The operations and hooks of the appointments module, free of host bindings: `Host` stands for the
//! kernel's connection, so the tests run them against a small kernel in memory.

mod calendar;
mod freeze;
mod ics;
mod invite;
mod remind;
mod rule;
mod time;
mod view;

#[cfg(test)]
mod tests;

use chrono::{DateTime, Utc};
use serde_json::{Map, Value, json};
use std::sync::atomic::{AtomicU64, Ordering};

pub const CALENDAR: &str = "appointments:Calendar";
pub const APPOINTMENT: &str = "appointments:Appointment";
pub const ANSWER: &str = "appointments:Answer";
pub const GUEST: &str = "appointments:Guest";
pub const CONFIG: &str = "appointments:Config";
pub const REMINDER: &str = "appointments:Reminder";

/// What the operations need from the kernel. Every call is checked against the rights of the
/// handle's identity.
pub trait Host {
    fn get(&self, id: &str) -> Result<Value, String>;
    /// `{"where", "after"?, "limit"?, "references"?}`; answers `{"items": [...], "next"}`.
    fn query(&self, t: &str, filter: &Value) -> Result<Value, String>;
    fn ends(&self, id: &str, end: &str, offset: u32, limit: u32) -> Result<Vec<String>, String>;
    /// Applies operations in the open order; answers `{local name: id}`.
    fn order(&self, ops: &Value) -> Result<Value, String>;
    fn may(&self, id: &str, art: &str) -> Result<bool, String>;
    /// Calls an operation of another module in the open order. One that fails fails the whole order.
    fn foreign(&self, op: &str, params: &Value) -> Result<Value, String>;
    fn me(&self) -> String;
    fn now(&self) -> DateTime<Utc>;
    /// The time zone of the tenant.
    fn zone(&self) -> Result<String, String>;
    /// The rooms of this module as `{path: id}`.
    fn rooms(&self) -> Result<Value, String>;
    fn as_carrier(&self, name: &str) -> Result<Box<dyn Host + '_>, String>;
}

/// Runs one operation or hook.
pub fn run(host: &dyn Host, op: &str, params: &Value) -> Result<Value, String> {
    match op {
        "openCalendar" => calendar::open(host),
        "openCalendarFor" => calendar::open_for(host, params),
        "shareCalendar" => calendar::share(host, params),
        "unshareCalendar" => calendar::unshare(host, params),
        "checkCalendars" => calendar::check(host, params),
        "schedule" => invite::schedule(host, params),
        "skipOccurrence" => invite::skip(host, params),
        "changeOccurrence" => invite::change(host, params),
        "retimeSeries" => invite::retime(host, params),
        "endSeries" => invite::end_series(host, params),
        "guardFields" => invite::guard_fields(host, params),
        "respond" => invite::respond(host, params),
        "onAppointmentStep" => invite::on_step(host, params),
        "checkAppointments" => invite::check(host, params),
        "checkAnswers" => invite::check_answers(host, params),
        "freezePast" => freeze::past(host),
        "setReminder" => remind::set(host, params),
        "remindDue" => remind::due(host),
        "guardConfig" => freeze::guard_config(params),
        "guardDelete" => invite::guard_delete(host, params),
        "busyData" => view::busy(host, params),
        "agendaData" => view::agenda(host, params),
        "appointmentData" => view::appointment(host, params),
        "settingsData" => calendar::settings(host),
        "calendarFileData" => ics::file(host, params),
        other => Err(error(
            "appointments.unknown_operation",
            404,
            "no such operation",
            "See docs/developer/operations.md.",
            json!({ "op": other }),
        )),
    }
}

/// A module error as the kernel expects it.
pub(crate) fn error(id: &str, status: u16, description: &str, hint: &str, params: Value) -> String {
    json!({ "error_id": id, "status": status, "description": description, "hint": hint, "params": params }).to_string()
}

/// Lets only the schedules of the module go on: they run as its first account.
pub(crate) fn schedule_only(host: &dyn Host) -> Result<(), String> {
    if host.as_carrier("system")?.me() == host.me() {
        return Ok(());
    }
    Err(error(
        "appointments.module_only",
        409,
        "only the schedule of the module runs this",
        "It runs by itself.",
        json!({}),
    ))
}

pub(crate) fn not_an_appointment() -> String {
    error(
        "appointments.not_an_appointment",
        404,
        "the object is not an appointment",
        "Pass the id of an appointment you can read.",
        json!({}),
    )
}

pub(crate) fn attrs<'a>(view: &'a Value, t: &str) -> Option<&'a Map<String, Value>> {
    view["parts"].as_array()?.iter().find(|p| p["type"] == t)?["attributes"].as_object()
}

pub(crate) fn text<'a>(a: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    // a formatted text comes as {"format", "content"}
    let v = a.get(key)?;
    v.as_str()
        .or_else(|| v["content"].as_str())
        .filter(|s| !s.trim().is_empty())
}

pub(crate) fn param<'a>(params: &'a Value, key: &str) -> Result<&'a str, String> {
    params[key]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            error(
                "appointments.missing_param",
                400,
                "a parameter is missing",
                "See docs/developer/operations.md.",
                json!({ "param": key }),
            )
        })
}

/// The ids at a parameter that is a list of ids, or absent; each once.
pub(crate) fn ids(params: &Value, key: &str) -> Result<Vec<String>, String> {
    let bad = || {
        error(
            "appointments.bad_param",
            400,
            "the parameter is not a list of ids",
            "Pass a JSON array of ids.",
            json!({ "param": key }),
        )
    };
    let mut out: Vec<String> = vec![];
    match &params[key] {
        Value::Null => {}
        Value::Array(a) => {
            for v in a {
                let id = v.as_str().ok_or_else(bad)?;
                if !out.iter().any(|x| x == id) {
                    out.push(id.to_string());
                }
            }
        }
        _ => return Err(bad()),
    }
    Ok(out)
}

pub(crate) fn all_ends(host: &dyn Host, id: &str, end: &str) -> Result<Vec<String>, String> {
    let mut out = vec![];
    let mut offset = 0;
    // the offset counts entries the account may not read as well, so a short page is not the end
    loop {
        let page = host.ends(id, end, offset, 500)?;
        if page.is_empty() {
            return Ok(out);
        }
        out.extend(page);
        offset += 500;
    }
}

/// The ids at one end of a viewed object, complete even when the view cut them off.
pub(crate) fn end(host: &dyn Host, view: &Value, name: &str) -> Result<Vec<String>, String> {
    let cut = view["referencesTruncated"]
        .as_array()
        .is_some_and(|a| a.iter().any(|e| e == name));
    if cut {
        return all_ends(host, view["id"].as_str().unwrap_or_default(), name);
    }
    Ok(view["references"][name]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().map(String::from))
        .collect())
}

pub(crate) fn first(view: &Value, name: &str) -> Option<String> {
    view["references"][name][0].as_str().map(String::from)
}

/// Every object of a type a filter matches, with references, at most `max`.
pub(crate) fn all(host: &dyn Host, t: &str, wh: &str, max: usize) -> Result<Vec<Value>, String> {
    let mut out: Vec<Value> = vec![];
    let mut after = Value::Null;
    loop {
        let mut f = json!({ "where": wh, "limit": 500, "references": true });
        if !after.is_null() {
            f["after"] = after;
        }
        let page = host.query(t, &f)?;
        out.extend(page["items"].as_array().cloned().unwrap_or_default());
        if out.len() > max {
            return Err(error(
                "appointments.too_many",
                409,
                "too many appointments to compute",
                "Ask for a shorter period; series without an end count in every period.",
                json!({ "max": max }),
            ));
        }
        after = page["next"].clone();
        if after.is_null() {
            return Ok(out);
        }
    }
}

/// A local name for an object of an order, unique also over the calls of one kernel order.
pub(crate) fn local(kind: &str) -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    use std::hash::BuildHasher;
    let nonce = std::hash::RandomState::new().hash_one(0u8);
    format!(
        "appointments:{kind}:{nonce:016x}:{}",
        COUNT.fetch_add(1, Ordering::Relaxed)
    )
}

pub(crate) fn created(out: &Value, name: &str) -> Result<String, String> {
    out[name]
        .as_str()
        .map(String::from)
        .ok_or_else(|| "the order returned no id".to_string())
}

pub(crate) fn link(reference: &str, from: &str, to: &str) -> Value {
    json!({ "op": "link", "reference": reference, "from": from, "to": to })
}

/// Whether every write of an entry of a transaction hook came from the handle's own account.
pub(crate) fn written_by_module(host: &dyn Host, entry: &Value) -> bool {
    let me = host.me();
    match &entry["by"] {
        Value::String(s) => *s == me,
        Value::Array(a) => !a.is_empty() && a.iter().all(|x| x == me.as_str()),
        _ => false,
    }
}

pub(crate) fn changed(params: &Value) -> impl Iterator<Item = &Value> {
    params["changed"].as_array().into_iter().flatten()
}
