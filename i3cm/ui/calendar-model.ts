// The data behind the calendar page, without DOM. Everything comes from the module's data sources
// with the caller's rights.

import { fetchAll, loadBatches } from "@i3cm/ui";

/** The caller's authenticated fetch (the frame's `api`): resolves with the response, rejects on errors. */
export type Fetch = (path: string, init?: RequestInit) => Promise<{ json(): Promise<unknown> }>;

export type View = "month" | "week" | "day";
export type Reply = "accepted" | "tentative" | "declined";

/** One occurrence as `agendaData` lists it: either `start` and `end`, or `firstDay` and `lastDay`. */
export interface Item {
  id: string;
  title: string;
  location?: string | null;
  status: "confirmed" | "tentative" | "cancelled";
  series: boolean;
  organizes: boolean;
  invited: boolean;
  outstanding: boolean;
  reply: Reply | null;
  occurrence: string;
  /** Long over: it can be copied, nothing else. */
  frozen?: boolean;
  start?: string;
  end?: string;
  firstDay?: string;
  lastDay?: string;
}

export type Period = { start: string; end: string } | { firstDay: string; lastDay: string };
export interface CalendarName { id: string; name: string }

const pad = (n: number) => String(n).padStart(2, "0");

/** The local day of a date, `YYYY-MM-DD`. */
export function dayKey(d: Date): string {
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

const plus = (d: Date, days: number) => new Date(d.getFullYear(), d.getMonth(), d.getDate() + days);

/** Midnight (local) of the Monday of the week of `d`. */
export function startOfWeek(d: Date): Date {
  return plus(d, -((d.getDay() + 6) % 7));
}

/** The days a view shows around `anchor`: a month as whole weeks, one week, or one day. `to` is the
 *  midnight after the last day. */
export function range(view: View, anchor: Date): { from: Date; to: Date; days: string[] } {
  if (view === "day") return { from: plus(anchor, 0), to: plus(anchor, 1), days: [dayKey(anchor)] };
  const from = startOfWeek(view === "week" ? anchor : new Date(anchor.getFullYear(), anchor.getMonth(), 1));
  const to = plus(startOfWeek(view === "week" ? anchor : new Date(anchor.getFullYear(), anchor.getMonth() + 1, 0)), 7);
  const days: string[] = [];
  for (let d = from; d < to; d = plus(d, 1)) days.push(dayKey(d));
  return { from, to, days };
}

/** The anchor one month, week or day earlier (`step` -1) or later (+1). */
export function shift(view: View, anchor: Date, step: number): Date {
  return view !== "month" ? plus(anchor, (view === "week" ? 7 : 1) * step) : new Date(anchor.getFullYear(), anchor.getMonth() + step, 1);
}

/** The local days an occurrence touches. One that ends at midnight does not touch the next day. */
export function daysOf(p: { start?: string; end?: string; firstDay?: string; lastDay?: string }): [string, string] {
  if (p.firstDay && p.lastDay) return [p.firstDay, p.lastDay];
  return [dayKey(new Date(p.start!)), dayKey(new Date(new Date(p.end!).getTime() - 1))];
}

/** Occurrences by local day, on every day they touch; whole days first, then by time and title. */
export function byDay(items: Item[], days: string[]): Map<string, Item[]> {
  const m = new Map<string, Item[]>(days.map((d) => [d, []]));
  for (const i of items) {
    const [first, last] = daysOf(i);
    for (const d of days) if (d >= first && d <= last) m.get(d)!.push(i);
  }
  for (const list of m.values()) {
    list.sort((a, b) => Number(!!b.firstDay) - Number(!!a.firstDay) || (a.start ?? "").localeCompare(b.start ?? "") || a.title.localeCompare(b.title));
  }
  return m;
}

/** The write whose answer is still missing. The same write sent again keeps its key, so that the
 *  server does not write twice when only the answer got lost. */
let pending: { what: string; key: string } | null = null;

async function post(api: Fetch, path: string, content: object, writes: boolean): Promise<unknown> {
  const body = JSON.stringify(content), what = `${path} ${body}`;
  const headers: Record<string, string> = { "Content-Type": "application/json" };
  if (writes) {
    if (pending?.what !== what) pending = { what, key: globalThis.crypto?.randomUUID?.() ?? `${Date.now()}-${Math.random().toString(16).slice(2)}` };
    headers["Idempotency-Key"] = pending.key;
  }
  const r = await (await api(path, { method: "POST", headers, body })).json();
  if (writes && pending?.what === what) pending = null;
  return r;
}

/** Runs an operation or data source (`…Data`) of the module. */
export async function op<T>(api: Fetch, name: string, params: object): Promise<T> {
  return (await post(api, `/v1/modules/appointments/ops/${name}`, params, !name.endsWith("Data"))) as T;
}

/** The caller's occurrences between two midnights, and its calendar (`null` before it opened one). */
export function agenda(api: Fetch, from: Date, to: Date): Promise<{ calendar: string | null; items: Item[] }> {
  return op(api, "agendaData", { from: from.toISOString(), to: to.toISOString(), cancelled: true });
}

/** An open task of the module `tasks` the caller or a group of theirs is to do, on the day it is due. */
export interface Due {
  id: string;
  title: string;
  day: string;
  /** When it is due, for a task with a time. */
  at?: string;
  /** The task carries a deadline (`tasks:Deadline`), not just a date. */
  deadline: boolean;
}

/** Tasks read for one view. */
const MOST_TASKS = 500;

/** What is due between two midnights, by local day: first whole days, then by time and title.
 *  `truncated`: there is more than the calendar reads. */
export async function dues(api: Fetch, from: Date, to: Date): Promise<{ items: Map<string, Due[]>; truncated: boolean }> {
  const where = `@tasks:open and assignees = %me and ((due >= '${from.toISOString()}' and due < '${to.toISOString()}') or (dueDate >= '${dayKey(from)}' and dueDate < '${dayKey(to)}'))`;
  const rows = (await (await api(`/v1/types/tasks%3ATask/objects?${new URLSearchParams({ where, limit: String(MOST_TASKS) })}`)).json()) as { id: string }[];
  const objects = rows.length ? await loadBatches(api as Parameters<typeof loadBatches>[0], rows.map((r) => r.id)) : [];
  const items = new Map<string, Due[]>();
  for (const o of objects as { id: string; parts: { type: string; attributes: Record<string, string | null> }[] }[]) {
    const t = o.parts.find((p) => p.type === "tasks:Task")?.attributes;
    const day = t?.dueDate ?? (t?.due ? dayKey(new Date(t.due)) : undefined);
    if (!t || !day) continue;
    // older tasks for a day carry a time as well, which nobody chose
    const at = t.dueDate ? null : t.due;
    const list = items.get(day) ?? [];
    list.push({ id: o.id, title: t.subject ?? "–", day, ...(at ? { at } : {}), deadline: o.parts.some((p) => p.type === "tasks:Deadline") });
    items.set(day, list);
  }
  for (const list of items.values()) list.sort((a, b) => (a.at ? Date.parse(a.at) : 0) - (b.at ? Date.parse(b.at) : 0) || a.title.localeCompare(b.title));
  return { items, truncated: rows.length === MOST_TASKS };
}

/** The calendars of the directory, by name, without the caller's own. */
export async function directory(api: Fetch, own: string | null): Promise<{ calendars: CalendarName[]; truncated: boolean }> {
  const { items, truncated } = await fetchAll(api as Parameters<typeof fetchAll>[0], "/v1/types/appointments%3ACalendar/objects");
  const rows = items as { id: string; displayName?: string }[];
  const calendars = rows.filter((r) => r.id !== own).map((r) => ({ id: r.id, name: r.displayName ?? r.id })).sort((a, b) => a.name.localeCompare(b.name));
  return { calendars, truncated };
}

/** Someone without an account; `id` once the guest stands at the appointment. */
export interface GuestEntry { id?: string; name: string; email: string }

/** What the form holds: a local day and local times, or whole days. `last` is the day it ends, empty
 *  when that is `day`. */
export interface Draft { title: string; day: string; last: string; from: string; until: string; allDay: boolean; location: string; repeat: "" | "DAILY" | "WEEKLY" | "MONTHLY"; attendees: string[]; guests: GuestEntry[];
  /** What a copy takes along that the form does not show, as parameters of `schedule`. */
  along?: object;
  /** How many attendees of the original a copy leaves out, since the caller cannot see their calendars. */
  left?: number }

/** Whether the local times of a draft exist on its day: when summer time begins, an hour does not. */
export function exists(d: Draft): boolean {
  if (d.allDay || !d.day) return true;
  return [[d.day, d.from], [d.last || d.day, d.until]].every(([day, t]) => {
    const at = new Date(`${day}T${t}`);
    return !t || Number.isNaN(at.getTime()) || `${pad(at.getHours())}:${pad(at.getMinutes())}` === t.slice(0, 5);
  });
}

/** The period of a draft; `null` when it is incomplete, ends before it starts or does not exist. */
export function periodOf(d: Draft): Period | null {
  if (!d.day || !exists(d)) return null;
  const last = d.last || d.day;
  if (d.allDay) return last < d.day ? null : { firstDay: d.day, lastDay: last };
  const [start, end] = [new Date(`${d.day}T${d.from}`), new Date(`${last}T${d.until}`)];
  if (!(start < end)) return null;
  return { start: start.toISOString(), end: end.toISOString() };
}

const valuesOf = (g: GuestEntry) => ({ name: g.name, ...(g.email ? { email: g.email } : {}) });

/** The guest someone typed: without a name the address stands for it; `null` when both are empty. */
export function guestOf(name: string, email: string): GuestEntry | null {
  const [n, e] = [name.trim(), email.trim()];
  return n || e ? { name: n || e, email: e } : null;
}

/** The parameters of `schedule` for a draft, in the time zone of the browser. */
export function request(d: Draft, zone: string): object | null {
  const p = periodOf(d);
  if (!p || !d.title.trim()) return null;
  return {
    ...d.along, title: d.title.trim(), attendees: d.attendees, ...p,
    ...(d.allDay ? {} : { zone }),
    ...(d.location.trim() ? { location: d.location.trim() } : {}),
    ...(d.repeat ? { recurrence: `FREQ=${d.repeat}` } : {}),
    ...(d.guests.length ? { guests: d.guests.map(valuesOf) } : {}),
  };
}

/** Which calendars are busy during a period (whole days count for appointments with times too). */
export function clashes(p: Period, calendars: { calendar: string; busy: Period[] }[]): string[] {
  // both sides as the same form of UTC, so that they compare as text
  const utc = (x: Period): Period => ("start" in x ? { start: new Date(x.start).toISOString(), end: new Date(x.end).toISOString() } : x);
  const asked = utc(p);
  const hit = (b: Period) => {
    if ("start" in asked && "start" in b) return b.start < asked.end && b.end > asked.start;
    const [[a, z], [c, y]] = [daysOf(asked), daysOf(b)];
    return c <= z && y >= a;
  };
  return calendars.filter((c) => c.busy.map(utc).some(hit)).map((c) => c.calendar);
}

/** Calendars per request of `busyData` (the module's limit). */
export const CHUNK = 50;

/** Which attendees of a draft are busy at its time, apart from the appointment `except`; none while
 *  the time is incomplete. */
export async function busyDuring(api: Fetch, d: Draft, except?: string): Promise<string[]> {
  const p = periodOf(d);
  if (!p) return [];
  const from = "start" in p ? p.start : new Date(`${p.firstDay}T00:00:00`).toISOString();
  const next = "lastDay" in p ? plus(new Date(`${p.lastDay}T00:00:00`), 1) : null;
  const to = next ? next.toISOString() : (p as { end: string }).end;
  const busy: string[] = [];
  for (let i = 0; i < d.attendees.length; i += CHUNK) {
    const r = await op<{ calendars: { calendar: string; busy: Period[] }[] }>(api, "busyData", { calendars: d.attendees.slice(i, i + CHUNK), from, to, ...(except ? { except } : {}) });
    busy.push(...clashes(p, r.calendars));
  }
  return busy;
}

export interface Attendee { calendar: string; name: string | null; group: boolean; reply: Reply | null }

export interface Guest { id: string; name: string; email: string | null; reply: Reply | null }

/** An appointment as `appointmentData` gives it. */
export interface Detail {
  id: string;
  title: string;
  location: string | null;
  series: boolean;
  mayChange: boolean;
  attendees: Attendee[];
  throughGroups: Attendee[];
  guests: Guest[];
  moved: { id: string; title: string; location: string | null; attendees: string[]; guests: Guest[] }[];
  /** Where whoever may change the appointment creates a further guest. */
  room: string | null;
  status?: Item["status"];
  description?: string | null;
  free?: boolean;
  concerns?: string[] | null;
  start?: string;
  firstDay?: string;
}

/** The draft of an occurrence that exists. */
export function draftOf(i: Item, detail: Detail): Draft {
  const clock = (x: string) => { const d = new Date(x); return `${pad(d.getHours())}:${pad(d.getMinutes())}`; };
  const [day, last] = i.firstDay && i.lastDay ? [i.firstDay, i.lastDay] : [dayKey(new Date(i.start!)), dayKey(new Date(i.end!))];
  return {
    title: detail.title, day, last: last === day ? "" : last,
    from: i.start ? clock(i.start) : "", until: i.end ? clock(i.end) : "", allDay: !!i.firstDay,
    location: detail.location ?? "", repeat: "", attendees: detail.attendees.map((a) => a.calendar),
    guests: detail.guests.map((g) => ({ id: g.id, name: g.name, email: g.email ?? "" })),
  };
}

/** The draft of a new appointment like an occurrence that exists: the same people without their
 *  answers, one time without the series, and no day before `today`. Only `calendars` are invited:
 *  the form could not show others. */
export function copyOf(i: Item, detail: Detail, calendars: CalendarName[], today: string): Draft {
  const d = draftOf(i, detail);
  const day = d.day < today ? today : d.day;
  const attendees = d.attendees.filter((a) => calendars.some((c) => c.id === a));
  return {
    ...d, day, last: keepLength(d.day, day, d.last), from: d.from || "10:00", until: d.until || "11:00",
    attendees, left: d.attendees.length - attendees.length,
    guests: d.guests.map(({ name, email }) => ({ name, email })),
    along: {
      ...(detail.description ? { description: detail.description } : {}),
      ...(detail.free ? { free: true } : {}),
      ...(detail.concerns?.length ? { concerns: detail.concerns } : {}),
      ...(detail.status === "tentative" ? { tentative: true } : {}),
    },
  };
}

/** Whether an occurrence is the first of its series: the series cannot end before it. */
export function isFirst(i: Item, detail: Detail): boolean {
  return i.firstDay ? i.firstDay === detail.firstDay : new Date(i.start!).getTime() === new Date(detail.start!).getTime();
}

/** What a change of a series means: this occurrence, this one and all later ones, or the series. */
export type Scope = "one" | "following" | "all";
const APPOINTMENT = "appointments:Appointment";
const GUEST = "appointments:Guest";

/** What to send for a changed draft: an operation, or an order. `null` when nothing changed,
 *  `undefined` when the draft is incomplete. Only what changed is written: a time written again
 *  would ask everyone to answer anew. What changes in a whole series changes in the occurrences
 *  `apart` that were moved on their own as well, unless they had a title or place of their own. */
export function change(i: Item, was: Draft, d: Draft, scope: Scope, apart: Detail["moved"] = [], room: string | null = null): { op: string; params: object } | { order: object[] } | null | undefined {
  const title = d.title.trim(), location = d.location.trim();
  if (!title) return undefined;
  const end = (x: Draft) => x.last || x.day;
  const starts = d.day !== was.day || (!d.allDay && d.from !== was.from);
  const ends = end(d) !== end(was) || (!d.allDay && d.until !== was.until);
  const moved = starts || ends;
  const texts = { ...(title !== was.title ? { title } : {}), ...(location !== was.location ? { location } : {}) };
  const same = i.firstDay ? { firstDay: i.firstDay, lastDay: i.lastDay } : { start: i.start, end: i.end };
  const p = moved ? periodOf(d) : null;
  // a side nobody touched stays exactly as it is, also in the hour that summer time repeats
  const side = p && "start" in p
    ? { ...(starts ? { start: p.start } : {}), ...(ends ? { end: p.end } : {}) }
    : p;
  const time = moved ? p && { ...same, ...side } : same;
  if (i.series && scope === "one") {
    if (!time) return undefined;
    return moved || Object.keys(texts).length ? { op: "changeOccurrence", params: { id: i.id, originalStart: i.occurrence, ...texts, ...time } } : null;
  }
  if (i.series && scope === "following") {
    // without a new time nobody needs to answer again: the whole series takes the rest
    return time && moved ? { op: "retimeSeries", params: { id: i.id, from: i.occurrence, ...texts, ...time } } : undefined;
  }
  // the time of a whole series stays: its form shows the time of one occurrence
  if (!i.series && !time) return undefined;
  const values = { ...texts, ...("location" in texts && !location ? { location: null } : {}), ...(!i.series && side ? side : {}) };
  const order: object[] = Object.keys(values).length ? [{ op: "update", id: i.id, types: { [APPOINTMENT]: values } }] : [];
  for (const c of was.attendees) if (!d.attendees.includes(c)) order.push({ op: "unlink", id: i.id, end: "attendees", target: c });
  for (const c of d.attendees) if (!was.attendees.includes(c)) order.push({ op: "link", reference: `${APPOINTMENT}.attendees`, from: i.id, to: c });
  const kept = new Set(d.guests.map((g) => g.id));
  const alike = (g: GuestEntry) => (x: { name: string; email: string | null }) => x.name === g.name && (x.email ?? "") === g.email;
  /** Takes one alike guest out of the list, if there is one. */
  const take = <T extends { name: string; email: string | null }>(list: T[], g: GuestEntry): T | undefined => {
    const n = list.findIndex(alike(g));
    return n < 0 ? undefined : list.splice(n, 1)[0];
  };
  const gone = was.guests.filter((g) => !kept.has(g.id));
  // removed and typed again: the guest stays, with the reply
  const added = d.guests.filter((g) => !g.id && !take(gone, g));
  const welcome = (to: string, guests: GuestEntry[]) => {
    for (const g of guests) {
      const ref = `guest${order.length}`;
      order.push({ op: "create", ref, room, types: { [GUEST]: valuesOf(g) } }, { op: "link", reference: `${GUEST}.visit`, from: ref, to });
    }
  };
  for (const g of gone) order.push({ op: "delete", id: g.id });
  welcome(i.id, added);
  for (const m of order.length && i.series ? apart : []) {
    const own: Record<string, string | null> = {};
    if ("title" in values && m.title === was.title) own.title = title;
    if ("location" in values && (m.location ?? "") === was.location) own.location = location || null;
    if (Object.keys(own).length) order.push({ op: "update", id: m.id, types: { [APPOINTMENT]: own } });
    for (const c of was.attendees) if (!d.attendees.includes(c) && m.attendees.includes(c)) order.push({ op: "unlink", id: m.id, end: "attendees", target: c });
    for (const c of d.attendees) if (!was.attendees.includes(c) && !m.attendees.includes(c)) order.push({ op: "link", reference: `${APPOINTMENT}.attendees`, from: m.id, to: c });
    const there = [...m.guests];
    for (const g of gone) {
      const same = take(there, g);
      if (same) order.push({ op: "delete", id: same.id });
    }
    welcome(m.id, added.filter((g) => !take(there, g)));
  }
  return order.length ? { order } : null;
}

/** The day `last` moved as far as the first day moved, so that an appointment keeps its length. */
export function keepLength(from: string, to: string, last: string): string {
  if (!from || !to || !last) return last;
  const at = (x: string) => new Date(`${x}T12:00:00`);
  return dayKey(plus(at(last), Math.round((at(to).getTime() - at(from).getTime()) / 86400000)));
}

/** Cancels appointments: they stay visible as cancelled. */
export function cancelling(ids: string[]): object[] {
  return ids.map((id) => ({ op: "update", id, types: { [APPOINTMENT]: { status: "cancelled" } } }));
}

/** Writes several operations as one order: all of them or none. */
export async function order(api: Fetch, ops: object[]): Promise<void> {
  await post(api, "/v1/orders", { ops }, true);
}

/** What `settingsData` tells; `groupsWithout` is `null` for whoever opens no calendars for others. */
export interface Settings { calendar: string | null; sharedWith: { calendar: string; name: string | null }[]; groupsWithout: { id: string; name: string | null }[] | null; reminder: ReminderState }

/** `ready`: there is a mailbox to send from; `address`: the account has a mail address. */
export interface ReminderState { minutes: number | null; problem: string | null; ready: boolean; address: boolean }
