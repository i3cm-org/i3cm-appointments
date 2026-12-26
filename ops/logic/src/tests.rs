//! Tests against a small kernel in memory: objects with parts, references and rooms, the placement
//! rule `atAttendees`, reading by room, the update hook and the transaction hooks at the end of a call.
//! Rights on writing are the real kernel's business and not modelled, apart from `may`.

use super::*;
use crate::rule::Rule;
use crate::time::{Times, Window, instant};
use chrono_tz::Europe::Berlin;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

const SYSTEM: &str = "acc-system";
const BUSY: &str = "acc-busy";

#[derive(Clone, Default)]
struct Obj {
    types: BTreeMap<String, Map<String, Value>>,
    rooms: Vec<String>,
    /// (reference, target)
    links: Vec<(String, String)>,
    frozen: bool,
    /// Work of another module hangs here.
    held: bool,
    /// Entered just now, not long ago.
    fresh: bool,
}

#[derive(Default)]
struct World {
    objects: BTreeMap<String, Obj>,
    next: usize,
    /// (id, kind, who) since the last check.
    log: Vec<(String, &'static str, String)>,
    /// Seconds passed since the start, and how many each page of appointments takes.
    clock: i64,
    slow: i64,
    /// Seconds reading the reminders takes.
    before: i64,
    /// Entries on a page, 500 if 0; ids then spread like those of the kernel.
    page: usize,
    /// Mails handed to the module `mail`.
    mails: Vec<Value>,
    /// Objects deleted since the last check.
    gone: BTreeMap<String, Obj>,
}

#[derive(Clone)]
struct K {
    w: Rc<RefCell<World>>,
    me: String,
}

fn opposite(reference: &str) -> &'static str {
    match reference {
        "appointments:Calendar.owner" => "calendar",
        "appointments:Appointment.organizer" => "organized",
        "appointments:Appointment.attendees" => "invitations",
        "appointments:Appointment.changedFrom" => "changedOccurrences",
        "appointments:Answer.appointment" => "answers",
        "appointments:Answer.calendar" => "givenAnswers",
        "appointments:Guest.visit" => "guests",
        "appointments:Reminder.calendar" => "reminder",
        "base:GroupMembership.member" => "groupMemberships",
        "base:Assignment.holder" => "assignments",
        _ => "other",
    }
}

impl K {
    fn new() -> K {
        let mut w = World::default();
        for (id, t, v) in [
            (
                "anna",
                "base:Person",
                json!({ "firstName": "Anna", "lastName": "Berger" }),
            ),
            ("ben", "base:Person", json!({ "firstName": "Ben" })),
            ("carla", "base:Person", json!({ "firstName": "Carla" })),
            ("club", "base:Group", json!({ "name": "Club" })),
        ] {
            let o = Obj {
                types: [(t.to_string(), v.as_object().unwrap().clone())].into(),
                ..Default::default()
            };
            w.objects.insert(id.into(), o);
        }
        let member = Obj {
            types: [("base:GroupMembership".to_string(), Map::new())].into(),
            links: vec![
                ("base:GroupMembership.member".into(), "carla".into()),
                ("base:GroupMembership.group".into(), "club".into()),
            ],
            ..Default::default()
        };
        w.objects.insert("member".into(), member);
        K {
            w: Rc::new(RefCell::new(w)),
            me: "anna".into(),
        }
    }

    fn as_(&self, me: &str) -> K {
        K {
            w: self.w.clone(),
            me: me.into(),
        }
    }

    fn holders(&self) -> Vec<String> {
        // carla is the only member of the club
        let mut h = vec![self.me.clone()];
        if self.me == "carla" {
            h.push("club".into());
        }
        h
    }

    fn reads(&self, o: &Obj) -> bool {
        if self.me == SYSTEM
            || self.me == BUSY
            || !o
                .types
                .keys()
                .any(|t| [APPOINTMENT, ANSWER, GUEST].contains(&t.as_str()))
        {
            return true;
        }
        let w = self.w.borrow();
        let whole = o.links.iter().find(|(r, _)| {
            r == "appointments:Answer.appointment" || r == "appointments:Guest.visit"
        });
        let rooms = whole
            .and_then(|(_, a)| w.objects.get(a))
            .map_or(&o.rooms, |a| &a.rooms);
        let holders = self.holders();
        w.objects.values().any(|a| {
            a.types.contains_key("base:Assignment")
                && a.rooms.iter().any(|r| rooms.contains(r))
                && a.links.iter().any(|(_, h)| holders.contains(h))
        })
    }

    fn view(&self, id: &str) -> Option<Value> {
        let o = self.w.borrow().objects.get(id)?.clone();
        if !self.reads(&o) {
            return None;
        }
        let mut refs: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (r, t) in &o.links {
            refs.entry(r.rsplit('.').next().unwrap().into())
                .or_default()
                .push(t.clone());
        }
        for (other, x) in &self.w.borrow().objects {
            for (r, t) in &x.links {
                if t == id {
                    refs.entry(opposite(r).into())
                        .or_default()
                        .push(other.clone());
                }
            }
        }
        let parts: Vec<Value> = o
            .types
            .iter()
            .map(|(t, a)| json!({ "type": t, "attributes": a }))
            .collect();
        let own: Vec<Value> = o
            .rooms
            .iter()
            .take(1)
            .map(|r| json!({ "room": r, "origin": "own" }))
            .chain(
                o.rooms
                    .iter()
                    .skip(1)
                    .map(|r| json!({ "room": r, "origin": "rule" })),
            )
            .collect();
        let types: Vec<Value> = o.types.keys().map(|t| json!({ "type": t })).collect();
        Some(
            json!({ "id": id, "types": types, "parts": parts, "references": refs, "rooms": o.rooms, "room": o.rooms.first(), "placements": own, "frozen": o.frozen }),
        )
    }

    /// The end of a kernel order: the placement rule, then the transaction hooks as the carrier.
    fn call(&self, op: &str, params: Value) -> Result<Value, String> {
        let before = {
            let w = self.w.borrow();
            (w.objects.clone(), w.next)
        };
        let out = run(self, op, &params).and_then(|v| self.settle().map(|()| v));
        if out.is_err() {
            let mut w = self.w.borrow_mut();
            (w.objects, w.next) = before;
        }
        self.w.borrow_mut().log.clear();
        out
    }

    fn direct(&self, ops: Value) -> Result<Value, String> {
        let before = self.w.borrow().objects.clone();
        let out = self.order(&ops).and_then(|v| self.settle().map(|()| v));
        if out.is_err() {
            self.w.borrow_mut().objects = before;
        }
        self.w.borrow_mut().log.clear();
        out
    }

    fn settle(&self) -> Result<(), String> {
        let snapshot = self.w.borrow().objects.clone();
        for (id, o) in &snapshot {
            if !o.types.contains_key(APPOINTMENT) {
                continue;
            }
            let mut rooms: Vec<String> = o.rooms.iter().take(1).cloned().collect();
            for (r, c) in &o.links {
                if r == "appointments:Appointment.attendees" {
                    rooms.extend(
                        snapshot[c]
                            .links
                            .iter()
                            .filter(|(r, _)| r.ends_with(".invitedRoom"))
                            .map(|(_, x)| x.clone()),
                    );
                }
            }
            self.w.borrow_mut().objects.get_mut(id).unwrap().rooms = rooms;
        }
        let (log, gone) = {
            let mut w = self.w.borrow_mut();
            (w.log.clone(), std::mem::take(&mut w.gone))
        };
        let sys = self.as_(SYSTEM);
        for (t, op) in [
            (APPOINTMENT, "checkAppointments"),
            (ANSWER, "checkAnswers"),
            (CALENDAR, "checkCalendars"),
        ] {
            let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for (id, _, who) in log.iter().filter(|(id, ..)| {
                snapshot
                    .get(id)
                    .or(gone.get(id))
                    .is_some_and(|o| o.types.contains_key(t))
            }) {
                by.entry(id.clone()).or_default().push(who.clone());
            }
            let changed: Vec<Value> = by
                .into_iter()
                .map(|(id, by)| json!({ "id": id, "by": by, "deleted": gone.contains_key(&id) }))
                .collect();
            run(&sys, op, &json!({ "changed": changed }))?;
        }
        Ok(())
    }
}

impl Host for K {
    fn get(&self, id: &str) -> Result<Value, String> {
        self.view(id).ok_or_else(|| {
            error(
                "object.not_found",
                404,
                "not found",
                "",
                json!({ "id": id }),
            )
        })
    }

    fn query(&self, t: &str, filter: &Value) -> Result<Value, String> {
        let wh = filter["where"].as_str().unwrap_or_default();
        // the filter of freezePast; the times are taken out of the expression
        let part = |v: &Value, k: &str| {
            text(attrs(v, t).unwrap(), k)
                .map(String::from)
                .unwrap_or("~".into())
        };
        let limit = |k: &str| {
            wh.split(&format!("{k} < '"))
                .nth(1)
                .and_then(|x| x.split('\'').next())
                .unwrap_or("")
                .to_string()
        };
        let past = |v: &Value| {
            if self.w.borrow().objects[v["id"].as_str().unwrap()].fresh
                || part(v, "timeChangedAt") != "~"
                    && part(v, "timeChangedAt") >= limit("timeChangedAt")
            {
                return false;
            }
            part(v, "seriesEnd") < limit("seriesEnd")
                || part(v, "recurrence") == "~"
                    && (part(v, "end") < limit("(end") || part(v, "lastDay") < limit("lastDay"))
        };
        let all: Vec<String> = self
            .w
            .borrow()
            .objects
            .iter()
            .filter(|(_, o)| o.types.contains_key(t))
            .map(|(id, _)| id.clone())
            .collect();
        let items: Vec<Value> = all
            .iter()
            .filter_map(|id| self.view(id))
            .filter(|v| !wh.starts_with("_frozen = false") || v["frozen"] != true && past(v))
            .filter(|v| wh != "owner = %me" || self.holders().contains(&first(v, "owner").unwrap()))
            .filter(|v| {
                !wh.starts_with("profile = ")
                    || wh
                        == format!(
                            "profile = '{}'",
                            attrs(v, t).unwrap()["profile"].as_str().unwrap()
                        )
            })
            .filter(|v| {
                !wh.contains("status != 'cancelled'")
                    || attrs(v, t).unwrap()["status"] != "cancelled"
            })
            .collect();
        let after = filter["after"].as_str().unwrap_or("");
        let items: Vec<Value> = items
            .into_iter()
            .filter(|v| v["id"].as_str().unwrap() > after)
            .collect();
        let mut w = self.w.borrow_mut();
        if t == APPOINTMENT {
            w.clock += w.slow;
        }
        if t == REMINDER {
            w.clock += w.before;
        }
        let page = if w.page > 0 { w.page } else { 500 };
        let next = (items.len() > page).then(|| items[page - 1]["id"].clone());
        let items = &items[..items.len().min(page)];
        Ok(json!({ "items": items, "next": next }))
    }

