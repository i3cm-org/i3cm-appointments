// Tests of the calendar page with the frame's minimal DOM and a fake api (no browser):
//   I3CM_FRAME_UI=<kernel>/ui TZ=Europe/Berlin node --experimental-strip-types --import ./test/ui/frame-hook.mjs --test test/ui/*.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import path from "node:path";
import { pathToFileURL } from "node:url";

const ui = process.env.I3CM_FRAME_UI;
if (!ui) throw new Error("set I3CM_FRAME_UI to the frame's ui/ directory");
const { installDom, settle } = await import(pathToFileURL(path.join(ui, "lib", "testing.js")).href);
installDom();
const { busyDuring, byDay, change, clashes, copyOf, daysOf, draftOf, exists, guestOf, isFirst, keepLength, op, range, request, shift } = await import("../../i3cm/ui/calendar-model.ts");

const item = (x) => ({ id: "a", title: "Site meeting", status: "confirmed", series: false, organizes: false, invited: true, outstanding: true, reply: null, occurrence: "", ...x });

test("ranges are whole weeks, also over a change of summer time", () => {
  assert.deepEqual(range("week", new Date(2027, 2, 28)).days, ["2027-03-22", "2027-03-23", "2027-03-24", "2027-03-25", "2027-03-26", "2027-03-27", "2027-03-28"]);
  const m = range("month", new Date(2027, 1, 15)).days;
  assert.deepEqual([m[0], m.at(-1), m.length], ["2027-02-01", "2027-02-28", 28]);
  assert.equal(shift("month", new Date(2027, 0, 31), 1).getMonth(), 1);
});

test("an occurrence stands on every day it touches", () => {
  assert.deepEqual(daysOf({ start: "2027-01-05T22:00:00Z", end: "2027-01-05T23:00:00Z" }), ["2027-01-05", "2027-01-05"]);
  const days = ["2027-01-04", "2027-01-05", "2027-01-06"];
  const m = byDay([item({ id: "t", start: "2027-01-05T09:00:00Z", end: "2027-01-05T10:00:00Z" }), item({ id: "d", firstDay: "2027-01-05", lastDay: "2027-01-09" })], days);
  assert.deepEqual(days.map((d) => m.get(d).map((i) => i.id)), [[], ["d", "t"], ["d"]]);
});

test("a draft becomes a request, or nothing", () => {
  const d = { title: " Talk ", day: "2027-07-01", from: "10:00", until: "11:00", allDay: false, location: "", last: "", repeat: "WEEKLY", attendees: ["b"], guests: [] };
  assert.deepEqual(request(d, "Europe/Berlin"), { title: "Talk", attendees: ["b"], start: "2027-07-01T08:00:00.000Z", end: "2027-07-01T09:00:00.000Z", zone: "Europe/Berlin", recurrence: "FREQ=WEEKLY" });
  assert.deepEqual(request({ ...d, allDay: true, repeat: "" }, "x"), { title: "Talk", attendees: ["b"], firstDay: "2027-07-01", lastDay: "2027-07-01" });
  for (const bad of [{ title: " " }, { until: "09:00" }, { day: "" }]) assert.equal(request({ ...d, ...bad }, "x"), null);
});

test("an hour that summer time leaves out is told apart from a wrong order", () => {
  const d = { title: "x", day: "2027-03-28", from: "02:30", until: "03:00", allDay: false, location: "", last: "", repeat: "", attendees: [], guests: [] };
  assert.deepEqual([exists(d), request(d, "x")], [false, null]);
  assert.equal(exists({ ...d, from: "03:00", until: "04:00" }), true);
  assert.equal(exists({ ...d, allDay: true }), true);
});

test("busy times are asked for in portions, for everyone", async () => {
  const asked = [];
  const api = async (_, init) => {
    const b = JSON.parse(init.body);
    asked.push(b.calendars.length);
    return { json: async () => ({ calendars: b.calendars.map((c) => ({ calendar: c, busy: c === "c59" ? [{ start: b.from, end: b.to }] : [] })) }) };
  };
  const d = { title: "", day: "2027-01-05", from: "10:00", until: "11:00", allDay: false, location: "", last: "", repeat: "", attendees: Array.from({ length: 60 }, (_, i) => `c${i}`), guests: [] };
  assert.deepEqual([await busyDuring(api, d), asked], [["c59"], [50, 10]]);
});

test("busy times clash only when they overlap", () => {
  const p = { start: "2027-01-05T09:00:00.000Z", end: "2027-01-05T10:00:00.000Z" };
  const of = (...busy) => clashes(p, [{ calendar: "c", busy }]);
  assert.deepEqual(of({ start: "2027-01-05T08:00:00Z", end: "2027-01-05T09:00:00Z" }), []);
  assert.deepEqual(of({ start: "2027-01-05T09:59:00Z", end: "2027-01-05T12:00:00Z" }), ["c"]);
  assert.deepEqual(of({ firstDay: "2027-01-05", lastDay: "2027-01-05" }), ["c"]);
  assert.deepEqual(of({ firstDay: "2027-01-06", lastDay: "2027-01-06" }), []);
});

