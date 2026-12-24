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
const { busyDuring, byDay, clashes, daysOf, exists, range, request, shift } = await import("../../i3cm/ui/calendar-model.ts");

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
  const d = { title: " Talk ", day: "2027-07-01", from: "10:00", until: "11:00", allDay: false, location: "", repeat: "WEEKLY", attendees: ["b"] };
  assert.deepEqual(request(d, "Europe/Berlin"), { title: "Talk", attendees: ["b"], start: "2027-07-01T08:00:00.000Z", end: "2027-07-01T09:00:00.000Z", zone: "Europe/Berlin", recurrence: "FREQ=WEEKLY" });
  assert.deepEqual(request({ ...d, allDay: true, repeat: "" }, "x"), { title: "Talk", attendees: ["b"], firstDay: "2027-07-01", lastDay: "2027-07-01" });
  for (const bad of [{ title: " " }, { until: "09:00" }, { day: "" }]) assert.equal(request({ ...d, ...bad }, "x"), null);
});

test("an hour that summer time leaves out is told apart from a wrong order", () => {
  const d = { title: "x", day: "2027-03-28", from: "02:30", until: "03:00", allDay: false, location: "", repeat: "", attendees: [] };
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
  const d = { title: "", day: "2027-01-05", from: "10:00", until: "11:00", allDay: false, location: "", repeat: "", attendees: Array.from({ length: 60 }, (_, i) => `c${i}`) };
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

async function setup(ops) {
  const { translator, ApiError } = await import("@i3cm/ui");
  const { CalendarElement } = await import("../../i3cm/ui/calendar.ts");
  if (!customElements.get("appointments-calendar")) customElements.define("appointments-calendar", CalendarElement);
  const c = document.connect(document.createElement("appointments-calendar"));
  c.anchor = new Date(2027, 0, 5);
  const calls = [];
  const api = async (p, init = {}) => {
    const name = p.split("/").at(-1).split("?")[0];
    const body = init.body ? JSON.parse(init.body) : undefined;
    calls.push([name, body]);
    const r = await ops[name]?.(body);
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
  press(buttons(c)[2]);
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