    fn ends(&self, id: &str, end: &str, offset: u32, _: u32) -> Result<Vec<String>, String> {
        let v = self.get(id)?;
        Ok(v["references"][end]
            .as_array()
            .into_iter()
            .flatten()
            .skip(offset as usize)
            .map(|x| x.as_str().unwrap().to_string())
            .collect())
    }

    fn order(&self, ops: &Value) -> Result<Value, String> {
        let mut names: BTreeMap<String, String> = BTreeMap::new();
        let mut updates = vec![];
        for op in ops.as_array().unwrap() {
            let real = |k: &str| {
                let x = op[k].as_str().unwrap().to_string();
                names.get(&x).cloned().unwrap_or(x)
            };
            match op["op"].as_str().unwrap() {
                "create" | "update" => drop(run(self, "guardFields", &json!({ "op": op }))?),
                "delete"
                    if self.get(op["id"].as_str().unwrap())?["types"][0]["type"] == APPOINTMENT =>
                {
                    drop(run(self, "guardDelete", &json!({ "id": op["id"] }))?)
                }
                _ => {}
            }
            let mut w = self.w.borrow_mut();
            if op["op"] == "freeze" {
                let o = w.objects.get_mut(op["id"].as_str().unwrap()).unwrap();
                assert!(!o.held, "one held open fails the whole order");
                o.frozen = true;
                continue;
            }
            let (id, kind) = match op["op"].as_str().unwrap() {
                "create" => {
                    w.next += 1;
                    let mut id = format!("o{:03}", w.next);
                    if w.page > 0 {
                        id = format!("{:08x}-{id}", (w.next as u32).wrapping_mul(0x4F1B_BCDD));
                    }
                    let types = op["types"]
                        .as_object()
                        .unwrap()
                        .iter()
                        .map(|(t, a)| (t.clone(), a.as_object().unwrap().clone()))
                        .collect();
                    w.objects.insert(
                        id.clone(),
                        Obj {
                            types,
                            rooms: vec![op["room"].as_str().unwrap().into()],
                            ..Default::default()
                        },
                    );
                    names.insert(op["ref"].as_str().unwrap().into(), id.clone());
                    updates.push((id.clone(), op.clone()));
                    (id, "create")
                }
                "link" => {
                    let (from, to) = (real("from"), real("to"));
                    w.objects
                        .get_mut(&from)
                        .unwrap()
                        .links
                        .push((op["reference"].as_str().unwrap().into(), to));
                    (from, "link")
                }
                "update" => {
                    let id = real("id");
                    for (t, a) in op["types"].as_object().unwrap() {
                        let part = w.objects.get_mut(&id).unwrap().types.get_mut(t).unwrap();
                        for (k, v) in a.as_object().unwrap() {
                            if v.is_null() {
                                part.remove(k);
                            } else {
                                part.insert(k.clone(), v.clone());
                            }
                        }
                    }
                    updates.push((id.clone(), op.clone()));
                    (id, "update")
                }
                "delete" => {
                    let id = real("id");
                    let o = w.objects.remove(&id).unwrap();
                    w.gone.insert(id.clone(), o);
                    (id, "delete")
                }
                "unlink" => {
                    let (id, target) = (real("id"), real("target"));
                    let end = format!(".{}", op["end"].as_str().unwrap());
                    w.objects
                        .get_mut(&id)
                        .unwrap()
                        .links
                        .retain(|(r, t)| !(r.ends_with(&end) && *t == target));
                    (id, "unlink")
                }
                x => panic!("operation {x}"),
            };
            w.log.push((id, kind, self.me.clone()));
        }
        for (id, op) in updates {
            if op["types"].get(APPOINTMENT).is_some() {
                run(self, "onAppointmentStep", &json!({ "id": id, "op": op }))?;
            }
        }
        Ok(json!(names))
    }

    fn may(&self, id: &str, art: &str) -> Result<bool, String> {
        if art == "read" {
            return Ok(self.w.borrow().objects.contains_key(id));
        }
        if art == "create@mail:SendRight" {
            return Ok(id == "r-mail");
        }
        if art.starts_with("create@") {
            return Ok(self.me == "anna");
        }
        if art == "freeze" {
            return Ok(!self.w.borrow().objects[id].held);
        }
        // write: whoever holds the organizer profile at the first room of the object; without a type
        // the kernel asks for every type of the object
        let w = self.w.borrow();
        if art == "write"
            && w.objects[id]
                .types
                .keys()
                .any(|t| !t.starts_with("appointments:"))
        {
            return Ok(false);
        }
        let room = w.objects[id].rooms[0].clone();
        Ok(w.objects.values().any(|a| {
            a.types
                .get("base:Assignment")
                .is_some_and(|x| x["profile"] == "appointments:organizer")
                && a.rooms[0] == room
                && a.links.iter().any(|(_, h)| *h == self.me)
        }))
    }

    /// The module `mail`: refuses an address without an @, the item only.
    fn foreign(&self, op: &str, params: &Value) -> Result<Value, String> {
        assert_eq!(
            (op, &params["mailbox"]),
            ("mail:sendRendered", &json!("box"))
        );
        let items = params["items"].as_array().unwrap();
        assert!((1..=50).contains(&items.len()));
        let one = |i: &Value| {
            if i["to"][0].as_str().unwrap().contains('@') {
                self.w.borrow_mut().mails.push(i.clone());
                json!({ "id": "m" })
            } else {
                json!({ "error": { "error_id": "mail.bad_address" } })
            }
        };
        Ok(json!({ "results": items.iter().map(one).collect::<Vec<_>>() }))
    }

    fn me(&self) -> String {
        self.me.clone()
    }

    fn now(&self) -> DateTime<Utc> {
        let start: DateTime<Utc> = "2026-12-24T12:00:00Z".parse().unwrap();
        start + chrono::Duration::seconds(self.w.borrow().clock)
    }

    fn zone(&self) -> Result<String, String> {
        Ok("Europe/Berlin".into())
    }

    fn rooms(&self) -> Result<Value, String> {
        Ok(
            json!({ "appointments": "r", "appointments/directory": "r-dir", "appointments/calendars": "r-cal" }),
        )
    }

    fn as_carrier(&self, name: &str) -> Result<Box<dyn Host + '_>, String> {
        Ok(Box::new(self.as_(if name == "busy" {
            BUSY
        } else {
            SYSTEM
        })))
    }
}

fn error_of(r: Result<Value, String>) -> String {
    let e: Value = serde_json::from_str(&r.unwrap_err()).unwrap();
    e["error_id"].as_str().unwrap().to_string()
}