const reminder = { minutes: null, problem: null, ready: true, address: true };

async function setup(ops) {
  const { translator, ApiError } = await import("@i3cm/ui");
  const { CalendarElement } = await import("../../i3cm/ui/calendar.ts");
  if (!customElements.get("appointments-calendar")) customElements.define("appointments-calendar", CalendarElement);
  const c = document.connect(document.createElement("appointments-calendar"));
  c.anchor = new Date(2027, 0, 5);
  const calls = [];
  const api = async (p, init = {}) => {
    const name = p.includes("tasks%3ATask") ? "tasks" : p.split("?")[0].split("/").at(-1);
    const body = init.body ? JSON.parse(init.body) : undefined;
    calls.push([name, body ?? new URLSearchParams(p.split("?")[1]).get("where")]);
    const r = await (ops[name] ?? (name === "tasks" ? () => [] : undefined))?.(body);
    if (r === undefined) throw new ApiError(404, { error_id: "x", description: "no answer to " + p, hint: "a hint" });
    return { ok: true, status: 200, json: async () => r };
  };
  Object.assign(c, { api, context: null, lang: "en", theme: "light", t: translator({}, "en") });
  const rest = async () => { for (let i = 0; i < 8; i++) await settle(); };
  await rest();
  return { c, calls, rest };
}
const walk = (e, out = []) => { for (const k of e.children ?? []) if (typeof k === "object") { out.push(k); walk(k, out); } return out; };
const words = (e) => (e.children ?? []).map((k) => (typeof k === "object" ? words(k) : String(k))).join("");
const buttons = (c) => walk(c).filter((e) => e.localName === "fluent-button");
const press = (b) => (b.onclick ? b.onclick() : b.dispatchEvent(new Event("click")));

test("the week shows an open invitation and sends the answer", async () => {
  let reply = null;
  const { c, calls, rest } = await setup({
    agendaData: () => ({ calendar: "me", items: [item({ start: "2027-01-05T09:00:00Z", end: "2027-01-05T10:00:00Z", reply, outstanding: !reply })] }),
    respond: (b) => { reply = b.reply; return {}; },
  });
  const entry = () => walk(c).find((e) => e.getAttribute?.("data-id") === "a");
  assert.match(entry().getAttribute("class"), /appt-is-outstanding/);
  assert.match(words(entry()), /10:00.*Site meeting/);
  const b = buttons(entry());
  assert.equal(b.length, 3);
  press(b[0]);
  await rest();
  assert.deepEqual(calls.find(([n]) => n === "respond")[1], { id: "a", reply: "accepted" });
  assert.match(entry().getAttribute("class"), /appt-is-accepted/);
  assert.equal(buttons(entry()).length, 2);
});

test("without a calendar the page offers to open one", async () => {
  let own = null;
  const { c, rest } = await setup({ agendaData: () => ({ calendar: own, items: [] }), openCalendar: () => ((own = "me"), {}) });
  const open = () => buttons(c).find((b) => words(b) === "appointments-calendar-open");
  assert.ok(named(c, "appointments-calendar-new").hasAttribute("hidden"));
  press(open());
  await rest();
  assert.equal(walk(c).filter((e) => e.getAttribute?.("data-day")).length, 7);
  assert.equal(open(), undefined);
  assert.equal(named(c, "appointments-calendar-new").hasAttribute("hidden"), false);
});

test("an error is shown with its hint", async () => {
  const { c } = await setup({});
  assert.match(words(c), /no answer to/);
  assert.match(words(c), /a hint/);
});

const field = (c, name) => walk(c).find((e) => e.getAttribute?.("data-field") === name || e.getAttribute?.("data-calendar") === name);
const enter = (c, name, value, type = "change") => { const f = field(c, name); Object.assign(f, value); for (const l of f.listeners[type]) l({ target: f }); };
const named = (c, text) => buttons(c).find((b) => words(b) === text);

