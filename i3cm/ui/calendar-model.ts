// The data behind the calendar page, without DOM. Everything comes from the module's data sources
// with the caller's rights.

/** The caller's authenticated fetch (the frame's `api`): resolves with the response, rejects on errors. */
export type Fetch = (path: string, init?: RequestInit) => Promise<{ json(): Promise<unknown> }>;

export type View = "month" | "week";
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

/** The days a view shows around `anchor`: a month as whole weeks, or one week. `to` is the midnight
 *  after the last day. */
export function range(view: View, anchor: Date): { from: Date; to: Date; days: string[] } {
  const from = startOfWeek(view === "week" ? anchor : new Date(anchor.getFullYear(), anchor.getMonth(), 1));
  const to = plus(startOfWeek(view === "week" ? anchor : new Date(anchor.getFullYear(), anchor.getMonth() + 1, 0)), 7);
  const days: string[] = [];
  for (let d = from; d < to; d = plus(d, 1)) days.push(dayKey(d));
  return { from, to, days };
}

/** The anchor one month or week earlier (`step` -1) or later (+1). */
export function shift(view: View, anchor: Date, step: number): Date {
  return view === "week" ? plus(anchor, 7 * step) : new Date(anchor.getFullYear(), anchor.getMonth() + step, 1);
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

/** Runs an operation or data source of the module. */
export async function op<T>(api: Fetch, name: string, params: object): Promise<T> {
  const r = await api(`/v1/modules/appointments/ops/${name}`, {
    method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(params),
  });
  return (await r.json()) as T;
}

/** The caller's occurrences between two midnights, and its calendar (`null` before it opened one). */
export function agenda(api: Fetch, from: Date, to: Date): Promise<{ calendar: string | null; items: Item[] }> {
  return op(api, "agendaData", { from: from.toISOString(), to: to.toISOString(), cancelled: true });
}

/** The calendars of the directory, by name, without the caller's own. */
export async function directory(api: Fetch, own: string | null): Promise<CalendarName[]> {
  const rows = (await (await api("/v1/types/appointments%3ACalendar/objects?limit=1000")).json()) as { id: string; displayName?: string }[];
  return rows.filter((r) => r.id !== own).map((r) => ({ id: r.id, name: r.displayName ?? r.id })).sort((a, b) => a.name.localeCompare(b.name));
}

/** What the form for a new appointment holds: a local day and local times, or whole days. */
export interface Draft { title: string; day: string; from: string; until: string; allDay: boolean; location: string; repeat: "" | "DAILY" | "WEEKLY" | "MONTHLY"; attendees: string[] }

/** The period of a draft; `null` when it ends before it starts or is incomplete. */
export function periodOf(d: Draft): Period | null {
  if (!d.day) return null;
  if (d.allDay) return { firstDay: d.day, lastDay: d.day };
  const [start, end] = [new Date(`${d.day}T${d.from}`), new Date(`${d.day}T${d.until}`)];
  if (!(start < end)) return null;
  return { start: start.toISOString(), end: end.toISOString() };
}

/** The parameters of `schedule` for a draft, in the time zone of the browser. */
export function request(d: Draft, zone: string): object | null {
  const p = periodOf(d);
  if (!p || !d.title.trim()) return null;
  return {
    title: d.title.trim(), attendees: d.attendees, ...p,
    ...(d.allDay ? {} : { zone }),
    ...(d.location.trim() ? { location: d.location.trim() } : {}),
    ...(d.repeat ? { recurrence: `FREQ=${d.repeat}` } : {}),
  };
}

/** Which calendars are busy during a period (whole days count for appointments with times too). */
export function clashes(p: Period, calendars: { calendar: string; busy: Period[] }[]): string[] {
  const hit = (b: Period) => {
    if ("start" in p && "start" in b) return b.start < p.end && b.end > p.start;
    const [[a, z], [c, y]] = [daysOf(p), daysOf(b)];
    return c <= z && y >= a;
  };
  // both sides as the same form of UTC, so that they compare as text
  const utc = (x: Period): Period => ("start" in x ? { start: new Date(x.start).toISOString(), end: new Date(x.end).toISOString() } : x);
  p = utc(p);
  return calendars.filter((c) => c.busy.map(utc).some(hit)).map((c) => c.calendar);
}
