//! Calendars: opening them with their rooms and assignments, and sharing them.

use crate::{
    CALENDAR, Host, all, all_ends, attrs, changed, created, end, error, first, link, local, param,
    remind, text, written_by_module,
};
use serde_json::{Value, json};
use std::collections::HashSet;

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
    mine(host)?
        .into_iter()
        .find(|c| first(c, "owner").as_deref() == Some(&me))
        .ok_or_else(|| {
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
        error(
            "appointments.calendar_incomplete",
            409,
            "the calendar lacks a room",
            "Open the calendar again.",
            json!({ "calendar": calendar["id"], "end": end }),
        )
    })
}

/// The name of an account or group.
fn name_of(view: &Value) -> Option<String> {
    if let Some(g) = attrs(view, "base:Group") {
        return text(g, "name").map(String::from);
    }
    if let Some(p) = attrs(view, "base:Person") {
        let name = [text(p, "firstName"), text(p, "lastName")]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        if !name.is_empty() {
            return Some(name);
        }
    }
    text(attrs(view, "base:Account")?, "login").map(String::from)
}

fn lies_at(view: &Value, room: &str) -> bool {
    view["rooms"]
        .as_array()
        .is_some_and(|r| r.iter().any(|r| r == room))
}

/// The assignments of a profile of this module at a room to a holder. Asked for by profile: the
/// holder's own list also names assignments of other modules, which this account cannot read.
fn assigned(
    sys: &dyn Host,
    profile: &str,
    room: &str,
    holder: &str,
) -> Result<Vec<String>, String> {
    let wh = format!("profile = '{profile}'");
    let found = all(sys, ASSIGNMENT, &wh, usize::MAX)?;
    Ok(found
        .iter()
        .filter(|a| lies_at(a, room) && first(a, "holder").as_deref() == Some(holder))
        .filter_map(|a| a["id"].as_str().map(String::from))
        .collect())
}