test("a new appointment: who is busy, one save for two clicks, the form stays while the week changes", async () => {
  let release, fail = false;
  const { c, calls, rest } = await setup({
    agendaData: () => ({ calendar: "me", items: [] }),
    objects: () => [{ id: "me", displayName: "Me" }, { id: "b", displayName: "Ben" }],
    busyData: (b) => (fail ? undefined : { calendars: b.calendars.map((x) => ({ calendar: x, busy: [{ start: b.from, end: b.to }] })) }),
    schedule: () => new Promise((r) => (release = () => r({ id: "n" }))),
  });
  press(named(c, "appointments-calendar-new"));
  await rest();
  assert.equal(field(c, "day").getAttribute("value"), "2027-01-04");
  enter(c, "title", { value: "Talk" }, "input");
  enter(c, "b", { checked: true });
  await rest();
  const status = () => words(walk(c).find((e) => e.getAttribute?.("role") === "status"));
  assert.match(status(), /appointments-calendar-busy Ben/);
  press(named(c, "›"));
  await rest();
  assert.match(status(), /Ben/);
  fail = true;
  enter(c, "until", { value: "12:00" });
  await rest();
  assert.match(status(), /busy-unknown/);
  press(named(c, "appointments-calendar-save"));
  press(named(c, "appointments-calendar-save"));
  await rest();
  release();
  await rest();
  const sent = calls.filter(([n]) => n === "schedule");
  assert.equal(sent.length, 1);
  assert.deepEqual([sent[0][1].title, sent[0][1].attendees, sent[0][1].end], ["Talk", ["b"], "2027-01-04T11:00:00.000Z"]);
  assert.equal(field(c, "title"), undefined);
});

const detail = (x) => ({ id: "a", title: "Site meeting", location: null, series: false, mayChange: true, throughGroups: [], guests: [], moved: [], start: "2027-01-05T09:00:00Z",
  attendees: [{ calendar: "b", name: "Ben", group: false, reply: "accepted" }], ...x });
const mine = (x) => item({ organizes: true, invited: false, outstanding: false, start: "2027-01-05T09:00:00Z", end: "2027-01-05T10:00:00Z", occurrence: "2027-01-05T09:00:00Z", ...x });

test("only what changed is written, so that answers stay valid", () => {
  const i = mine(), was = draftOf(i, detail());
  const with_ = (x) => change(i, was, { ...was, ...x }, "one");
  const update = (values) => ({ op: "update", id: "a", types: { "appointments:Appointment": values } });
  assert.deepEqual([was.day, was.last, was.from, was.until], ["2027-01-05", "", "10:00", "11:00"]);
  assert.equal(with_({}), null);
  assert.deepEqual(with_({ title: " Site " }), { order: [update({ title: "Site" })] });
  assert.deepEqual(with_({ until: "12:00", attendees: ["c"] }), { order: [
    update({ end: "2027-01-05T11:00:00.000Z" }),
    { op: "unlink", id: "a", end: "attendees", target: "b" },
    { op: "link", reference: "appointments:Appointment.attendees", from: "a", to: "c" }] });
  assert.equal(with_({ until: "09:00" }), undefined);
  assert.equal(with_({ title: "" }), undefined);
  const placed = draftOf(i, detail({ location: "Hall" }));
  assert.deepEqual(change(i, placed, { ...placed, location: "" }, "one"), { order: [update({ location: null })] });
});

test("one occurrence is moved, a series keeps its time", () => {
  const i = mine({ series: true, occurrence: "2027-01-12T09:00:00Z", start: "2027-01-12T09:00:00Z", end: "2027-01-12T10:00:00Z" });
  const was = draftOf(i, detail({ series: true }));
  assert.equal(isFirst(i, detail()), false);
  assert.equal(isFirst(mine(), detail()), true);
  assert.deepEqual(change(i, was, { ...was, day: "2027-01-13" }, "one"),
    { op: "changeOccurrence", params: { id: "a", originalStart: "2027-01-12T09:00:00Z", start: "2027-01-13T09:00:00.000Z", end: "2027-01-13T10:00:00.000Z" } });
  assert.deepEqual(change(i, was, { ...was, title: "x" }, "one").params.start, i.start);
  assert.deepEqual(change(i, was, { ...was, title: "x" }, "all").order[0].types["appointments:Appointment"], { title: "x" });
});

