// Tests of the calendar page with the frame's minimal DOM and a fake api (no browser):
//   I3CM_FRAME_UI=<kernel>/ui TZ=Europe/Berlin node --experimental-strip-types --import ./test/ui/frame-hook.mjs --test test/ui/*.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { byDay, clashes, daysOf, range, request, shift } from "../../i3cm/ui/calendar-model.ts";

const ui = process.env.I3CM_FRAME_UI;
const skip = ui ? false : "set I3CM_FRAME_UI to the frame's ui/ directory";
const { installDom, settle } = ui ? await import(pathToFileURL(path.join(ui, "lib", "testing.js")).href) : {};
installDom?.();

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
    const name = p.split("/").at(-1);
    const body = init.body ? JSON.parse(init.body) : undefined;
    calls.push([name, body]);
    const r = ops[name]?.(body);
    if (r === undefined) throw new ApiError(404, { error_id: "x", description: "no answer to " + p, hint: "a hint" });
    return { ok: true, status: 200, json: async () => r };
  };
  Object.assign(c, { api, context: null, lang: "en", theme: "light", t: translator({}, "en") });
  const rest = async () => { for (let i = 0; i < 8; i++) await settle(); };
  await rest();
  return { c, calls, rest };
}
const walk = (e, out = []) => { for (const k of e.children ?? []) if (typeof k === "object") { out.push(k); walk(k, out); } return out; };
const buttons = (c) => walk(c).filter((e) => e.localName === "fluent-button");
const press = (b) => (b.onclick ? b.onclick() : b.dispatchEvent(new Event("click")));

test("the week shows an open invitation and sends the answer", { skip }, async () => {
  let reply = null;
  const { c, calls, rest } = await setup({
    agendaData: () => ({ calendar: "me", items: [item({ start: "2027-01-05T09:00:00Z", end: "2027-01-05T10:00:00Z", reply, outstanding: !reply })] }),
    respond: (b) => { reply = b.reply; return {}; },
  });
  const entry = () => walk(c).find((e) => e.getAttribute?.("data-id") === "a");
  assert.match(entry().getAttribute("class"), /appt-is-outstanding/);
  assert.match(entry().textContent, /10:00.*Site meeting/);
  const b = buttons(entry());
  assert.equal(b.length, 3);
  press(b[0]);
  await rest();
  assert.deepEqual(calls.find(([n]) => n === "respond")[1], { id: "a", reply: "accepted" });
  assert.match(entry().getAttribute("class"), /appt-is-accepted/);
  assert.equal(buttons(entry()).length, 2);
});

test("without a calendar the page offers to open one", { skip }, async () => {
  let own = null;
  const { c, rest } = await setup({ agendaData: () => ({ calendar: own, items: [] }), openCalendar: () => ((own = "me"), {}) });
  assert.equal(buttons(c).length, 1);
  press(buttons(c)[0]);
  await rest();
  assert.equal(walk(c).filter((e) => e.getAttribute?.("data-day")).length, 7);
});

test("an error is shown with its hint", { skip }, async () => {
  const { c } = await setup({});
  assert.match(c.textContent, /no answer to/);
  assert.match(c.textContent, /a hint/);
});