fn assign(sys: &dyn Host, profile: &str, room: &str, holder: &str) -> Result<(), String> {
    if !assigned(sys, profile, room, holder)?.is_empty() {
        return Ok(());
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
    // by the types the object names: its part shows only to whoever may read exactly that type
    let group = view["types"]
        .as_array()
        .is_some_and(|t| t.iter().any(|t| t["type"] == "base:Group"));
    let found = all_ends(sys, owner, "calendar")?.into_iter().next();
    let fresh = found.is_none();
    let rooms = sys.rooms()?;
    let module_room = |path: &str| {
        rooms[path]
            .as_str()
            .map(String::from)
            .ok_or("a room of the module is missing")
    };
    let id = match found {
        Some(id) => id,
        None => {
            let name = name
                .map(String::from)
                .or_else(|| name_of(&view))
                .ok_or_else(|| {
                    error(
                        "appointments.no_name",
                        400,
                        "the owner has no name",
                        "Pass name.",
                        json!({}),
                    )
                })?;
            let c = local("calendar");
            let out = sys.order(&json!([
                { "op": "create", "ref": c, "room": module_room("appointments/directory")?, "types": { CALENDAR: { "name": name, "group": group } } },
                link("appointments:Calendar.owner", &c, owner),
            ]))?;
            created(&out, &c)?
        }
    };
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

/// The name comes from the person: a name chosen freely could pass for someone else's calendar.
pub fn open(host: &dyn Host) -> Result<Value, String> {
    ensure(&*host.as_carrier("system")?, &host.me(), None)
}

fn opens_for_others(host: &dyn Host) -> Result<bool, String> {
    let rooms = host.rooms()?;
    let directory = rooms["appointments/directory"].as_str().unwrap_or_default();
    host.may(directory, "create@appointments:Calendar")
}

pub fn open_for(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let owner = param(params, "owner")?;
    if !opens_for_others(host)? {
        return Err(error(
            "appointments.not_admin",
            409,
            "only the administration opens calendars for others",
            "Ask someone with the profile appointments:admin.",
            json!({}),
        ));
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
        error(
            "appointments.bad_share",
            400,
            "the calendar cannot be shared with this one",
            "Pass the calendar of another person or a group.",
            json!({ "with": with }),
        )
    })
}

pub fn unshare(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let calendar = own(host)?;
    let with = other_owner(host, params)?;
    let sys = host.as_carrier("system")?;
    let shared = room(&calendar, "ownRoom")?;
    let mut ended = 0;
    for a in assigned(&*sys, READER, &shared, &with)? {
        sys.order(&json!([{ "op": "delete", "id": a }]))?;
        ended += 1;
    }
    if ended == 0 {
        return Err(error(
            "appointments.not_shared",
            409,
            "the calendar is not shared with this one",
            "Pass the calendar it was shared with.",
            json!({ "with": params["with"] }),
        ));
    }
    Ok(json!({ "calendar": calendar["id"], "ended": ended }))
}

/// What the caller may set up: whom its calendar is shared with and, for the administration, the
/// groups that have no calendar yet (`null` for everyone else).
pub fn settings(host: &dyn Host) -> Result<Value, String> {
    let sys = host.as_carrier("system")?;
    let me = host.me();
    let own = mine(host)?
        .into_iter()
        .find(|c| first(c, "owner").as_deref() == Some(&me));
    let mut shared = vec![];
    if let Some(at) = own.as_ref().and_then(|c| first(c, "ownRoom")) {
        for a in all(
            &*sys,
            ASSIGNMENT,
            &format!("profile = '{READER}'"),
            usize::MAX,
        )? {
            if !lies_at(&a, &at) {
                continue;
            }
            let Some(holder) = first(&a, "holder") else {
                continue;
            };
            for c in all_ends(&*sys, &holder, "calendar")? {
                let view = sys.get(&c)?;
                let name = attrs(&view, CALENDAR).and_then(|x| text(x, "name"));
                shared.push(json!({ "calendar": c, "name": name }));
            }
        }
    }
    let reminder = remind::shown(
        host,
        &*sys,
        &me,
        own.as_ref().and_then(|c| c["id"].as_str()),
    )?;
    let mut groups = Value::Null;
    if opens_for_others(host)? {
        let mut without = vec![];
        for g in all(&*sys, "base:Group", "name.exists()", usize::MAX)? {
            let id = g["id"].as_str().unwrap_or_default();
            // only groups the caller sees, as the caller sees them; the module's account sees all
            let Ok(seen) = host.get(id) else { continue };
            if all_ends(&*sys, id, "calendar")?.is_empty() {
                without.push(json!({ "id": id, "name": name_of(&seen) }));
            }
        }
        groups = json!(without);
    }
    Ok(
        json!({ "calendar": own.map(|c| c["id"].clone()), "sharedWith": shared, "groupsWithout": groups, "reminder": reminder }),
    )
}

/// Transaction hook: only the module writes calendars.
pub fn check(host: &dyn Host, params: &Value) -> Result<Value, String> {
    for e in changed(params) {
        if !written_by_module(host, e) {
            return Err(error(
                "appointments.calendar_reserved",
                409,
                "only the module writes calendars",
                "Use appointments:openCalendar or appointments:openCalendarFor.",
                json!({}),
            ));
        }
    }
    Ok(json!({ "ok": true }))
}

/// The attendee calendar the caller is invited through: its own, else one of its groups.
pub fn invited(host: &dyn Host, appointment: &Value, own: &str) -> Result<Option<String>, String> {
    let attendees = end(host, appointment, "attendees")?;
    if attendees.iter().any(|a| a == own) {
        return Ok(Some(own.to_string()));
    }
    let mine = mine(host)?;
    Ok(attendees
        .into_iter()
        .find(|a| mine.iter().any(|c| c["id"] == a.as_str())))
}

/// The owner of a calendar, and the groups it is in once someone asked.
pub struct Person {
    pub calendar: String,
    groups: Option<HashSet<String>>,
}

impl Person {
    pub fn new(calendar: String) -> Person {
        Person {
            calendar,
            groups: None,
        }
    }

    /// Whether the owner of the calendar is in a group, also through another group.
    pub fn belongs(&mut self, sys: &dyn Host, group: &str) -> Result<bool, String> {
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