test("this and all following occurrences get another time of day", async () => {
  const i = mine({ series: true, occurrence: "2027-01-12T09:00:00Z", start: "2027-01-12T09:00:00Z", end: "2027-01-12T10:00:00Z" });
  const was = draftOf(i, detail({ series: true }));
  assert.deepEqual(change(i, was, { ...was, from: "14:00", until: "15:00", title: "x" }, "following"),
    { op: "retimeSeries", params: { id: "a", from: "2027-01-12T09:00:00Z", title: "x", start: "2027-01-12T13:00:00.000Z", end: "2027-01-12T14:00:00.000Z" } });
  assert.equal(change(i, was, { ...was, title: "x" }, "following"), undefined);
  const { c, calls, rest } = await setup({
    agendaData: () => ({ calendar: "me", items: [mine({ series: true, occurrence: "2027-01-06T09:00:00Z", start: "2027-01-06T09:00:00Z", end: "2027-01-06T10:00:00Z" })] }), objects: people,
    appointmentData: () => detail({ series: true, room: "r" }), busyData: () => ({ calendars: [] }), retimeSeries: () => ({}),
  });
  press(named(c, "appointments-calendar-edit"));
  await rest();
  enter(c, "scope", { value: "following" });
  assert.match(words(c), /anew-following/);
  enter(c, "day", { value: "2027-01-07" });
  press(named(c, "appointments-calendar-save"));
  await rest();
  assert.match(words(c), /left-out-following/);
  assert.equal(calls.some(([n]) => n === "retimeSeries"), false);
  enter(c, "day", { value: "2027-01-06" });
  enter(c, "from", { value: "14:00" });
  enter(c, "until", { value: "15:00" });
  press(named(c, "appointments-calendar-save"));
  await rest();
  assert.equal(calls.filter(([n]) => n === "retimeSeries").length, 1);
});

test("an appointment over several days keeps its days", () => {
  const i = mine({ start: "2027-01-05T20:00:00Z", end: "2027-01-06T01:00:00Z" });
  const was = draftOf(i, detail());
  assert.deepEqual([was.day, was.last], ["2027-01-05", "2027-01-06"]);
  assert.deepEqual(change(i, was, { ...was, from: "22:00" }, "one").order[0].types["appointments:Appointment"], { start: "2027-01-05T21:00:00.000Z" });
  assert.deepEqual([keepLength("2027-03-27", "2027-03-29", "2027-03-28"), keepLength("2027-01-05", "2027-01-06", "")], ["2027-03-30", ""]);
  const d = mine({ start: undefined, end: undefined, firstDay: "2027-01-05", lastDay: "2027-01-07" });
  const w = draftOf(d, detail());
  assert.deepEqual(change(d, w, { ...w, last: "2027-01-08" }, "one").order[0].types["appointments:Appointment"], { firstDay: "2027-01-05", lastDay: "2027-01-08" });
  assert.equal(change(d, w, { ...w, last: "2027-01-04" }, "one"), undefined);
});

const people = () => [{ id: "me", displayName: "Me" }, { id: "b", displayName: "Ben" }, { id: "c", displayName: "Carla" }];

test("the form of an own appointment: replies, busy apart from it, uninviting, and asking before cancelling", async () => {
  const { c, calls, rest } = await setup({
    agendaData: () => ({ calendar: "me", items: [mine()] }), objects: people,
    appointmentData: () => detail(), busyData: (b) => ({ calendars: b.calendars.map((x) => ({ calendar: x, busy: [] })) }), orders: () => ({}),
  });
  const open = async () => { press(named(c, "appointments-calendar-edit")); await rest(); };
  await open();
  assert.match(words(c), /Ben \(appointments-calendar-state-accepted\)/);
  enter(c, "until", { value: "12:00" });
  await rest();
  assert.equal(calls.findLast(([n]) => n === "busyData")[1].except, "a");
  enter(c, "b", { checked: false });
  press(named(c, "appointments-calendar-save"));
  await rest();
  assert.deepEqual(calls.findLast(([n]) => n === "orders")[1].ops.map((o) => o.op), ["update", "unlink"]);
  assert.equal(field(c, "title"), undefined);
  await open();
  const sent = () => calls.filter(([n]) => n === "orders").length;
  press(named(c, "appointments-calendar-cancel"));
  assert.match(words(c), /cancel-ask/);
  press(named(c, "appointments-calendar-keep"));
  assert.equal(sent(), 1);
  press(named(c, "appointments-calendar-cancel"));
  press(named(c, "appointments-calendar-cancel"));
  await rest();
  assert.deepEqual(calls.findLast(([n]) => n === "orders")[1].ops, [{ op: "update", id: "a", types: { "appointments:Appointment": { status: "cancelled" } } }]);
  assert.equal(field(c, "title"), undefined);
});

test("a series: left out, ended or cancelled with what was moved", async () => {
  const later = mine({ series: true, occurrence: "2027-01-06T09:00:00Z", start: "2027-01-06T09:00:00Z", end: "2027-01-06T10:00:00Z" });
  const { c, calls, rest } = await setup({
    agendaData: () => ({ calendar: "me", items: [later] }), objects: people,
    appointmentData: () => detail({ series: true, moved: [{ id: "m", title: "Site meeting", location: null, attendees: ["b"], guests: [] }] }), skipOccurrence: () => ({}), endSeries: () => ({}), orders: () => ({}),
  });
  for (const key of ["skip", "end-series", "cancel-series"]) {
    press(named(c, "appointments-calendar-edit"));
    await rest();
    press(named(c, `appointments-calendar-${key}`));
    press(named(c, `appointments-calendar-${key}`));
    await rest();
  }
  const last = (n) => calls.findLast(([x]) => x === n)[1];
  assert.deepEqual(last("skipOccurrence"), { id: "a", start: later.occurrence });
  assert.deepEqual(last("endSeries"), { id: "a", from: later.occurrence });
  assert.deepEqual(last("orders").ops.map((o) => o.id), ["a", "m"]);
  // while one form is open, another one does not open silently
  press(named(c, "appointments-calendar-edit"));
  await rest();
  press(named(c, "appointments-calendar-settings"));
  await rest();
  assert.match(words(c), /calendar-one-form/);
  assert.ok(field(c, "title"));
  press(named(c, "appointments-calendar-discard"));
  assert.doesNotMatch(words(c), /calendar-one-form/);
});