/// Anna, Ben, Carla and the club with their calendars: (kernel, anna, ben, carla, club).
fn office() -> (K, [String; 4]) {
    let k = K::new();
    let open = |who: &str| {
        k.as_(who).call("openCalendar", json!({})).unwrap()["calendar"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let ids = [
        open("anna"),
        open("ben"),
        open("carla"),
        k.call("openCalendarFor", json!({ "owner": "club" }))
            .unwrap()["calendar"]
            .as_str()
            .unwrap()
            .to_string(),
    ];
    (k, ids)
}

fn meet(k: &K, attendees: &[&str], extra: Value) -> String {
    let mut p = json!({ "title": "Site meeting", "start": "2027-01-05T09:00:00Z", "end": "2027-01-05T10:00:00Z", "attendees": attendees });
    p.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    k.call("schedule", p).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string()
}

fn busy_of(k: &K, calendar: &str, from: &str, to: &str) -> Value {
    k.call(
        "busyData",
        json!({ "calendars": [calendar], "from": from, "to": to }),
    )
    .unwrap()["calendars"][0]["busy"]
        .clone()
}

const FROM: &str = "2027-01-04T00:00:00Z";
const TO: &str = "2027-01-11T00:00:00Z";

fn days(rule: &str, first: &str, n: usize) -> Vec<String> {
    Rule::parse(rule)
        .unwrap()
        .days(first.parse().unwrap(), first.parse().unwrap())
        .take(n)
        .map(|d| d.to_string())
        .collect()
}

#[test]
fn rules_yield_their_days() {
    assert_eq!(
        days("FREQ=DAILY;INTERVAL=2;COUNT=3", "2026-12-30", 9),
        ["2026-12-30", "2027-01-01", "2027-01-03"]
    );
    assert_eq!(
        days("FREQ=WEEKLY;INTERVAL=4", "2027-01-05", 3),
        ["2027-01-05", "2027-02-02", "2027-03-02"]
    );
    // the week of the first day counts only from that day on
    assert_eq!(
        days("FREQ=WEEKLY;BYDAY=MO,WE", "2027-01-06", 3),
        ["2027-01-06", "2027-01-11", "2027-01-13"]
    );
    assert_eq!(
        days("FREQ=MONTHLY", "2027-01-31", 3),
        ["2027-01-31", "2027-03-31", "2027-05-31"]
    );
    assert_eq!(
        days("FREQ=MONTHLY;BYDAY=1TU,-1FR", "2027-01-05", 4),
        ["2027-01-05", "2027-01-29", "2027-02-02", "2027-02-26"]
    );
    assert_eq!(
        days("FREQ=MONTHLY;BYDAY=-5MO", "2027-03-01", 2),
        ["2027-03-01", "2027-05-03"]
    );
    assert_eq!(
        days("FREQ=MONTHLY;BYMONTHDAY=-1", "2027-01-31", 2),
        ["2027-01-31", "2027-02-28"]
    );
    assert_eq!(
        days("FREQ=YEARLY", "2028-02-29", 2),
        ["2028-02-29", "2032-02-29"]
    );
}

#[test]
fn rules_it_cannot_run_are_refused() {
    for r in [
        "",
        "FREQ=HOURLY",
        "FREQ=DAILY;BYDAY=MO",
        "FREQ=WEEKLY;BYDAY=1MO",
        "FREQ=DAILY;COUNT=0",
        "FREQ=DAILY;COUNT=2;UNTIL=20270101",
        "FREQ=DAILY;FREQ=DAILY",
        "FREQ=WEEKLY;BYDAY=Ä",
        "FREQ=DAILY;BYHOUR=3",
        "FREQ=DAILY;INTERVAL=0",
        "FREQ",
    ] {
        assert!(Rule::parse(r).is_err(), "{r}");
    }
}

fn times(v: Value) -> Times {
    Times::read(v.as_object().unwrap()).unwrap()
}

fn starts(t: &Times, from: &str, to: &str) -> Vec<String> {
    let w = Window::read(&json!({ "from": from, "to": to }), Berlin, 4000).unwrap();
    t.within(&w).iter().map(|s| s.key()).collect()
}

#[test]
fn a_series_keeps_its_wall_clock_time_over_summer_time() {
    let t = times(
        json!({ "start": "2027-03-23T09:00:00Z", "end": "2027-03-23T10:00:00Z", "zone": "Europe/Berlin", "recurrence": "FREQ=WEEKLY" }),
    );
    assert_eq!(
        starts(&t, "2027-03-20T00:00:00Z", "2027-04-07T00:00:00Z"),
        [
            "2027-03-23T09:00:00Z",
            "2027-03-30T08:00:00Z",
            "2027-04-06T08:00:00Z"
        ]
    );
    let at = |s: &str| instant(Berlin, s.parse().unwrap()).to_rfc3339();
    assert_eq!(at("2026-03-29T02:30:00"), "2026-03-29T01:30:00+00:00");
    assert_eq!(at("2026-10-25T02:30:00"), "2026-10-25T00:30:00+00:00");
}

#[test]
fn a_series_ends_and_leaves_out() {
    let t = times(
        json!({ "start": "2027-01-05T09:00:00Z", "end": "2027-01-05T10:00:00Z", "zone": "Europe/Berlin", "recurrence": "FREQ=DAILY;UNTIL=20270108T090000Z", "skipped": ["2027-01-06T09:00:00Z"] }),
    );
    assert_eq!(
        starts(&t, FROM, TO),
        [
            "2027-01-05T09:00:00Z",
            "2027-01-07T09:00:00Z",
            "2027-01-08T09:00:00Z"
        ]
    );
    assert!(t.occurrence("2027-01-06T09:00:00Z").is_none());
    assert!(t.occurrence("2027-01-07T10:00:00+01:00").is_some());
    assert!(t.occurrence("2027-01-09T09:00:00Z").is_none());
    let d = times(
        json!({ "firstDay": "2027-01-04", "lastDay": "2027-01-05", "recurrence": "FREQ=WEEKLY;COUNT=2" }),
    );
    assert_eq!(
        starts(&d, "2027-01-04T23:30:00Z", "2027-02-01T00:00:00Z"),
        ["2027-01-04", "2027-01-11"]
    );
}

#[test]
fn times_that_make_no_sense_are_refused() {
    for v in [
        json!({}),
        json!({ "start": "2027-01-05T09:00:00Z" }),
        json!({ "start": "2027-01-05T09:00:00Z", "end": "2027-01-05T09:00:00Z" }),
        json!({ "start": "2027-01-05T09:00:00Z", "end": "2027-01-05T10:00:00Z", "firstDay": "2027-01-05" }),
        json!({ "firstDay": "2027-01-05", "lastDay": "2027-01-04" }),
        json!({ "firstDay": "2027-01-05", "lastDay": "2027-01-05", "skipped": ["2027-01-05"] }),
        // a series with times needs a zone, and begins with its own start
        json!({ "start": "2027-01-05T09:00:00Z", "end": "2027-01-05T10:00:00Z", "recurrence": "FREQ=DAILY" }),
        json!({ "firstDay": "2027-01-05", "lastDay": "2027-01-05", "recurrence": "FREQ=WEEKLY;BYDAY=MO" }),
        json!({ "firstDay": "2027-01-05", "lastDay": "2027-01-05", "recurrence": "FREQ=DAILY;UNTIL=20270101" }),
        json!({ "start": "2027-01-05T09:00:00Z", "end": "2027-01-05T10:00:00Z", "zone": "Mars/Base" }),
    ] {
        assert!(Times::read(v.as_object().unwrap()).is_err(), "{v}");
    }
}

#[test]
fn opening_a_calendar_twice_changes_nothing() {
    let (k, [anna, ..]) = office();
    let n = k.w.borrow().objects.len();
    let again = k.call("openCalendar", json!({})).unwrap();
    assert_eq!(again, json!({ "calendar": anna, "created": false }));
    assert_eq!(k.w.borrow().objects.len(), n);
    assert_eq!(
        attrs(&k.get(&anna).unwrap(), CALENDAR).unwrap()["name"],
        "Anna Berger"
    );
}

#[test]
fn only_the_administration_opens_calendars_for_others() {
    let k = K::new();
    assert_eq!(
        error_of(
            k.as_("ben")
                .call("openCalendarFor", json!({ "owner": "club" }))
        ),
        "appointments.not_admin"
    );
}

#[test]
fn attendees_see_the_appointment_and_others_do_not() {
    let (k, [_, ben, ..]) = office();
    let id = meet(&k, &[&ben], json!({}));
    assert!(k.as_("ben").get(&id).is_ok());
    assert!(k.as_("carla").get(&id).is_err());
    let agenda = k
        .as_("ben")
        .call("agendaData", json!({ "from": FROM, "to": TO }))
        .unwrap();
    assert_eq!(agenda["items"][0]["outstanding"], true);
    assert_eq!(agenda["items"][0]["title"], "Site meeting");
    assert_eq!(
        k.as_("carla")
            .call("agendaData", json!({ "from": FROM, "to": TO }))
            .unwrap()["items"],
        json!([])
    );
}

#[test]
fn busy_times_say_when_and_nothing_else() {
    let (k, [anna, ben, carla, _]) = office();
    meet(&k, &[&ben], json!({}));
    meet(
        &k,
        &[&ben],
        json!({ "start": "2027-01-05T09:30:00Z", "end": "2027-01-05T11:00:00Z" }),
    );
    let want = json!([{ "start": "2027-01-05T09:00:00Z", "end": "2027-01-05T11:00:00Z" }]);
    for c in [&anna, &ben] {
        assert_eq!(busy_of(&k.as_("carla"), c, FROM, TO), want);
    }
    assert_eq!(busy_of(&k, &carla, FROM, TO), json!([]));
    assert_eq!(busy_of(&k, &ben, "2027-01-05T11:00:00Z", TO), json!([]));
}

#[test]
fn declined_free_and_cancelled_keep_nobody_busy() {
    let (k, [anna, ben, ..]) = office();
    let id = meet(&k, &[&ben], json!({}));
    k.as_("ben")
        .call("respond", json!({ "id": id, "reply": "declined" }))
        .unwrap();
    assert_eq!(busy_of(&k, &ben, FROM, TO), json!([]));
    assert_ne!(busy_of(&k, &anna, FROM, TO), json!([]));
    k.direct(
        json!([{ "op": "update", "id": id, "types": { APPOINTMENT: { "status": "cancelled" } } }]),
    )
    .unwrap();
    assert_eq!(busy_of(&k, &anna, FROM, TO), json!([]));
    meet(&k, &[], json!({ "free": true }));
    assert_eq!(busy_of(&k, &anna, FROM, TO), json!([]));
}

#[test]
fn a_new_time_makes_answers_outstanding() {
    let (k, [_, ben, ..]) = office();
    let id = meet(&k, &[&ben], json!({}));
    let b = k.as_("ben");
    b.call("respond", json!({ "id": id, "reply": "declined" }))
        .unwrap();
    let item = || {
        b.call("agendaData", json!({ "from": FROM, "to": TO }))
            .unwrap()["items"][0]
            .clone()
    };
    assert_eq!(item()["reply"], "declined");
    k.direct(
        json!([{ "op": "update", "id": id, "types": { APPOINTMENT: { "title": "Other title" } } }]),
    )
    .unwrap();
    assert_eq!(item()["reply"], "declined");
    k.direct(json!([{ "op": "update", "id": id, "types": { APPOINTMENT: { "start": "2027-01-05T13:00:00Z", "end": "2027-01-05T14:00:00Z" } } }])).unwrap();
    assert_eq!(
        (item()["reply"].clone(), item()["outstanding"].clone()),
        (Value::Null, json!(true))
    );
    // busy again: the refusal was for another time
    assert_ne!(busy_of(&k, &ben, FROM, TO), json!([]));
    b.call("respond", json!({ "id": id, "reply": "accepted" }))
        .unwrap();
    assert_eq!(k.ends(&id, "answers", 0, 9).unwrap().len(), 1);
    assert_eq!(item()["reply"], "accepted");
}

#[test]
fn only_attendees_answer_and_only_through_the_module() {
    let (k, [_, ben, carla, _]) = office();
    let id = meet(&k, &[&ben], json!({}));
    assert_eq!(
        error_of(k.call("respond", json!({ "id": id, "reply": "accepted" }))),
        "appointments.not_invited"
    );
    assert_eq!(
        error_of(
            k.as_("carla")
                .call("respond", json!({ "id": id, "reply": "accepted" }))
        ),
        "object.not_found"
    );
    assert_eq!(
        error_of(
            k.as_("ben")
                .call("respond", json!({ "id": id, "reply": "maybe" }))
        ),
        "appointments.bad_reply"
    );
    let forged = json!([
        { "op": "create", "ref": "x", "room": "r", "types": { ANSWER: { "reply": "accepted", "revision": 0 } } },
        link("appointments:Answer.appointment", "x", &id),
        link("appointments:Answer.calendar", "x", &carla),
    ]);
    assert_eq!(error_of(k.direct(forged)), "appointments.answer_reserved");
    let answer = k
        .as_("ben")
        .call("respond", json!({ "id": id, "reply": "declined" }))
        .unwrap()["answer"]
        .clone();
    assert_eq!(
        error_of(k.direct(json!([{ "op": "delete", "id": answer }]))),
        "appointments.answer_reserved"
    );
}

#[test]
fn a_group_is_invited_as_one_and_answers_one_by_one() {
    let (k, [_, _, carla, club]) = office();
    let id = meet(&k, &[&club], json!({}));
    let c = k.as_("carla");
    assert_eq!(
        c.call("agendaData", json!({ "from": FROM, "to": TO }))
            .unwrap()["items"][0]["invited"],
        true
    );
    assert_eq!(busy_of(&k, &carla, FROM, TO), json!([]));
    c.call("respond", json!({ "id": id, "reply": "accepted" }))
        .unwrap();
    assert_ne!(busy_of(&k, &carla, FROM, TO), json!([]));
    assert!(k.as_("ben").get(&id).is_err());
    // whoever left the group is free again
    k.w.borrow_mut().objects.remove("member");
    assert_eq!(busy_of(&k, &carla, FROM, TO), json!([]));
}

#[test]
fn whoever_leaves_one_of_two_invited_groups_still_takes_part() {
    let (k, [_, _, carla, club]) = office();
    with_mail(&k);
    remind(&k, "carla", 60);
    let put = |id: &str, o: Obj| drop(k.w.borrow_mut().objects.insert(id.into(), o));
    let staff = json!({ "name": "Staff" }).as_object().unwrap().clone();
    put(
        "staff",
        Obj {
            types: [("base:Group".to_string(), staff)].into(),
            ..Default::default()
        },
    );
    put(
        "m1",
        Obj {
            types: [("base:GroupMembership".to_string(), Map::new())].into(),
            links: vec![
                ("base:GroupMembership.member".into(), "carla".into()),
                ("base:GroupMembership.group".into(), "staff".into()),
            ],
            ..Default::default()
        },
    );
    // the calendar of the second group, like that of the first
    let mut second = k.w.borrow().objects[&club].clone();
    for (r, to) in &mut second.links {
        if r == "appointments:Calendar.owner" {
            *to = "staff".into();
        }
    }
    put("staffcal", second);
    let id = meet(&k, &[&club, "staffcal"], from_to("12:30", "13:00"));
    k.as_("carla")
        .call("respond", json!({ "id": id, "reply": "accepted" }))
        .unwrap();
    assert_ne!(
        busy_of(&k, &carla, "2026-12-24T00:00:00Z", "2026-12-25T00:00:00Z"),
        json!([])
    );
    k.w.borrow_mut().objects.remove("member");
    assert_ne!(
        busy_of(&k, &carla, "2026-12-24T00:00:00Z", "2026-12-25T00:00:00Z"),
        json!([])
    );
    assert_eq!(run_due(&k).0["sent"], 1);
    k.w.borrow_mut().objects.remove("m1");
    assert_eq!(
        busy_of(&k, &carla, "2026-12-24T00:00:00Z", "2026-12-25T00:00:00Z"),
        json!([])
    );
}

#[test]
fn nobody_invites_in_the_name_of_someone_else() {
    let (k, [anna, ben, ..]) = office();
    let bens = first(&k.as_(SYSTEM).get(&ben).unwrap(), "ownRoom").unwrap();
    let forged = json!([
        { "op": "create", "ref": "x", "room": bens, "types": { APPOINTMENT: { "title": "x", "status": "confirmed", "firstDay": "2027-01-05", "lastDay": "2027-01-05" } } },
        link("appointments:Appointment.organizer", "x", &anna),
    ]);
    assert_eq!(
        error_of(k.as_("ben").direct(forged)),
        "appointments.not_organizer"
    );
}

#[test]
fn one_occurrence_moves_and_one_is_left_out() {
    let (k, [_, ben, ..]) = office();
    let id = meet(
        &k,
        &[&ben],
        json!({ "recurrence": "FREQ=DAILY;COUNT=4", "guests": [{ "name": "Mr Yilmaz", "email": "y@example.org" }] }),
    );
    let b = k.as_("ben");
    assert_eq!(
        error_of(b.call(
            "skipOccurrence",
            json!({ "id": id, "start": "2027-01-06T09:00:00Z" })
        )),
        "appointments.not_organizer"
    );
    k.call(
        "skipOccurrence",
        json!({ "id": id, "start": "2027-01-06T09:00:00Z" }),
    )
    .unwrap();
    assert_eq!(
        error_of(k.call(
            "skipOccurrence",
            json!({ "id": id, "start": "2027-01-06T09:00:00Z" })
        )),
        "appointments.no_occurrence"
    );
    b.call("respond", json!({ "id": id, "reply": "accepted" }))
        .unwrap();
    let moved = k.call("changeOccurrence", json!({ "id": id, "originalStart": "2027-01-07T09:00:00Z", "start": "2027-01-07T13:00:00Z", "end": "2027-01-07T14:00:00Z" })).unwrap();
    let items = b
        .call("agendaData", json!({ "from": FROM, "to": TO }))
        .unwrap()["items"]
        .clone();
    let seen: Vec<_> = items
        .as_array()
        .unwrap()
        .iter()
        .map(|i| (i["start"].as_str().unwrap(), i["reply"].as_str()))
        .collect();
    assert_eq!(
        seen,
        [
            ("2027-01-05T09:00:00Z", Some("accepted")),
            ("2027-01-07T13:00:00Z", None),
            ("2027-01-08T09:00:00Z", Some("accepted"))
        ]
    );
    let view = k.get(moved["id"].as_str().unwrap()).unwrap();
    assert_eq!(first(&view, "changedFrom").unwrap(), id);
    assert_eq!(
        k.ends(moved["id"].as_str().unwrap(), "guests", 0, 9)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn ending_a_series_keeps_what_took_place() {
    let (k, [_, ben, ..]) = office();
    let id = meet(&k, &[&ben], json!({ "recurrence": "FREQ=DAILY;COUNT=5" }));
    let b = k.as_("ben");
    b.call("respond", json!({ "id": id, "reply": "accepted" }))
        .unwrap();
    let moved = |day: &str| {
        let at = |h: &str| format!("2027-01-{day}T{h}:00:00Z");
        k.call(
            "changeOccurrence",
            json!({ "id": id, "originalStart": at("09"), "start": at("13"), "end": at("14") }),
        )
        .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let (early, late) = (moved("06"), moved("08"));
    assert_eq!(
        error_of(k.call(
            "endSeries",
            json!({ "id": id, "from": "2027-01-05T09:00:00Z" })
        )),
        "appointments.nothing_left"
    );
    let out = k
        .call(
            "endSeries",
            json!({ "id": id, "from": "2027-01-07T09:00:00Z" }),
        )
        .unwrap();
    assert_eq!(
        (
            out["recurrence"].as_str().unwrap(),
            out["cancelled"].as_u64()
        ),
        ("FREQ=DAILY;UNTIL=20270107T085959Z", Some(1))
    );
    assert_eq!(
        attrs(&k.get(&id).unwrap(), APPOINTMENT).unwrap()["seriesEnd"],
        "2027-01-06T10:00:00Z"
    );
    let status = |x: &str| attrs(&k.get(x).unwrap(), APPOINTMENT).unwrap()["status"].clone();
    assert_eq!(
        (status(&id), status(&early), status(&late)),
        (json!("confirmed"), json!("confirmed"), json!("cancelled"))
    );
    let items = b
        .call("agendaData", json!({ "from": FROM, "to": TO }))
        .unwrap()["items"]
        .clone();
    let seen: Vec<_> = items
        .as_array()
        .unwrap()
        .iter()
        .map(|i| (i["start"].as_str().unwrap(), i["reply"].as_str()))
        .collect();
    assert_eq!(
        seen,
        [
            ("2027-01-05T09:00:00Z", Some("accepted")),
            ("2027-01-06T13:00:00Z", None)
        ]
    );
}

#[test]
fn a_series_goes_on_at_another_time() {
    let (k, [_, ben, ..]) = office();
    let id = meet(
        &k,
        &[&ben],
        json!({ "recurrence": "FREQ=DAILY;COUNT=6", "guests": [{ "name": "Guest" }] }),
    );
    let b = k.as_("ben");
    b.call("respond", json!({ "id": id, "reply": "accepted" }))
        .unwrap();
    k.call(
        "skipOccurrence",
        json!({ "id": id, "start": "2027-01-08T09:00:00Z" }),
    )
    .unwrap();
    let apart = k.call("changeOccurrence", json!({ "id": id, "originalStart": "2027-01-09T09:00:00Z", "start": "2027-01-09T15:00:00Z", "end": "2027-01-09T16:00:00Z" })).unwrap()["id"].as_str().unwrap().to_string();
    let to = |from: &str, start: &str, end: &str| {
        k.call(
            "retimeSeries",
            json!({ "id": id, "from": from, "start": start, "end": end, "title": "Later" }),
        )
    };
    assert_eq!(
        error_of(to(
            "2027-01-07T09:00:00Z",
            "2027-01-07T09:00:00Z",
            "2027-01-07T10:00:00Z"
        )),
        "appointments.same_time"
    );
    assert_eq!(
        error_of(to(
            "2027-01-07T09:00:00Z",
            "2027-01-08T13:00:00Z",
            "2027-01-08T14:00:00Z"
        )),
        "appointments.other_day"
    );
    let out = to(
        "2027-01-07T09:00:00Z",
        "2027-01-07T13:00:00Z",
        "2027-01-07T15:00:00Z",
    )
    .unwrap();
    let new = out["id"].as_str().unwrap();
    assert_ne!(new, id);
    // six in all: two before, four from here on
    assert_eq!(out["recurrence"], "FREQ=DAILY;COUNT=4");
    let a = k.get(new).unwrap();
    assert_eq!(
        attrs(&a, APPOINTMENT).unwrap()["skipped"],
        json!(["2027-01-08T13:00:00Z", "2027-01-09T13:00:00Z"])
    );
    assert_eq!(k.ends(new, "guests", 0, 9).unwrap().len(), 1);
    let m = k.get(&apart).unwrap();
    assert_eq!(first(&m, "changedFrom").as_deref(), Some(new));
    assert_eq!(
        attrs(&m, APPOINTMENT).unwrap()["originalStart"],
        "2027-01-09T13:00:00Z"
    );
    assert_eq!(attrs(&m, APPOINTMENT).unwrap()["title"], "Later");
    let items = b
        .call("agendaData", json!({ "from": FROM, "to": TO }))
        .unwrap()["items"]
        .clone();
    let seen: Vec<_> = items
        .as_array()
        .unwrap()
        .iter()
        .map(|i| (i["start"].as_str().unwrap(), i["reply"].as_str()))
        .collect();
    assert_eq!(
        seen,
        [
            ("2027-01-05T09:00:00Z", Some("accepted")),
            ("2027-01-06T09:00:00Z", Some("accepted")),
            ("2027-01-07T13:00:00Z", None),
            ("2027-01-09T15:00:00Z", None),
            ("2027-01-10T13:00:00Z", None)
        ]
    );
}

#[test]
fn from_its_first_occurrence_on_the_series_itself_changes() {
    let (k, [_, ben, ..]) = office();
    // the end by a time of day would cut off the last one at a later time
    let id = meet(
        &k,
        &[&ben],
        json!({ "recurrence": "FREQ=DAILY;UNTIL=20270107T090000Z" }),
    );
    k.as_("ben")
        .call("respond", json!({ "id": id, "reply": "accepted" }))
        .unwrap();
    k.call(
        "skipOccurrence",
        json!({ "id": id, "start": "2027-01-06T09:00:00Z" }),
    )
    .unwrap();
    let out = k.call("retimeSeries", json!({ "id": id, "from": "2027-01-05T09:00:00Z", "start": "2027-01-05T13:00:00Z", "end": "2027-01-05T14:00:00Z" })).unwrap();
    assert_eq!(
        (out["id"].as_str().unwrap(), &out["recurrence"]),
        (id.as_str(), &json!("FREQ=DAILY;UNTIL=20270107"))
    );
    let view = k.get(&id).unwrap();
    let a = attrs(&view, APPOINTMENT).unwrap();
    assert_eq!(
        (&a["skipped"], &a["revision"], &a["seriesEnd"]),
        (
            &json!(["2027-01-06T13:00:00Z"]),
            &json!(1),
            &json!("2027-01-07T14:00:00Z")
        )
    );
    assert_eq!(
        error_of(k.as_("ben").call("retimeSeries", json!({ "id": id, "from": "2027-01-05T13:00:00Z", "start": "2027-01-05T15:00:00Z", "end": "2027-01-05T16:00:00Z" }))),
        "appointments.not_organizer"
    );
}

#[test]
fn whoever_is_uninvited_is_free_again() {
    let (k, [_, ben, ..]) = office();
    let id = meet(&k, &[&ben], json!({}));
    k.as_("ben")
        .call("respond", json!({ "id": id, "reply": "accepted" }))
        .unwrap();
    k.direct(json!([{ "op": "unlink", "id": id, "end": "attendees", "target": ben }]))
        .unwrap();
    assert_eq!(busy_of(&k, &ben, FROM, TO), json!([]));
    assert!(k.as_("ben").get(&id).is_err());
}

#[test]
fn nobody_hangs_an_appointment_into_a_series_of_someone_else() {
    let (k, [anna, ben, ..]) = office();
    let id = meet(&k, &[&ben], json!({ "recurrence": "FREQ=DAILY" }));
    k.call(
        "skipOccurrence",
        json!({ "id": id, "start": "2027-01-06T09:00:00Z" }),
    )
    .unwrap();
    let room = first(&k.as_(SYSTEM).get(&ben).unwrap(), "ownRoom").unwrap();
    let forged = |start: &str| {
        json!([
            { "op": "create", "ref": "x", "room": room, "types": { APPOINTMENT: { "title": "x", "status": "confirmed", "start": "2027-01-06T12:00:00Z", "end": "2027-01-06T13:00:00Z", "originalStart": start } } },
            link("appointments:Appointment.organizer", "x", &ben),
            link("appointments:Appointment.attendees", "x", &anna),
            link("appointments:Appointment.changedFrom", "x", &id),
        ])
    };
    assert_eq!(
        error_of(k.as_("ben").direct(forged("2027-01-06T09:00:00Z"))),
        "appointments.bad_original"
    );
    assert!(
        k.call(
            "endSeries",
            json!({ "id": id, "from": "2027-01-08T09:00:00Z" })
        )
        .is_ok()
    );
}

#[test]
fn no_line_slips_into_a_calendar_file() {
    let (k, _) = office();
    let id = meet(
        &k,
        &[],
        json!({ "recurrence": "FREQ=WEEKLY;BYDAY=TU,\r\nWE", "title": "a\r\nATTENDEE:x" }),
    );
    let f = k.call("calendarFileData", json!({ "id": id })).unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        f.contains("RRULE:FREQ=WEEKLY;BYDAY=TU,WE\r\n") && f.contains("SUMMARY:a\\nATTENDEE:x\r\n"),
        "{f}"
    );
    for s in [
        "2027-01-12\r\nATTENDEE:mailto:x@example.org",
        "2027-01-12T10:00:00+01:00",
        "2027-01-12",
    ] {
        assert_eq!(
            error_of(k.direct(
                json!([{ "op": "update", "id": id, "types": { APPOINTMENT: { "skipped": [s] } } }])
            )),
            "appointments.bad_time",
            "{s}"
        );
    }
    let r = k.call("schedule", json!({ "title": "x", "firstDay": "2027-01-05", "lastDay": "2027-01-05", "guests": [{ "name": "y", "email": "y@example.org\r\nORGANIZER:urn:x" }] }));
    assert_eq!(error_of(r), "appointments.bad_email");
}

#[test]
fn a_window_far_from_the_start_shows_the_same_as_walking_there() {
    for rule in [
        "FREQ=DAILY;INTERVAL=3",
        "FREQ=WEEKLY;INTERVAL=3;BYDAY=TU,SU",
        "FREQ=MONTHLY;INTERVAL=5;BYDAY=1TU",
        "FREQ=MONTHLY;INTERVAL=2;BYMONTHDAY=5,-1",
        "FREQ=YEARLY;INTERVAL=2",
    ] {
        let r = Rule::parse(rule).unwrap();
        let first: chrono::NaiveDate = "2027-01-05".parse().unwrap();
        let all: Vec<_> = r
            .days(first, first)
            .take_while(|d| d.to_string().as_str() < "2060")
            .collect();
        for near in all
            .iter()
            .flat_map(|d| [d.pred_opt().unwrap(), *d, d.succ_opt().unwrap()])
        {
            let want = all.iter().find(|d| **d >= near);
            let got = r
                .days(first, near)
                .take_while(|d| d.to_string().as_str() < "2060")
                .find(|d| *d >= near);
            assert_eq!(got.as_ref(), want, "{rule} near {near}");
        }
    }
}

#[test]
fn a_series_knows_when_it_is_over() {
    let end = |rule: &str| {
        times(json!({ "start": "2027-01-05T09:00:00Z", "end": "2027-01-05T10:00:00Z", "zone": "Europe/Berlin", "recurrence": rule })).series_end().map(|t| t.to_rfc3339())
    };
    assert_eq!(end("FREQ=DAILY"), None);
    assert_eq!(
        end("FREQ=DAILY;COUNT=3").unwrap(),
        "2027-01-07T10:00:00+00:00"
    );
    assert_eq!(
        end("FREQ=YEARLY;INTERVAL=7;UNTIL=20451231").unwrap(),
        "2041-01-05T10:00:00+00:00"
    );
    assert_eq!(
        end("FREQ=DAILY;UNTIL=99991231").unwrap(),
        "9999-12-31T10:00:00+00:00"
    );
    // too long to walk through: counts as one without an end
    assert_eq!(end("FREQ=DAILY;COUNT=100000"), None);
    // 10 o'clock in summer
    assert_eq!(
        end("FREQ=WEEKLY;UNTIL=20270701T120000").unwrap(),
        "2027-06-29T09:00:00+00:00"
    );
}

#[test]
fn revision_and_the_answer_of_a_guest_are_reserved() {
    let (k, _) = office();
    let id = meet(&k, &[], json!({ "guests": [{ "name": "Mr Yilmaz" }] }));
    let guest = k.ends(&id, "guests", 0, 1).unwrap().remove(0);
    for (x, t, v) in [
        (&id, APPOINTMENT, json!({ "revision": 0 })),
        (&id, APPOINTMENT, json!({ "seriesEnd": null })),
        (&guest, GUEST, json!({ "reply": "accepted" })),
    ] {
        assert_eq!(
            error_of(k.direct(json!([{ "op": "update", "id": x, "types": { t: v } }]))),
            "appointments.field_reserved"
        );
    }
    assert!(
        k.direct(
            json!([{ "op": "update", "id": guest, "types": { GUEST: { "name": "Mr E. Yilmaz" } } }])
        )
        .is_ok()
    );
}

#[test]
fn an_appointment_with_participants_is_cancelled_before_it_is_deleted() {
    let (k, [_, ben, ..]) = office();
    let id = meet(&k, &[&ben], json!({}));
    assert_eq!(
        error_of(k.direct(json!([{ "op": "delete", "id": id }]))),
        "appointments.cancel_first"
    );
    let alone = meet(&k, &[], json!({}));
    assert!(k.direct(json!([{ "op": "delete", "id": alone }])).is_ok());
    k.direct(
        json!([{ "op": "update", "id": id, "types": { APPOINTMENT: { "status": "cancelled" } } }]),
    )
    .unwrap();
    assert_eq!(
        error_of(
            k.as_("ben")
                .call("respond", json!({ "id": id, "reply": "accepted" }))
        ),
        "appointments.cancelled"
    );
    assert!(k.direct(json!([{ "op": "delete", "id": id }])).is_ok());
    // the kernel would let it go
    let over = meet(&k, &[], json!({}));
    k.w.borrow_mut().objects.get_mut(&over).unwrap().frozen = true;
    assert_eq!(
        error_of(k.direct(json!([{ "op": "delete", "id": over }]))),
        "appointments.frozen"
    );
}

#[test]
fn a_calendar_is_shared_and_taken_back() {
    let (k, [anna, ben, carla, _]) = office();
    let id = meet(&k, &[&ben], json!({}));
    let c = k.as_("carla");
    k.call("shareCalendar", json!({ "with": carla })).unwrap();
    assert!(c.get(&id).is_ok());
    let shared = c
        .call(
            "agendaData",
            json!({ "from": FROM, "to": TO, "calendars": [anna] }),
        )
        .unwrap();
    assert_eq!(
        (
            shared["items"][0]["invited"].clone(),
            shared["items"][0]["outstanding"].clone()
        ),
        (json!(false), json!(false))
    );
    // what Ben organizes and Anna is invited to stays hidden
    let bens = k.as_("ben").call("schedule", json!({ "title": "Review talk", "firstDay": "2027-01-05", "lastDay": "2027-01-05", "attendees": [anna] })).unwrap()["id"].as_str().unwrap().to_string();
    assert!(k.get(&bens).is_ok() && c.get(&bens).is_err());
    assert_eq!(
        k.call("unshareCalendar", json!({ "with": carla })).unwrap()["ended"],
        1
    );
    assert!(c.get(&id).is_err());
    assert_eq!(
        error_of(k.call("shareCalendar", json!({ "with": anna }))),
        "appointments.bad_share"
    );
}

#[test]
fn a_calendar_file_carries_the_series() {
    let (k, [_, ben, ..]) = office();
    let id = meet(
        &k,
        &[&ben],
        json!({ "title": "Site; north, \\ hall ".to_string() + &"ä".repeat(60), "recurrence": "FREQ=WEEKLY", "guests": [{ "name": "Y \"Z\"", "email": "y@example.org" }] }),
    );
    k.call(
        "skipOccurrence",
        json!({ "id": id, "start": "2027-01-12T09:00:00Z" }),
    )
    .unwrap();
    let f = k.call("calendarFileData", json!({ "id": id })).unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(f.split("\r\n").all(|l| l.len() <= 75), "{f}");
    let f = f.replace("\r\n ", "");
    for l in [
        "DTSTART;TZID=Europe/Berlin:20270105T100000",
        "RRULE:FREQ=WEEKLY",
        "EXDATE;TZID=Europe/Berlin:20270112T100000",
        "SUMMARY:Site\\; north\\, \\\\ hall ",
        "ATTENDEE;CN=\"Y 'Z'\":mailto:y@example.org",
        "ATTENDEE;CN=\"Ben\":urn:uuid:",
        "STATUS:CONFIRMED",
    ] {
        assert!(f.contains(l), "{l} in {f}");
    }
    let moved = k.call("changeOccurrence", json!({ "id": id, "originalStart": "2027-01-19T09:00:00Z", "start": "2027-01-19T13:00:00Z", "end": "2027-01-19T14:00:00Z" })).unwrap();
    let g = k
        .call("calendarFileData", json!({ "id": moved["id"] }))
        .unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        g.contains(&format!("UID:{id}@i3cm"))
            && g.contains("RECURRENCE-ID;TZID=Europe/Berlin:20270119T100000"),
        "{g}"
    );
    assert!(g.contains("DTSTART:20270119T130000Z"));
}

#[test]
fn a_whole_day_file_names_the_day_after() {
    let (k, _) = office();
    let id = k
        .call(
            "schedule",
            json!({ "title": "Fair", "firstDay": "2027-01-05", "lastDay": "2027-01-06" }),
        )
        .unwrap()["id"]
        .clone();
    let f = k.call("calendarFileData", json!({ "id": id })).unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        f.contains("DTSTART;VALUE=DATE:20270105\r\nDTEND;VALUE=DATE:20270107\r\n"),
        "{f}"
    );
}

#[test]
fn a_series_ends_at_any_day() {
    let (k, [_, ben, ..]) = office();
    let id = meet(&k, &[&ben], json!({ "recurrence": "FREQ=DAILY" }));
    k.call(
        "skipOccurrence",
        json!({ "id": id, "start": "2027-01-07T09:00:00Z" }),
    )
    .unwrap();
    // the first occurrence that falls away is one left out already
    let end = |from: &str| k.call("endSeries", json!({ "id": id, "from": from }));
    assert_eq!(
        end("2027-01-07").unwrap()["recurrence"],
        "FREQ=DAILY;UNTIL=20270106T225959Z"
    );
    // a later end does not bring occurrences back
    assert_eq!(
        end("2027-02-01").unwrap()["recurrence"],
        "FREQ=DAILY;UNTIL=20270106T225959Z"
    );
    assert_eq!(error_of(end("2027-01-05")), "appointments.nothing_left");
    assert_eq!(error_of(end("soon")), "appointments.nothing_left");
    let one = meet(&k, &[], json!({}));
    assert_eq!(
        error_of(k.call("endSeries", json!({ "id": one, "from": "2027-02-01" }))),
        "appointments.no_series"
    );
    let days = k.call("schedule", json!({ "title": "x", "firstDay": "2027-01-05", "lastDay": "2027-01-05", "recurrence": "FREQ=WEEKLY" })).unwrap()["id"].clone();
    assert_eq!(
        k.call("endSeries", json!({ "id": days, "from": "2027-02-01" }))
            .unwrap()["recurrence"],
        "FREQ=WEEKLY;UNTIL=20270131"
    );
}

#[test]
fn a_series_may_begin_in_the_hour_that_exists_twice() {
    // the second 2:30 of the night
    let t = times(
        json!({ "start": "2026-10-25T01:30:00Z", "end": "2026-10-25T02:00:00Z", "zone": "Europe/Berlin", "recurrence": "FREQ=DAILY" }),
    );
    assert_eq!(
        starts(&t, "2026-10-24T00:00:00Z", "2026-10-27T00:00:00Z"),
        ["2026-10-25T01:30:00Z", "2026-10-26T01:30:00Z"]
    );
}

#[test]
fn an_appointment_nobody_can_read_hides_no_busy_times() {
    let (k, [anna, ben, ..]) = office();
    let broken = meet(&k, &[&ben], json!({}));
    meet(&k, &[], json!({}));
    k.w.borrow_mut()
        .objects
        .get_mut(&broken)
        .unwrap()
        .types
        .get_mut(APPOINTMENT)
        .unwrap()
        .insert("zone".into(), json!("Gone/Zone"));
    assert_eq!(busy_of(&k, &anna, FROM, TO).as_array().unwrap().len(), 1);
    assert!(
        k.call("agendaData", json!({ "from": FROM, "to": TO }))
            .is_ok()
    );
}

#[test]
fn whoever_moves_an_appointment_asks_who_is_busy_apart_from_it() {
    let (k, [_, ben, carla, _]) = office();
    let id = meet(&k, &[&ben], json!({}));
    let ask = |who: &str, calendar: &str| {
        k.as_(who).call(
            "busyData",
            json!({ "calendars": [calendar], "from": FROM, "to": TO, "except": id }),
        )
    };
    assert_eq!(
        ask("anna", &ben).unwrap()["calendars"][0]["busy"],
        json!([])
    );
    // an invited person would learn from the difference who else takes part
    assert_eq!(error_of(ask("ben", &carla)), "appointments.not_organizer");
    assert_eq!(error_of(ask("carla", &ben)), "object.not_found");
    let odd = json!({ "calendars": [ben], "from": FROM, "to": TO, "except": [id] });
    assert_eq!(
        error_of(k.call("busyData", odd)),
        "appointments.missing_param"
    );
}

#[test]
fn an_appointment_tells_who_is_invited_and_what_they_answered() {
    let (k, [_, ben, carla, club]) = office();
    let id = meet(
        &k,
        &[&ben, &club],
        json!({ "guests": [{ "name": "Mr Yilmaz" }] }),
    );
    for (who, reply) in [("ben", "declined"), ("carla", "accepted")] {
        k.as_(who)
            .call("respond", json!({ "id": id, "reply": reply }))
            .unwrap();
    }
    let read = |who: &str| k.as_(who).call("appointmentData", json!({ "id": id }));
    let d = read("anna").unwrap();
    assert_eq!(
        d["attendees"],
        json!([
            { "calendar": ben, "name": "Ben", "group": false, "reply": "declined" },
            { "calendar": club, "name": "Club", "group": true, "reply": null },
        ])
    );
    assert_eq!(
        d["throughGroups"],
        json!([{ "calendar": carla, "name": "Carla", "group": false, "reply": "accepted" }])
    );
    let guest = k.ends(&id, "guests", 0, 1).unwrap().remove(0);
    assert_eq!(
        d["guests"],
        json!([{ "id": guest, "name": "Mr Yilmaz", "email": null, "reply": null }])
    );
    // the room for a further guest is told only to whoever may create one there
    assert!(d["room"].is_string());
    assert_eq!(read("ben").unwrap()["room"], Value::Null);
    assert_eq!(
        (
            d["mayChange"].clone(),
            read("ben").unwrap()["mayChange"].clone()
        ),
        (json!(true), json!(false))
    );
    // a new time makes the answers outstanding here as well
    k.call(
        "busyData",
        json!({ "calendars": [ben], "from": FROM, "to": TO }),
    )
    .unwrap();
    k.direct(json!([{ "op": "update", "id": id, "types": { APPOINTMENT: { "start": "2027-01-05T08:00:00Z" } } }]))
        .unwrap();
    assert_eq!(read("anna").unwrap()["throughGroups"], json!([]));
}

#[test]
fn an_attached_task_keeps_nobody_from_changing_the_appointment() {
    let (k, [_, ben, ..]) = office();
    let id = meet(&k, &[&ben], json!({ "recurrence": "FREQ=DAILY;COUNT=5" }));
    k.w.borrow_mut()
        .objects
        .get_mut(&id)
        .unwrap()
        .types
        .insert("tasks:Task".into(), Default::default());
    let d = k.call("appointmentData", json!({ "id": id })).unwrap();
    assert_eq!(d["mayChange"], json!(true));
    assert!(d["room"].is_string());
    let skip = |who: &str, day: &str| {
        k.as_(who).call(
            "skipOccurrence",
            json!({ "id": id, "start": format!("2027-01-{day}T09:00:00Z") }),
        )
    };
    skip("anna", "07").unwrap();
    assert_eq!(error_of(skip("ben", "08")), "appointments.not_organizer");
    k.w.borrow_mut().objects.get_mut(&id).unwrap().frozen = true;
    let d = k
        .as_("anna")
        .call("appointmentData", json!({ "id": id }))
        .unwrap();
    assert_eq!(d["mayChange"], json!(false));
}

#[test]
fn guests_added_later_count_for_the_limit() {
    let (k, _) = office();
    let id = meet(&k, &[], json!({}));
    let room = k.call("appointmentData", json!({ "id": id })).unwrap()["room"].clone();
    let add = |n: usize| {
        let mut ops = vec![
            json!({ "op": "update", "id": id, "types": { APPOINTMENT: { "location": "Hall" } } }),
        ];
        for i in 0..n {
            let g = format!("guest{i}");
            ops.push(json!({ "op": "create", "ref": g, "room": room, "types": { GUEST: { "name": "Y" } } }));
            ops.push(json!({ "op": "link", "reference": "appointments:Guest.visit", "from": g, "to": id }));
        }
        k.direct(Value::Array(ops))
    };
    assert_eq!(error_of(add(201)), "appointments.too_many_attendees");
    add(200).unwrap();
}

#[test]
fn a_series_names_its_moved_occurrences_that_stand() {
    let (k, [_, ben, ..]) = office();
    let id = meet(&k, &[&ben], json!({ "recurrence": "FREQ=DAILY;COUNT=5" }));
    let moved = k.call("changeOccurrence", json!({ "id": id, "originalStart": "2027-01-07T09:00:00Z", "start": "2027-01-07T13:00:00Z", "end": "2027-01-07T14:00:00Z" })).unwrap()["id"].clone();
    let of = || k.call("appointmentData", json!({ "id": id })).unwrap()["moved"].clone();
    assert_eq!(
        of(),
        json!([{ "id": moved, "title": "Site meeting", "location": null, "attendees": [ben], "guests": [] }])
    );
    k.direct(json!([{ "op": "update", "id": moved, "types": { APPOINTMENT: { "status": "cancelled" } } }]))
        .unwrap();
    assert_eq!(of(), json!([]));
}

#[test]
fn the_settings_tell_whom_a_calendar_is_shared_with() {
    let (k, [anna, _, carla, _]) = office();
    let of = |who: &str| k.as_(who).call("settingsData", json!({})).unwrap();
    assert_eq!(
        of("anna"),
        json!({ "calendar": anna, "sharedWith": [], "groupsWithout": [],
            "reminder": { "minutes": null, "problem": null, "ready": false, "address": false } })
    );
    k.call("shareCalendar", json!({ "with": carla })).unwrap();
    assert_eq!(
        of("anna")["sharedWith"],
        json!([{ "calendar": carla, "name": "Carla" }])
    );
    // Carla shares nothing herself and opens no calendars for others
    assert_eq!(
        (
            of("carla")["sharedWith"].clone(),
            of("carla")["groupsWithout"].clone()
        ),
        (json!([]), Value::Null)
    );
    let fresh = K::new();
    assert_eq!(
        fresh.call("settingsData", json!({})).unwrap(),
        json!({ "calendar": null, "sharedWith": [], "groupsWithout": [{ "id": "club", "name": "Club" }],
            "reminder": { "minutes": null, "problem": null, "ready": false, "address": false } })
    );
}

fn at(day: &str) -> Value {
    json!({ "start": format!("{day}T09:00:00Z"), "end": format!("{day}T10:00:00Z") })
}

fn series(day: &str, rule: &str) -> Value {
    let mut v = at(day);
    v["recurrence"] = json!(rule);
    v
}

#[test]
fn only_the_schedule_freezes() {
    let (k, _) = office();
    let r = k.call("freezePast", json!({}));
    assert_eq!(error_of(r), "appointments.module_only");
}

fn freeze_past(k: &K) -> Value {
    k.as_(SYSTEM).call("freezePast", json!({})).unwrap()
}

fn frozen<const N: usize>(k: &K, ids: [&String; N]) -> [bool; N] {
    ids.map(|x| k.w.borrow().objects[x].frozen)
}

// now is 24 December 2026, 90 days before is 25 September

#[test]
fn what_is_long_over_is_frozen_once() {
    let (k, [_, ben, ..]) = office();
    let old = meet(&k, &[&ben], at("2026-09-25"));
    let young = meet(&k, &[&ben], at("2026-09-26"));
    let held = meet(&k, &[], at("2026-01-05"));
    k.w.borrow_mut().objects.get_mut(&held).unwrap().held = true;
    let late = meet(&k, &[], at("2026-01-05"));
    k.w.borrow_mut().objects.get_mut(&late).unwrap().fresh = true;
    let over = meet(&k, &[], series("2026-01-05", "FREQ=DAILY;COUNT=3"));
    let runs = meet(&k, &[&ben], series("2026-01-05", "FREQ=DAILY"));
    let whole = |d: &str| {
        let p = json!({ "title": "x", "firstDay": d, "lastDay": d });
        k.call("schedule", p).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let (day, next_day) = (whole("2026-09-24"), whole("2026-09-25"));

    assert_eq!(freeze_past(&k), json!({ "frozen": 3, "more": false }));
    assert_eq!(frozen(&k, [&old, &over, &day]), [true; 3]);
    assert_eq!(
        frozen(&k, [&young, &held, &late, &runs, &next_day]),
        [false; 5]
    );
    assert_eq!(freeze_past(&k)["frozen"], 0);

    // it stays readable, and says that it cannot be changed
    let d = k.call("appointmentData", json!({ "id": old })).unwrap();
    assert_eq!(
        [&d["frozen"], &d["mayChange"], &d["room"]],
        [&json!(true), &json!(false), &Value::Null]
    );
    let ben = k.as_("ben");
    let r = ben.call("respond", json!({ "id": old, "reply": "accepted" }));
    assert_eq!(error_of(r), "appointments.frozen");
    let w = json!({ "from": "2026-09-25T00:00:00Z", "to": "2026-09-26T00:00:00Z" });
    let items = ben.call("agendaData", w).unwrap()["items"].clone();
    let i = items
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == old.as_str())
        .unwrap();
    assert_eq!(
        [&i["frozen"], &i["outstanding"]],
        [&json!(true), &json!(false)]
    );
    let r = k.call(
        "skipOccurrence",
        json!({ "id": over, "start": "2026-01-06T09:00:00Z" }),
    );
    assert_eq!(error_of(r), "appointments.frozen");
}

#[test]
fn a_moved_occurrence_is_frozen_after_its_series() {
    let (k, _) = office();
    let move_one = |id: &str| {
        let p = json!({ "id": id, "originalStart": "2026-01-06T09:00:00Z", "start": "2026-01-06T13:00:00Z", "end": "2026-01-06T14:00:00Z" });
        k.call("changeOccurrence", p).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let (over, runs) = (
        meet(&k, &[], series("2026-01-05", "FREQ=DAILY;COUNT=3")),
        meet(&k, &[], series("2026-01-05", "FREQ=DAILY")),
    );
    let (of_over, of_runs) = (move_one(&over), move_one(&runs));
    freeze_past(&k);
    freeze_past(&k);
    assert_eq!(
        frozen(&k, [&over, &of_over, &runs, &of_runs]),
        [true, true, false, false]
    );
}

#[test]
fn a_time_moved_into_the_past_can_be_put_right() {
    let (k, _) = office();
    let runs = meet(&k, &[], series("2026-01-05", "FREQ=DAILY"));
    k.call("endSeries", json!({ "id": runs, "from": "2026-01-08" }))
        .unwrap();
    let slip = meet(&k, &[], at("2027-01-05"));
    k.direct(json!([{ "op": "update", "id": slip, "types": { APPOINTMENT: at("2026-01-05") } }]))
        .unwrap();
    assert_eq!(freeze_past(&k)["frozen"], 0);
    let long_ago = json!("2026-09-01T00:00:00Z");
    for id in [&runs, &slip] {
        let mut w = k.w.borrow_mut();
        let a = w
            .objects
            .get_mut(id)
            .unwrap()
            .types
            .get_mut(APPOINTMENT)
            .unwrap();
        assert_eq!(a["timeChangedAt"], "2026-12-24T12:00:00Z");
        a.insert("timeChangedAt".into(), long_ago.clone());
    }
    assert_eq!(freeze_past(&k)["frozen"], 2);
}

#[test]
fn the_configuration_says_when_to_freeze() {
    let (k, _) = office();
    meet(&k, &[], at("2026-11-20"));
    let set = |days: i64| {
        let c = json!({ "freezeAfterDays": days })
            .as_object()
            .unwrap()
            .clone();
        let o = Obj {
            types: [(CONFIG.to_string(), c)].into(),
            ..Default::default()
        };
        k.w.borrow_mut().objects.insert("config".into(), o);
        freeze_past(&k)
    };
    assert_eq!(set(0), json!({ "frozen": 0, "off": true }));
    assert_eq!(set(i64::MAX)["frozen"], 0);
    assert_eq!(set(35)["frozen"], 0);
    assert_eq!(set(33)["frozen"], 1);
    let write = |v: Value| {
        run(
            &k,
            "guardConfig",
            &json!({ "op": { "types": { CONFIG: { "freezeAfterDays": v } } } }),
        )
    };
    for good in [json!(0), json!(30), json!(36500), Value::Null] {
        assert!(write(good).is_ok());
    }
    for bad in [json!(-1), json!(1), json!(29), json!(36501)] {
        assert_eq!(error_of(write(bad)), "appointments.bad_days");
    }
}

#[test]
fn a_run_freezes_a_portion() {
    let (k, _) = office();
    // each weighs 101
    let guests: Vec<Value> = (0..100)
        .map(|n| json!({ "name": format!("G{n}") }))
        .collect();
    for _ in 0..5 {
        let mut p = at("2026-01-05");
        p["guests"] = json!(guests);
        meet(&k, &[], p);
    }
    assert_eq!(freeze_past(&k), json!({ "frozen": 4, "more": true }));
    assert_eq!(freeze_past(&k), json!({ "frozen": 1, "more": false }));
}

#[test]
fn an_occurrence_frozen_before_its_series_stands_in_nobodys_way() {
    let (k, _) = office();
    let runs = meet(&k, &[], series("2027-01-05", "FREQ=DAILY"));
    let p = json!({ "id": runs, "originalStart": "2027-01-08T09:00:00Z", "start": "2027-01-08T13:00:00Z", "end": "2027-01-08T14:00:00Z" });
    let moved = k.call("changeOccurrence", p).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    k.w.borrow_mut().objects.get_mut(&moved).unwrap().frozen = true;
    let d = k.call("appointmentData", json!({ "id": runs })).unwrap();
    assert_eq!(d["moved"], json!([]));
    let r = k
        .call("endSeries", json!({ "id": runs, "from": "2027-01-07" }))
        .unwrap();
    assert_eq!(r["cancelled"], 0);
}

// --- reminders; now is 24 December 2026, 12:00 UTC, 13:00 in Berlin

/// Gives accounts an address and sets up the mailbox.
fn with_mail(k: &K) {
    let mut w = k.w.borrow_mut();
    for p in ["anna", "ben", "carla"] {
        let a = json!({ "login": p, "email": format!("{p}@example.org") });
        let types = &mut w.objects.get_mut(p).unwrap().types;
        types.insert("base:Account".into(), a.as_object().unwrap().clone());
    }
    let config = json!({ "reminderMailbox": "box" });
    let of = |t: &str, v: &Value| -> BTreeMap<String, Map<String, Value>> {
        [(t.to_string(), v.as_object().unwrap().clone())].into()
    };
    w.objects.insert(
        "config".into(),
        Obj {
            types: of(CONFIG, &config),
            ..Default::default()
        },
    );
    w.objects.insert(
        "box".into(),
        Obj {
            types: of(
                "mail:Mailbox",
                &json!({ "account": "reminders@example.org", "smtpServer": "smtp.example.org:465" }),
            ),
            links: vec![("mail:Mailbox.room".into(), "r-mail".into())],
            ..Default::default()
        },
    );
}

fn remind(k: &K, who: &str, minutes: i64) {
    let p = json!({ "minutes": minutes, "language": "de-DE" });
    k.as_(who).call("setReminder", p).unwrap();
}

/// Runs the schedule: (what it answers, [recipient, subject] of each mail).
fn run_due(k: &K) -> (Value, Vec<(String, String)>) {
    let out = k.as_(SYSTEM).call("remindDue", json!({})).unwrap();
    let mails = std::mem::take(&mut k.w.borrow_mut().mails);
    let s = |v: &Value| v.as_str().unwrap().to_string();
    let mails = mails
        .iter()
        .map(|m| (s(&m["to"][0]), s(&m["subject"])))
        .collect();
    (out, mails)
}

fn from_to(start: &str, end: &str) -> Value {
    json!({ "start": format!("2026-12-24T{start}:00Z"), "end": format!("2026-12-24T{end}:00Z") })
}

#[test]
fn whoever_takes_part_is_reminded_once() {
    let (k, [_, ben, _, club]) = office();
    with_mail(&k);
    for p in ["anna", "ben", "carla"] {
        remind(&k, p, 30);
    }
    let id = meet(&k, &[&ben, &club], from_to("12:34", "13:00"));
    meet(&k, &[], from_to("12:35", "13:00"));
    meet(&k, &[], from_to("11:00", "13:00"));
    // carla is invited through the club only and has not said anything
    let (out, mails) = run_due(&k);
    assert_eq!(out, json!({ "sent": 2, "failed": 0, "more": false }));
    let subject = "Erinnerung: Site meeting, Do 24.12.2026, 13:34".to_string();
    assert_eq!(
        mails,
        [
            ("anna@example.org".to_string(), subject.clone()),
            ("ben@example.org".to_string(), subject.clone())
        ]
    );
    assert_eq!(run_due(&k).0["sent"], 0);
    let answer = |who: &str, reply: &str| {
        k.as_(who)
            .call("respond", json!({ "id": id, "reply": reply }))
            .unwrap();
    };
    answer("carla", "accepted");
    assert_eq!(run_due(&k).1, [("carla@example.org".to_string(), subject)]);

    // an end moved later is no news, a new start is, but not to whoever declined
    let t = json!({ "end": "2026-12-24T14:00:00Z" });
    k.direct(json!([{ "op": "update", "id": id, "types": { APPOINTMENT: t } }]))
        .unwrap();
    assert_eq!(run_due(&k).0["sent"], 0);
    let t = from_to("12:20", "13:00");
    k.direct(json!([{ "op": "update", "id": id, "types": { APPOINTMENT: t } }]))
        .unwrap();
    answer("ben", "declined");
    let (_, mails) = run_due(&k);
    assert_eq!(mails.len(), 1);
    assert!(mails[0].0.starts_with("anna") && mails[0].1.ends_with("13:20"));
}

#[test]
fn several_that_are_due_come_in_one_mail() {
    let (k, _) = office();
    with_mail(&k);
    remind(&k, "anna", 2880);
    let mut a = from_to("14:00", "15:00");
    a["title"] = json!("Talk\nBcc: x@example.org");
    a["location"] = json!("Hall");
    meet(&k, &[], a);
    let p = json!({ "title": "Fair", "firstDay": "2026-12-26", "lastDay": "2026-12-27" });
    k.call("schedule", p).unwrap();
    meet(&k, &[], from_to("16:00", "17:00"));
    k.as_(SYSTEM).call("remindDue", json!({})).unwrap();
    let mails = std::mem::take(&mut k.w.borrow_mut().mails);
    assert_eq!(mails.len(), 1);
    assert_eq!(mails[0]["subject"], "Erinnerung: 3 Termine");
    let body = mails[0]["parts"]["text"].as_str().unwrap();
    assert!(
        body.starts_with(
            "Talk Bcc: x@example.org\nDo 24.12.2026, 15:00 – 16:00 (CET)\nOrt: Hall\n\n"
        ),
        "{body}"
    );
    assert!(
        body.contains("Fair\nSa 26.12.2026 – So 27.12.2026\n"),
        "{body}"
    );
}

#[test]
fn whole_days_count_from_the_morning() {
    let (k, _) = office();
    with_mail(&k);
    // 8:00 in Berlin on the 25th is 19 hours away
    let p = json!({ "title": "Fair", "firstDay": "2026-12-25", "lastDay": "2026-12-25" });
    k.call("schedule", p).unwrap();
    remind(&k, "anna", 18 * 60 + 55);
    assert_eq!(run_due(&k).0["sent"], 0);
    remind(&k, "anna", 18 * 60 + 56);
    assert_eq!(run_due(&k).0["sent"], 1);
}

#[test]
fn a_series_reminds_of_each_occurrence_and_forgets_what_is_over() {
    let (k, _) = office();
    with_mail(&k);
    remind(&k, "anna", 2880);
    let mut p = from_to("12:30", "13:00");
    p["recurrence"] = json!("FREQ=DAILY");
    meet(&k, &[], p);
    assert_eq!(run_due(&k).1[0].1, "Erinnerung: 2 Termine");
    let kept = || {
        let w = k.w.borrow();
        let r = w.objects.values().find(|o| o.types.contains_key(REMINDER));
        r.unwrap().types[REMINDER]["sent"].as_array().unwrap().len()
    };
    assert_eq!(kept(), 2);
    let id = |w: &World| {
        let r = w
            .objects
            .iter()
            .find(|(_, o)| o.types.contains_key(REMINDER));
        r.unwrap().0.clone()
    };
    let r = id(&k.w.borrow());
    let old = json!(["x 0 2026-12-24T11:00:00Z", "x 0 2026-12-24"]);
    k.w.borrow_mut()
        .objects
        .get_mut(&r)
        .unwrap()
        .types
        .get_mut(REMINDER)
        .unwrap()
        .insert("sent".into(), old);
    run_due(&k);
    assert_eq!(kept(), 2);
}

#[test]
fn an_address_that_is_refused_stops_nobody_else() {
    let (k, [_, ben, ..]) = office();
    with_mail(&k);
    let account = |who: &str, key: &str, v: Value| {
        let mut w = k.w.borrow_mut();
        let types = &mut w.objects.get_mut(who).unwrap().types;
        types.get_mut("base:Account").unwrap().insert(key.into(), v);
    };
    account("anna", "email", json!("nowhere"));
    remind(&k, "anna", 60);
    remind(&k, "ben", 60);
    meet(&k, &[&ben], from_to("12:30", "13:00"));
    let state = || k.call("settingsData", json!({})).unwrap()["reminder"].clone();
    assert_eq!(
        run_due(&k).0,
        json!({ "sent": 1, "failed": 1, "more": false })
    );
    assert_eq!(run_due(&k).0["failed"], 0);
    assert_eq!(
        state(),
        json!({ "minutes": 60, "problem": "mail.bad_address", "ready": true, "address": true })
    );
    account("anna", "deactivated", json!(true));
    meet(&k, &[], from_to("12:40", "13:00"));
    assert_eq!(
        run_due(&k).0,
        json!({ "sent": 0, "failed": 0, "more": false })
    );
    // back again, with an address that works: what was not told yet is told
    account("anna", "deactivated", json!(false));
    account("anna", "email", json!("anna@example.org"));
    assert_eq!(run_due(&k).0["sent"], 1);
    assert_eq!(state()["problem"], Value::Null);
}

#[test]
fn without_a_mailbox_that_sends_nothing_is_noted() {
    let (k, _) = office();
    remind(&k, "anna", 60);
    meet(&k, &[], from_to("12:30", "13:00"));
    let problem = || {
        let (out, mails) = run_due(&k);
        assert!(mails.is_empty());
        let shown = k.call("settingsData", json!({})).unwrap()["reminder"]["ready"].clone();
        assert_eq!(shown, out["problem"].is_null());
        out["problem"].clone()
    };
    assert_eq!(problem(), "off");
    with_mail(&k);
    let good = k.w.borrow_mut().objects.remove("box").unwrap();
    assert_eq!(problem(), "mailbox");
    let with = |change: &dyn Fn(&mut Obj)| {
        let mut o = good.clone();
        change(&mut o);
        k.w.borrow_mut().objects.insert("box".into(), o);
        problem()
    };
    let set = |o: &mut Obj, key: &str, v: Value| {
        o.types
            .get_mut("mail:Mailbox")
            .unwrap()
            .insert(key.into(), v);
    };
    assert_eq!(with(&|o| o.links[0].1 = "r-other".into()), "right");
    assert_eq!(with(&|o| set(o, "smtpServer", Value::Null)), "smtp");
    assert_eq!(with(&|o| set(o, "account", json!("login"))), "sender");
    assert_eq!(
        with(&|o| set(o, "sendFrom", json!("Office <a@example.org>"))),
        "sender"
    );
    // nothing was noted, so it is told once the mailbox works
    k.w.borrow_mut().objects.insert("box".into(), good);
    assert_eq!(run_due(&k).0["sent"], 1);
}

#[test]
fn whoever_leaves_a_group_hears_no_more_of_its_appointments() {
    let (k, [.., club]) = office();
    with_mail(&k);
    remind(&k, "carla", 60);
    let mut p = from_to("12:30", "13:00");
    p["recurrence"] = json!("FREQ=DAILY");
    let id = meet(&k, &[&club], p);
    let p = json!({ "id": id, "reply": "tentative" });
    k.as_("carla").call("respond", p).unwrap();
    // also through a group within the group
    let staff = json!({ "name": "Staff" }).as_object().unwrap().clone();
    let staff = Obj {
        types: [("base:Group".to_string(), staff)].into(),
        ..Default::default()
    };
    let to = |who: &str, group: &str| Obj {
        types: [("base:GroupMembership".to_string(), Map::new())].into(),
        links: vec![
            ("base:GroupMembership.member".into(), who.into()),
            ("base:GroupMembership.group".into(), group.into()),
        ],
        ..Default::default()
    };
    k.w.borrow_mut().objects.remove("member");
    assert_eq!(run_due(&k).0["sent"], 0);
    let put = |id: &str, o: Obj| drop(k.w.borrow_mut().objects.insert(id.into(), o));
    put("staff", staff);
    put("m1", to("carla", "staff"));
    assert_eq!(run_due(&k).0["sent"], 0);
    put("m2", to("staff", "club"));
    put("m3", to("club", "staff"));
    assert_eq!(run_due(&k).0["sent"], 1);
}

#[test]
fn only_the_schedule_sends_and_long_texts_are_cut() {
    let (k, _) = office();
    with_mail(&k);
    remind(&k, "anna", 60);
    let mut p = from_to("12:30", "13:00");
    p["title"] = json!("ü".repeat(100_000));
    p["location"] = json!("x".repeat(100_000));
    meet(&k, &[], p);
    let r = k.call("remindDue", json!({}));
    assert_eq!(error_of(r), "appointments.module_only");
    k.as_(SYSTEM).call("remindDue", json!({})).unwrap();
    let mails = std::mem::take(&mut k.w.borrow_mut().mails);
    assert!(mails[0].to_string().len() < 2000);
    assert!(mails[0]["subject"].as_str().unwrap().contains("ü…, Do"));
}

#[test]
fn a_reminder_is_set_changed_and_ended() {
    let (k, _) = office();
    for bad in [json!(4), json!(10081), json!("15"), json!(1.5)] {
        let r = k.call("setReminder", json!({ "minutes": bad }));
        assert_eq!(error_of(r), "appointments.bad_minutes");
    }
    let minutes = || k.call("settingsData", json!({})).unwrap()["reminder"]["minutes"].clone();
    remind(&k, "anna", 15);
    remind(&k, "anna", 60);
    assert_eq!(minutes(), 60);
    k.call("setReminder", json!({})).unwrap();
    k.call("setReminder", json!({})).unwrap();
    assert_eq!(minutes(), Value::Null);
}

#[test]
fn runs_that_end_early_reach_everyone_together() {
    let (k, _) = office();
    with_mail(&k);
    k.w.borrow_mut().page = 1;
    remind(&k, "anna", 600);
    for _ in 0..12 {
        meet(&k, &[], from_to("20:00", "21:00"));
    }
    k.w.borrow_mut().slow = 1;
    let told = || {
        let w = k.w.borrow();
        let r = w.objects.values().find(|o| o.types.contains_key(REMINDER));
        let sent = r.unwrap().types[REMINDER].get("sent");
        sent.map_or(0, |s| s.as_array().unwrap().len())
    };
    // a run reads three of twelve
    let mut last = 0;
    for minute in 0..10 {
        k.w.borrow_mut().clock = minute * 60;
        assert_eq!(run_due(&k).0["more"], true);
        assert!(told() - last <= 3);
        last = told();
    }
    assert_eq!(last, 12);
}

#[test]
fn a_page_that_took_long_is_used_all_the_same() {
    let (k, _) = office();
    with_mail(&k);
    remind(&k, "anna", 60);
    meet(&k, &[], from_to("12:30", "13:00"));
    // longer than reading and working out may take together
    k.w.borrow_mut().slow = 4;
    k.w.borrow_mut().before = 3;
    assert_eq!(run_due(&k).0["sent"], 1);
}

#[test]
fn a_batch_is_filled_past_accounts_without_an_address() {
    let (k, _) = office();
    with_mail(&k);
    let mut calendars = vec![];
    for n in 0..14 {
        let who = format!("p{n:02}");
        let mut a = json!({ "login": who });
        if n % 2 == 1 {
            a["email"] = json!(format!("{who}@example.org"));
        }
        let person = json!({ "firstName": who }).as_object().unwrap().clone();
        let types = [
            ("base:Person".to_string(), person),
            ("base:Account".to_string(), a.as_object().unwrap().clone()),
        ];
        let o = Obj {
            types: types.into(),
            ..Default::default()
        };
        k.w.borrow_mut().objects.insert(who.clone(), o);
        let c = k.as_(&who).call("openCalendar", json!({})).unwrap();
        calendars.push(c["calendar"].as_str().unwrap().to_string());
        remind(&k, &who, 60);
    }
    let all: Vec<&str> = calendars.iter().map(String::as_str).collect();
    meet(&k, &all, from_to("12:30", "13:00"));
    let (out, mails) = run_due(&k);
    assert_eq!(out, json!({ "sent": 7, "failed": 0, "more": false }));
    assert_eq!(mails.len(), 7);
}
