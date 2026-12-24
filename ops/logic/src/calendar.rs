//! Calendars: opening them with their rooms and assignments, and sharing them.

use crate::{CALENDAR, Host, all, all_ends, attrs, changed, created, end, error, first, link, local, param, text, written_by_module};
use serde_json::{Value, json};

const ORGANIZER: &str = "appointments:organizer";
const INVITEE: &str = "appointments:invitee";
const READER: &str = "appointments:reader";
const ASSIGNMENT: &str = "base:Assignment";

/// The calendars of the caller and of its groups, as the caller reads them.
pub fn mine(host: &dyn Host) -> Result<Vec<Value>, String> {
    all(host, CALENDAR, "owner = %me", 1000)
}

/// The caller's own calendar.
pub fn own(host: &dyn Host) -> Result<Value, String> {
    let me = host.me();
    mine(host)?.into_iter().find(|c| first(c, "owner").as_deref() == Some(&me)).ok_or_else(|| {
        error(
            "appointments.no_calendar",
            409,
            "you have no calendar yet",
            "Open one with appointments:openCalendar.",
            json!({}),
        )
    })
}

pub fn room(calendar: &Value, end: &str) -> Result<String, String> {
    first(calendar, end).ok_or_else(|| {
        error("appointments.calendar_incomplete", 409, "the calendar lacks a room", "Open the calendar again.", json!({ "calendar": calendar["id"], "end": end }))
    })
}

/// The name of an account or group.
fn name_of(view: &Value) -> Option<String> {
    if let Some(g) = attrs(view, "base:Group") {
        return text(g, "name").map(String::from);
    }
    if let Some(p) = attrs(view, "base:Person") {
        let name = [text(p, "firstName"), text(p, "lastName")].into_iter().flatten().collect::<Vec<_>>().join(" ");
        if !name.is_empty() {
            return Some(name);
        }
    }
    text(attrs(view, "base:Account")?, "login").map(String::from)
}

fn assign(sys: &dyn Host, profile: &str, room: &str, holder: &str) -> Result<(), String> {
    for a in all_ends(sys, holder, "assignments")? {
        let v = sys.get(&a)?;
        if v["room"] == room && attrs(&v, ASSIGNMENT).and_then(|x| text(x, "profile")) == Some(profile) {
            return Ok(());
        }
    }
    let a = local("assignment");
    // the kernel takes an assignment only alone in its order
    sys.order(&json!([
        { "op": "create", "ref": a, "room": room, "types": { ASSIGNMENT: { "profile": profile } } },
        link("base:Assignment.holder", &a, holder),
    ]))?;
    Ok(())
}

/// Makes what the calendar of `owner` still lacks: the calendar, its rooms, the assignments.
fn ensure(sys: &dyn Host, owner: &str, name: Option<&str>) -> Result<Value, String> {
    let view = sys.get(owner)?;
    let found = all_ends(sys, owner, "calendar")?.into_iter().next();
    let fresh = found.is_none();
    let rooms = sys.rooms()?;
    let module_room = |path: &str| rooms[path].as_str().map(String::from).ok_or("a room of the module is missing");
    let id = match found {
        Some(id) => id,
        None => {
            let name = name.map(String::from).or_else(|| name_of(&view)).ok_or_else(|| {
                error("appointments.no_name", 400, "the owner has no name", "Pass name.", json!({}))
            })?;
            let c = local("calendar");
            let out = sys.order(&json!([
                { "op": "create", "ref": c, "room": module_room("appointments/directory")?, "types": { CALENDAR: { "name": name } } },
                link("appointments:Calendar.owner", &c, owner),
            ]))?;
            created(&out, &c)?
        }
    };
    let group = attrs(&view, "base:Group").is_some();
    for (end, profile) in [("ownRoom", ORGANIZER), ("invitedRoom", INVITEE)] {
        // a group is invited; it does not invite
        if group && end == "ownRoom" {
            continue;
        }
        let room = match first(&sys.get(&id)?, end) {
            Some(r) => r,
            None => {
                let parent = module_room("appointments/calendars")?;
                let r = local("room");
                let out = sys.order(&json!([
                    { "op": "create", "ref": r, "room": parent, "types": { "base:Room": { "name": format!("{id} {end}") } } },
                    link("base:Room.parent", &r, &parent),
                    link(&format!("appointments:Calendar.{end}"), &id, &r),
                ]))?;
                created(&out, &r)?
            }
        };
        assign(sys, profile, &room, owner)?;
    }
    Ok(json!({ "calendar": id, "created": fresh }))
}

pub fn open(host: &dyn Host, params: &Value) -> Result<Value, String> {
    ensure(&*host.as_carrier("system")?, &host.me(), params["name"].as_str())
}

pub fn open_for(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let owner = param(params, "owner")?;
    let rooms = host.rooms()?;
    let directory = rooms["appointments/directory"].as_str().unwrap_or_default();
    if !host.may(directory, "create@appointments:Calendar")? {
        return Err(error("appointments.not_admin", 409, "only the administration opens calendars for others", "Ask someone with the profile appointments:admin.", json!({})));
    }
    host.get(owner)?;
    ensure(&*host.as_carrier("system")?, owner, params["name"].as_str())
}

pub fn share(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let calendar = own(host)?;
    let with = other_owner(host, params)?;
    let sys = host.as_carrier("system")?;
    assign(&*sys, READER, &room(&calendar, "ownRoom")?, &with)?;
    Ok(json!({ "calendar": calendar["id"], "shared": true }))
}

/// The owner of the calendar at `with`: calendars are what a member sees, accounts are not.
fn other_owner(host: &dyn Host, params: &Value) -> Result<String, String> {
    let with = param(params, "with")?;
    let id = first(&host.get(with)?, "owner");
    // the directory does not show the owner to everyone; the module's account reads it
    let id = match id {
        Some(o) => Some(o),
        None => first(&host.as_carrier("system")?.get(with)?, "owner"),
    };
    id.filter(|o| *o != host.me()).ok_or_else(|| {
        error("appointments.bad_share", 400, "the calendar cannot be shared with this one", "Pass the calendar of another person or a group.", json!({ "with": with }))
    })
}

pub fn unshare(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let calendar = own(host)?;
    let with = other_owner(host, params)?;
    let sys = host.as_carrier("system")?;
    let shared = room(&calendar, "ownRoom")?;
    let mut ended = 0;
    for a in all_ends(&*sys, &with, "assignments")? {
        let v = sys.get(&a)?;
        if v["room"] == shared.as_str() && attrs(&v, ASSIGNMENT).and_then(|x| text(x, "profile")) == Some(READER) {
            sys.order(&json!([{ "op": "delete", "id": a }]))?;
            ended += 1;
        }
    }
    Ok(json!({ "calendar": calendar["id"], "ended": ended }))
}

/// Transaction hook: only the module writes calendars.
pub fn check(host: &dyn Host, params: &Value) -> Result<Value, String> {
    for e in changed(params) {
        if !written_by_module(host, e) {
            return Err(error("appointments.calendar_reserved", 409, "only the module writes calendars", "Use appointments:openCalendar or appointments:openCalendarFor.", json!({})));
        }
    }
    Ok(json!({ "ok": true }))
}

/// The attendee calendars of an appointment the caller answers for: its own and those of its groups.
pub fn invited(host: &dyn Host, appointment: &Value) -> Result<bool, String> {
    let attendees = end(host, appointment, "attendees")?;
    Ok(mine(host)?.iter().any(|c| c["id"].as_str().is_some_and(|c| attendees.iter().any(|a| a == c))))
}