test("the settings share the calendar, take it back and open one for a group", async () => {
  let shared = [], groups = [{ id: "g", name: "Club" }];
  const { c, calls, rest } = await setup({
    agendaData: () => ({ calendar: "me", items: [] }), objects: people,
    settingsData: () => ({ calendar: "me", sharedWith: shared, groupsWithout: groups, reminder }),
    shareCalendar: (b) => { shared = [{ calendar: b.with, name: "Carla" }]; return {}; },
    unshareCalendar: () => { shared = []; return {}; },
    openCalendarFor: () => { groups = []; return {}; },
  });
  press(named(c, "appointments-calendar-settings"));
  await rest();
  enter(c, "share", { value: "c" });
  press(named(c, "appointments-calendar-share"));
  await rest();
  assert.deepEqual(calls.find(([n]) => n === "shareCalendar")[1], { with: "c" });
  press(named(c, "appointments-calendar-unshare"));
  await rest();
  assert.equal(named(c, "appointments-calendar-unshare"), undefined);
  press(named(c, "appointments-calendar-open-group"));
  await rest();
  assert.deepEqual(calls.find(([n]) => n === "openCalendarFor")[1], { owner: "g" });
  assert.match(words(c), /groups-none/);
});

test("a change of the whole series reaches the occurrences moved on their own", () => {
  const i = mine({ series: true }), was = draftOf(i, detail({ series: true }));
  const apart = [{ id: "m", title: "Site meeting", location: null, attendees: ["b"], guests: [{ id: "h", name: "Y", email: null, reply: null }] }, { id: "n", title: "Own title", location: null, attendees: ["c"], guests: [] }];
  const { order } = change(i, was, { ...was, title: "New", attendees: ["c"] }, "all", apart);
  assert.deepEqual(order.map((o) => [o.op, o.id ?? o.from]), [["update", "a"], ["unlink", "a"], ["link", "a"], ["update", "m"], ["unlink", "m"], ["link", "m"]]);
});

test("closing while it saves changes nothing, and closed settings stay closed", async () => {
  let release;
  const slow = () => new Promise((r) => (release = () => r({})));
  const { c, rest } = await setup({
    agendaData: () => ({ calendar: "me", items: [] }), objects: people, schedule: slow, shareCalendar: slow,
    settingsData: () => ({ calendar: "me", sharedWith: [], groupsWithout: null, reminder }),
  });
  press(named(c, "appointments-calendar-new"));
  await rest();
  enter(c, "title", { value: "Talk" }, "input");
  press(named(c, "appointments-calendar-save"));
  await rest();
  press(named(c, "appointments-calendar-discard"));
  assert.ok(field(c, "title"));
  release();
  await rest();
  assert.equal(field(c, "title"), undefined);
  press(named(c, "appointments-calendar-settings"));
  await rest();
  press(named(c, "appointments-calendar-share"));
  await rest();
  release();
  await rest();
  assert.ok(named(c, "appointments-calendar-close"));
  press(named(c, "appointments-calendar-close"));
  await rest();
  assert.equal(named(c, "appointments-calendar-close"), undefined);
});

test("a day: one column with the buttons, reached from a date of the month", async () => {
  assert.deepEqual(range("day", new Date(2027, 2, 28, 15)).days, ["2027-03-28"]);
  assert.equal(range("day", new Date(2027, 2, 28)).to.getTime() - range("day", new Date(2027, 2, 28)).from.getTime(), 23 * 3600000);
  assert.equal(shift("day", new Date(2027, 0, 31), 1).getMonth(), 1);
  const { c, calls, rest } = await setup({ agendaData: () => ({ calendar: "me", items: [mine()] }) });
  press(named(c, "appointments-calendar-month"));
  await rest();
  assert.equal(named(c, "appointments-calendar-edit"), undefined);
  const day = walk(c).find((e) => e.getAttribute?.("data-day") === "2027-01-05");
  press(walk(day).find((e) => e.localName === "button"));
  await rest();
  assert.deepEqual(walk(c).map((e) => e.getAttribute?.("data-day")).filter(Boolean), ["2027-01-05"]);
  assert.ok(named(c, "appointments-calendar-edit"));
  assert.equal(calls.findLast(([n]) => n === "agendaData")[1].from, "2027-01-04T23:00:00.000Z");
  press(named(c, "›"));
  await rest();
  assert.equal(calls.findLast(([n]) => n === "agendaData")[1].from, "2027-01-05T23:00:00.000Z");
});

test("guests are added and removed, also in the occurrences moved on their own", () => {
  const guests = [{ id: "g", name: "Y", email: null, reply: null }];
  const i = mine({ series: true }), was = draftOf(i, detail({ series: true, guests }));
  const apart = [{ id: "m", title: "Site meeting", location: null, attendees: ["b"], guests: [{ id: "h", name: "Y", email: null, reply: null }] }];
  assert.equal(change(i, was, { ...was }, "all", apart, "r"), null);
  const { order } = change(i, was, { ...was, guests: [{ name: "Z", email: "z@example.org" }] }, "all", apart, "r");
  const made = { op: "create", room: "r", types: { "appointments:Guest": { name: "Z", email: "z@example.org" } } };
  const at = (ref, to) => [{ ...made, ref }, { op: "link", reference: "appointments:Guest.visit", from: ref, to }];
  assert.deepEqual(order, [{ op: "delete", id: "g" }, ...at("guest1", "a"), { op: "delete", id: "h" }, ...at("guest4", "m")]);
  assert.deepEqual([guestOf(" ", ""), guestOf("", " a@b.c "), guestOf("A", "")], [null, { name: "a@b.c", email: "a@b.c" }, { name: "A", email: "" }]);
});

test("a guest still in the fields is saved as well", async () => {
  const { c, calls, rest } = await setup({ agendaData: () => ({ calendar: "me", items: [] }), objects: people, schedule: () => ({ id: "n" }) });
  press(named(c, "appointments-calendar-new"));
  await rest();
  enter(c, "title", { value: "Talk" }, "input");
  field(c, "guest-name").value = "Mr Yilmaz";
  press(named(c, "appointments-calendar-guest-add"));
  assert.ok(named(c, "appointments-calendar-guest-remove"));
  field(c, "guest-email").value = "z@example.org";
  press(named(c, "appointments-calendar-save"));
  await rest();
  assert.deepEqual(calls.find(([n]) => n === "schedule")[1].guests, [{ name: "Mr Yilmaz" }, { name: "z@example.org", email: "z@example.org" }]);
});

test("a guest removed and typed again stays, and alike guests are taken one by one", () => {
  const y = (id) => ({ id, name: "Y", email: null, reply: null });
  const i = mine({ series: true });
  const moved = (guests) => [{ id: "m", title: "Site meeting", location: null, attendees: ["b"], guests }];
  const one = draftOf(i, detail({ series: true, guests: [y("g")] }));
  assert.equal(change(i, one, { ...one, guests: [{ name: "Y", email: "" }] }, "all", moved([y("h")]), "r"), null);
  const two = draftOf(i, detail({ series: true, guests: [y("g"), y("k")] }));
  assert.deepEqual(change(i, two, { ...two, guests: [] }, "all", moved([y("h")]), "r").order.map((o) => o.id), ["g", "k", "h"]);
});

test("a write repeated after a lost answer keeps its key, the next one gets a new one", async () => {
  const keys = [];
  let lost = true;
  const api = async (_, init) => { keys.push(init.headers["Idempotency-Key"]); if (lost) throw new Error("network"); return { json: async () => ({}) }; };
  await assert.rejects(op(api, "schedule", { title: "x" }));
  lost = false;
  await op(api, "schedule", { title: "x" });
  await op(api, "schedule", { title: "x" });
  await op(api, "agendaData", {});
  assert.ok(keys[0]);
  assert.equal(keys[0], keys[1]);
  assert.notEqual(keys[1], keys[2]);
  assert.equal(keys[3], undefined);
});

test("a change the chosen scope leaves out is not dropped silently, and another occurrence is another form", async () => {
  const at = (n) => mine({ series: true, occurrence: `2027-01-0${n}T09:00:00Z`, start: `2027-01-0${n}T09:00:00Z`, end: `2027-01-0${n}T10:00:00Z` });
  const { c, calls, rest } = await setup({
    agendaData: () => ({ calendar: "me", items: [at(5), at(6)] }), objects: people,
    appointmentData: () => detail({ series: true, room: "r" }), busyData: () => ({ calendars: [] }), changeOccurrence: () => ({}), orders: () => ({}),
  });
  const edits = () => buttons(c).filter((b) => words(b) === "appointments-calendar-edit");
  press(edits()[0]);
  await rest();
  enter(c, "scope", { value: "all" });
  enter(c, "c", { checked: true });
  enter(c, "scope", { value: "one" });
  press(named(c, "appointments-calendar-save"));
  await rest();
  assert.match(words(c), /left-out-one/);
  assert.equal(calls.some(([n]) => n === "changeOccurrence" || n === "orders"), false);
  press(edits()[1]);
  await rest();
  assert.match(words(c), /calendar-one-form/);
});

test("a wrong address keeps the form open", async () => {
  const { c, calls, rest } = await setup({ agendaData: () => ({ calendar: "me", items: [] }), objects: people, schedule: () => ({ id: "n" }) });
  press(named(c, "appointments-calendar-new"));
  await rest();
  enter(c, "title", { value: "Talk" }, "input");
  Object.assign(field(c, "guest-email"), { value: "nobody", validity: { valid: false } });
  press(named(c, "appointments-calendar-save"));
  await rest();
  assert.match(words(c), /guest-bad-email/);
  assert.equal(calls.some(([n]) => n === "schedule"), false);
});

test("a copy takes the people without their answers, a day to come and what the form does not show", () => {
  const i = item({ organizes: true, series: true, start: "2027-01-05T21:00:00Z", end: "2027-01-05T23:30:00Z" });
  const detail = {
    title: "Talk", location: "Hall", status: "tentative", description: "bring plans", free: false, concerns: ["p1"],
    attendees: [{ calendar: "b", name: "Ben", reply: "accepted" }, { calendar: "gone", name: null, reply: null }],
    guests: [{ id: "g", name: "Z", email: "z@example.org", reply: "accepted" }],
  };
  const d = copyOf(i, detail, [{ id: "b", name: "Ben" }], "2027-03-01");
  assert.deepEqual([d.day, d.last, d.repeat, d.left, d.attendees, d.guests], ["2027-03-01", "2027-03-02", "", 1, ["b"], [{ name: "Z", email: "z@example.org" }]]);
  assert.deepEqual(request(d, "Europe/Berlin"), {
    title: "Talk", location: "Hall", description: "bring plans", concerns: ["p1"], tentative: true, zone: "Europe/Berlin", attendees: ["b"],
    guests: [{ name: "Z", email: "z@example.org" }], start: "2027-03-01T21:00:00.000Z", end: "2027-03-01T23:30:00.000Z",
  });
  assert.equal(copyOf(i, detail, [], "2027-01-01").day, "2027-01-05");
});

test("what is frozen can only be copied, and the copy is a new appointment", async () => {
  const { c, calls, rest } = await setup({
    agendaData: () => ({ calendar: "me", items: [
      item({ organizes: true, invited: false, frozen: true, firstDay: "2027-01-05", lastDay: "2027-01-05" }),
      item({ id: "v", frozen: true, start: "2027-01-06T09:00:00Z", end: "2027-01-06T10:00:00Z" })] }),
    objects: () => [{ id: "me", displayName: "Me" }],
    appointmentData: () => ({ id: "a", title: "Site meeting", location: null, description: "plans", series: false, mayChange: false, room: null, moved: [], throughGroups: [], guests: [],
      attendees: [{ calendar: "b", name: "Ben", group: false, reply: "declined" }, { calendar: "gone", name: null, group: false, reply: null }] }),
    busyData: (b) => ({ calendars: b.calendars.map((x) => ({ calendar: x, busy: [] })) }),
    schedule: () => ({ id: "n" }),
  });
  assert.equal(named(c, "appointments-calendar-edit"), undefined);
  assert.equal(named(c, "appointments-calendar-reply-accepted"), undefined);
  press(named(c, "appointments-calendar-copy"));
  await rest();
  assert.ok(field(c, "b"), "whoever was invited stands in the list");
  assert.match(words(c), /copy-along.*copy-left/);
  enter(c, "day", { value: "2031-02-03" });
  press(named(c, "appointments-calendar-save"));
  await rest();
  assert.deepEqual(calls.find(([n]) => n === "schedule")[1], { description: "plans", title: "Site meeting", attendees: ["b"], firstDay: "2031-02-03", lastDay: "2031-02-03" });
  assert.equal(calls.some(([n]) => n === "orders"), false);
});

test("a reminder is chosen in the settings, and the page says why none goes out", async () => {
  let state = { ...reminder, ready: false };
  const { c, calls, rest } = await setup({
    agendaData: () => ({ calendar: "me", items: [] }), objects: people, setReminder: (b) => { state = { ...state, minutes: b.minutes ?? null }; return {}; },
    settingsData: () => ({ calendar: "me", sharedWith: [], groupsWithout: null, reminder: state }),
  });
  const says = (k) => walk(c).some((e) => e.localName === "p" && e.textContent === `appointments-calendar-remind-${k}`);
  press(named(c, "appointments-calendar-settings"));
  await rest();
  assert.equal(says("off"), false);
  enter(c, "remind", { value: "60" }, "change");
  await rest();
  assert.equal(calls.find(([n]) => n === "setReminder")[1].minutes, 60);
  assert.equal(says("off"), true);
  state = { minutes: 45, ready: true, address: true, problem: "mail.x" };
  enter(c, "remind", { value: "" }, "change");
  await rest();
  assert.deepEqual(calls.filter(([n]) => n === "setReminder")[1][1], {});
  assert.equal(says("problem"), false);
});

test("what is due stands at the top of its day and leads to the task", async () => {
  const task = (id, a, ...more) => ({ id, parts: [{ type: "tasks:Task", attributes: a }, ...more.map((type) => ({ type, attributes: {} }))] });
  const tasks = [
    task("late", { subject: "Report", due: "2027-01-05T22:30:00Z" }),
    task("early", { subject: "Objection", due: "2027-01-05T08:00:00Z" }, "tasks:Deadline"),
    task("day", { subject: "Post", dueDate: "2027-01-05" }),
    task("old", { subject: "Quote", dueDate: "2027-01-05", due: "2027-01-05T12:00:00Z" }),
    task("night", { subject: "Night", due: "2027-01-05T23:30:00Z" }),
  ];
  const { c, calls } = await setup({
    agendaData: () => ({ calendar: "me", items: [item({ start: "2027-01-05T07:00:00Z", end: "2027-01-05T08:00:00Z" })] }),
    tasks: () => tasks.map(({ id }) => ({ id })), batch: (b) => ({ objects: tasks.filter((t) => b.ids.includes(t.id)) }),
  });
  const day = walk(c).find((e) => e.getAttribute?.("data-day") === "2027-01-05");
  const entries = walk(day).filter((e) => /appt-entry( |$)/.test(e.getAttribute?.("class") ?? ""));
  assert.deepEqual(entries.map((e) => e.getAttribute("data-task") ?? e.getAttribute("data-id")), ["day", "old", "early", "late", "a"]);
  assert.match(words(entries[2]), /calendar-deadline 09:00.*: Objection/);
  assert.match(words(entries[1]), /calendar-due: Quote/);
  assert.match(words(walk(c).find((e) => e.getAttribute?.("data-day") === "2027-01-06")), /Night/);
  assert.match(words(entries[0]), /calendar-due: Post/);
  assert.match(walk(entries[0])[0].getAttribute("href"), /day/);
  assert.match(calls.find(([n]) => n === "tasks")[1], /assignees = %me.*due < '2027-01-10T23:00:00.000Z'.*dueDate < '2027-01-11'/);
});

test("appointments show although the tasks cannot be read", async () => {
  const { c } = await setup({ agendaData: () => ({ calendar: "me", items: [item({ start: "2027-01-05T07:00:00Z", end: "2027-01-05T08:00:00Z" })] }), tasks: () => undefined });
  assert.match(words(c), /Site meeting/);
  assert.match(words(c), /due-unknown/);
});

test("appointments do not wait for the tasks, and the same tasks are not drawn anew", async () => {
  let release;
  const one = { id: "t", parts: [{ type: "tasks:Task", attributes: { subject: "Post", dueDate: "2027-01-05" } }] };
  const { c, rest } = await setup({
    agendaData: () => ({ calendar: "me", items: [item({ start: "2027-01-05T07:00:00Z", end: "2027-01-05T08:00:00Z" })] }),
    tasks: () => new Promise((r) => (release = () => r([{ id: "t" }]))), batch: () => ({ objects: [one] }),
  });
  const task = () => walk(c).find((e) => e.getAttribute?.("data-task") === "t");
  assert.match(words(c), /Site meeting/);
  assert.equal(task(), undefined);
  release();
  await rest();
  assert.ok(task());
  void c.refresh();
  await rest();
  const drawn = task();
  assert.ok(drawn);
  release();
  await rest();
  assert.equal(task(), drawn);
});

test("more tasks than the calendar reads are said, a missing module is not", async () => {
  const many = await setup({ agendaData: () => ({ calendar: "me", items: [] }), tasks: () => Array.from({ length: 500 }, (_, n) => ({ id: `t${n}` })), batch: () => ({ objects: [] }) });
  assert.match(words(many.c), /due-truncated/);
  const { ApiError } = await import("@i3cm/ui");
  const none = await setup({ agendaData: () => ({ calendar: "me", items: [] }), tasks: () => { throw new ApiError(404, { error_id: "type.unknown" }); } });
  assert.doesNotMatch(words(none.c), /due-/);
});
