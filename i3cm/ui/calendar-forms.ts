// The forms of the calendar page: a new appointment, an existing one, and the settings.

import { el } from "@i3cm/ui";
import { busyDuring, cancelling, change, exists, guestOf, isFirst, keepLength, op, order, request, type CalendarName, type Detail, type Draft, type Fetch, type GuestEntry, type Item, type Reply, type Scope, type Settings } from "./calendar-model.ts";

/** What a form needs from the page. */
export interface Desk {
  api: Fetch;
  /** The language of the page. */
  lang: string;
  t: (key: string) => string;
  button(label: string, onclick: () => void, primary?: boolean, name?: string): HTMLElement;
  /** Writes, draws anew and resolves to whether it worked; errors are shown. */
  write(what: () => Promise<unknown>): Promise<boolean>;
  /** Shows the day in the calendar with the next drawing. */
  show(day: string): void;
  /** Closes the form. */
  end(): void;
}

const text = (k: string) => `appointments-calendar-${k}`;
const on = (set: (v: HTMLInputElement) => void) => (ev: Event) => set(ev.target as HTMLInputElement);
const visible = (e: HTMLElement, yes: boolean) => (yes ? e.removeAttribute("hidden") : e.setAttribute("hidden", ""));

/** Calendars to tick, with a search above a long list. */
function people(desk: Desk, calendars: CalendarName[], ticked: string[], onchange: (ids: string[]) => void, notes: Map<string, Reply | null>): HTMLElement[] {
  let chosen = ticked;
  const rows = calendars.map((c) => {
    const reply = notes.has(c.id) ? ` (${desk.t(text(`state-${notes.get(c.id) ?? "outstanding"}`))})` : "";
    return el("label", { class: "appt-person" }, el("input", {
      type: "checkbox", "data-calendar": c.id, checked: ticked.includes(c.id),
      onchange: on((v) => onchange((chosen = v.checked ? [...chosen, c.id] : chosen.filter((x) => x !== c.id)))),
    }), `${c.name}${reply}`);
  });
  const names = calendars.map((c) => c.name.toLocaleLowerCase());
  const search = calendars.length > 12
    ? [el("label", { class: "appt-field" }, desk.t(text("field-search")), el("input", { type: "search", "data-field": "search", oninput: on((v) => {
        const wanted = v.value.trim().toLocaleLowerCase();
        rows.forEach((r, n) => visible(r, names[n].includes(wanted)));
      }) }))]
    : [];
  return [...search, el("div", { class: "appt-people", role: "group", "aria-label": desk.t(text("field-attendees")) }, rows)];
}

/** Guests without an account: who stands there, and fields for one more. `typed` takes in what stands
 *  in the fields, so that saving does not lose a guest nobody clicked in; `false` when the address is
 *  none. */
function visitors(desk: Desk, d: Draft, notes: Map<string, Reply | null>, adding: boolean): { box: HTMLElement; typed(): boolean } {
  const list = el("ul", { class: "appt-guests" });
  const input = (key: string, type: string) => el("input", { type, "data-field": key }) as HTMLInputElement;
  const name = input("guest-name", "text"), email = input("guest-email", "email");
  const wrong = el("p", { class: "appt-wide appt-error", role: "alert" });
  const row = (g: GuestEntry) => {
    const answer = g.id && notes.get(g.id);
    const reply = answer ? ` (${desk.t(text(`state-${answer}`))})` : "";
    const who = g.email && g.email !== g.name ? `${g.name}, ${g.email}` : g.name;
    return el("li", {}, `${who}${reply} `, desk.button(desk.t(text("guest-remove")), () => {
      d.guests = d.guests.filter((x) => x !== g);
      draw();
      (name as { focus?: () => void }).focus?.();
    }, false, `${desk.t(text("guest-remove"))}: ${g.name}`));
  };
  const draw = () => { list.replaceChildren(...d.guests.map(row)); visible(list, d.guests.length > 0); };
  const typed = () => {
    const g = guestOf(name.value ?? "", email.value ?? "");
    const valid = !g?.email || email.validity?.valid !== false;
    wrong.replaceChildren(valid ? "" : desk.t(text("guest-bad-email")));
    if (!valid) (email as { focus?: () => void }).focus?.();
    if (!g || !valid) return valid;
    d.guests = [...d.guests, g];
    name.value = email.value = "";
    draw();
    return true;
  };
  draw();
  const label = (key: string, field: HTMLElement) => el("label", { class: "appt-field" }, desk.t(text(`field-${key}`)), field);
  const box = el("div", { class: "appt-fields appt-wide", role: "group", "aria-label": desk.t(text("guests")) },
    list, ...(adding ? [label("guest-name", name), label("guest-email", email),
      desk.button(desk.t(text("guest-add")), () => { if (typed()) (name as { focus?: () => void }).focus?.(); }),
      wrong, el("p", { class: "appt-wide appt-hint" }, desk.t(text("guests-hint")))] : []));
  return { box, typed };
}

/** Asks before something that cannot be taken back: the question takes the place of the buttons. */
function asking(desk: Desk, actions: HTMLElement[]): { box: HTMLElement; ask(question: string, yes: string, run: () => Promise<void>): void } {
  const box = el("div", { class: "appt-actions" }, actions);
  const ask = (question: string, yes: string, run: () => Promise<void>) => {
    const back = () => { box.replaceChildren(...actions); (actions[0] as { focus?: () => void }).focus?.(); };
    const no = desk.button(desk.t(text("keep")), back);
    box.replaceChildren(el("p", { class: "appt-question", role: "alert" }, question), no, desk.button(yes, () => void run()));
    (no as { focus?: () => void }).focus?.();
  };
  return { box, ask };
}

/** The form for a new appointment, or for an occurrence the caller organizes. */
export function appointmentForm(desk: Desk, d: Draft, list: CalendarName[], truncated: boolean, existing?: { item: Item; detail: Detail }): HTMLElement {
  const was: Draft = { ...d, attendees: [...d.attendees], guests: [...d.guests] };
  const { item, detail } = existing ?? {};
  const series = !!item?.series;
  let scope: Scope = "one";
  let asked = 0;
  const status = el("p", { class: "appt-busy", role: "status" });
  // whoever is invited stays in the list, also when the directory does not show the calendar
  const calendars = [...(detail?.attendees ?? []).filter((a) => !list.some((c) => c.id === a.calendar))
    .map((a) => ({ id: a.calendar, name: a.name ?? desk.t(text("unnamed")) })), ...list];

  /** The draft as the chosen scope takes it: a whole series keeps its time, anything less its attendees. */
  const effective = (): Draft => {
    if (!series) return d;
    return scope !== "all" ? { ...d, attendees: was.attendees, guests: was.guests } : { ...d, day: was.day, last: was.last, from: was.from, until: was.until };
  };
  /** Asks who is busy at the time of the draft; the newest question counts. */
  const check = async () => {
    const mine = ++asked;
    const now = effective();
    let found = "";
    if (!exists(now)) found = desk.t(text("no-such-time"));
    else {
      try {
        const busy = await busyDuring(desk.api, now, item?.id);
        const names = calendars.filter((c) => busy.includes(c.id)).map((c) => c.name).join(", ");
        if (names) found = `${desk.t(text("busy"))} ${names}`;
      } catch (e) {
        // nothing shown would read as "everyone is free"
        const err = e as { description?: string | null; message?: string };
        found = `${desk.t(text("busy-unknown"))} ${err.description ?? err.message ?? ""}`.trim();
      }
    }
    if (mine === asked) status.replaceChildren(found);
  };
  const timed = (set: (v: HTMLInputElement) => void) => on((v) => { set(v); void check(); });
  const field = (key: string, attrs: Record<string, unknown>) =>
    el("label", { class: "appt-field" }, desk.t(text(`field-${key}`)), el("input", { ...attrs, "data-field": key }));
  const select = (key: string, options: string[], onchange: (v: string) => void) =>
    el("label", { class: "appt-field" }, desk.t(text(`field-${key}`)), el("select", { "data-field": key, onchange: on((v) => onchange(v.value)) },
      options.map((o) => el("option", { value: o }, desk.t(text(`${key}-${o || "none"}`))))));

  const clock = d.allDay && item ? [] : [
    field("from", { type: "time", value: d.from, onchange: timed((v) => (d.from = v.value)) }),
    field("until", { type: "time", value: d.until, onchange: timed((v) => (d.until = v.value)) }),
  ];
  const lastInput = el("input", { type: "date", value: d.last, "data-field": "last", onchange: timed((v) => (d.last = v.value)) }) as HTMLInputElement;
  const time = el("div", { class: "appt-fields" },
    field("day", { type: "date", value: d.day, onchange: timed((v) => {
      d.last = keepLength(d.day, v.value, d.last);
      d.day = v.value;
      lastInput.value = d.last;
    }) }),
    el("label", { class: "appt-field" }, desk.t(text("field-last")), lastInput),
    ...clock,
    ...(item ? [] : [field("allDay", { type: "checkbox", checked: d.allDay, onchange: timed((v) => (d.allDay = v.checked)) })]));
  const replies = new Map((detail?.attendees ?? []).filter((a) => !a.group).map((a) => [a.calendar, a.reply] as const));
  const invited = el("div", { class: "appt-fields appt-wide" },
    people(desk, calendars, d.attendees, (ids) => { d.attendees = ids; void check(); }, replies));
  const guests = visitors(desk, d, new Map((detail?.guests ?? []).map((g) => [g.id, g.reply] as const)), !detail || detail.room !== null);
  const others = (detail?.throughGroups ?? [])
    .map((x) => `${x.name ?? desk.t(text("unnamed"))} (${desk.t(text(`state-${x.reply ?? "outstanding"}`))})`).join(", ");
  const guestNames = (detail?.guests ?? []).map((g) => (g.reply ? `${g.name} (${desk.t(text(`state-${g.reply}`))})` : g.name)).join(", ");
  const guestLine = el("p", { class: "appt-wide" }, `${desk.t(text("guests"))}: ${guestNames}`);
  const anew = el("p", { class: "appt-wide appt-hint" });
  const adapt = () => {
    visible(time, !series || scope !== "all");
    anew.replaceChildren(series && scope !== "all" ? desk.t(text(scope === "one" ? "anew" : "anew-following")) : "");
    visible(anew, series && scope !== "all");
    visible(guestLine, guestNames !== "" && series && scope !== "all");
    for (const box of [invited, guests.box]) visible(box, !series || scope === "all");
  };
  adapt();

  /** Whether the draft holds a change that the chosen scope would leave out. */
  const leftOut = () => {
    if (!series) return false;
    if (scope === "all") return [d.day !== was.day, d.last !== was.last, d.from !== was.from, d.until !== was.until].some(Boolean);
    if (scope === "following" && (d.day !== was.day || (d.from === was.from && d.until === was.until && (d.last || d.day) === (was.last || was.day)))) return true;
    return d.attendees.length !== was.attendees.length || d.attendees.some((c) => !was.attendees.includes(c))
      || d.guests.length !== was.guests.length || d.guests.some((g) => !g.id);
  };
  const save = async () => {
    if (!guests.typed()) return;
    const now = effective();
    const done = await desk.write(async () => {
      if (leftOut()) throw new Error(desk.t(text(`left-out-${scope}`)));
      const incomplete = () => new Error(desk.t(text(exists(now) ? "incomplete" : "no-such-time")));
      if (item) {
        const c = change(item, was, now, scope, detail?.moved, detail?.room);
        if (c === undefined) throw incomplete();
        if (c && "op" in c) await op(desk.api, c.op, c.params);
        else if (c) await order(desk.api, c.order);
      } else {
        const r = request(now, Intl.DateTimeFormat().resolvedOptions().timeZone);
        if (!r) throw incomplete();
        await op(desk.api, "schedule", r);
      }
      desk.show(now.day);
    });
    if (done) desk.end();
  };
  const actions = [
    desk.button(desk.t(text("save")), () => void save(), true),
    desk.button(desk.t(text("discard")), () => desk.end()),
  ];
  const { box, ask } = asking(desk, actions);
  if (item && detail) {
    const offer = (key: string, run: () => Promise<unknown>) =>
      actions.push(desk.button(desk.t(text(key)), () => ask(desk.t(text(`${key}-ask`)), desk.t(text(key)), async () => {
        if (await desk.write(run)) desk.end();
      })));
    if (series) {
      offer("skip", () => op(desk.api, "skipOccurrence", { id: item.id, start: item.occurrence }));
      if (!isFirst(item, detail)) offer("end-series", () => op(desk.api, "endSeries", { id: item.id, from: item.occurrence }));
      offer("cancel-series", () => order(desk.api, cancelling([item.id, ...detail.moved.map((m) => m.id)])));
    } else offer("cancel", () => order(desk.api, cancelling([item.id])));
    box.replaceChildren(...actions);
  }

  // what else keeps them busy at this time shows from the start
  if (item) void check();
  return el("div", { class: "appt-form", role: "group", tabindex: "-1", "aria-label": item ? `${desk.t(text("edit"))}: ${d.title}` : desk.t(text("new")) },
    ...(series ? [select("scope", ["one", ...(item?.start ? ["following"] : []), "all"], (v) => { scope = v as Scope; adapt(); void check(); })] : []),
    field("title", { type: "text", value: d.title || undefined, oninput: on((v) => (d.title = v.value)) }),
    field("location", { type: "text", value: d.location || undefined, oninput: on((v) => (d.location = v.value)) }),
    time, anew,
    ...(item ? [] : [select("repeat", ["", "DAILY", "WEEKLY", "MONTHLY"], (v) => (d.repeat = v as Draft["repeat"]))]),
    invited, guests.box, guestLine,
    ...(truncated ? [el("p", { class: "appt-hint" }, desk.t(text("truncated")))] : []),
    ...(others ? [el("p", { class: "appt-wide" }, `${desk.t(text("others"))} ${others}`)] : []),
    ...(Object.keys(d.along ?? {}).length ? [el("p", { class: "appt-wide appt-hint" }, desk.t(text("copy-along")))] : []),
    ...(d.left ? [el("p", { class: "appt-wide appt-hint" }, desk.t(text("copy-left")))] : []),
    status, box);
}

/** The settings: when to be reminded, whom the calendar is shared with, and calendars for groups. `again` draws them anew. */
export function settingsForm(desk: Desk, s: Settings, list: CalendarName[], truncated: boolean, again: () => Promise<void>): HTMLElement {
  const run = async (name: string, params: object) => { if (await desk.write(() => op(desk.api, name, params))) await again(); };
  /** A choice with a button; nothing without anything to choose. */
  const pick = (key: string, options: CalendarName[], go: (id: string) => void) => {
    if (!options.length) return [];
    let chosen = options[0].id;
    return [el("label", { class: "appt-field" }, desk.t(text(`field-${key}`)),
      el("select", { "data-field": key, onchange: on((v) => (chosen = v.value)) }, options.map((o) => el("option", { value: o.id }, o.name)))),
      desk.button(desk.t(text(key)), () => go(chosen))];
  };
  const named = (x: { name: string | null }) => x.name ?? desk.t(text("unnamed"));
  const shared = s.sharedWith.map((x) => el("li", {}, `${named(x)} `,
    desk.button(desk.t(text("unshare")), () => void run("unshareCalendar", { with: x.calendar }), false, `${desk.t(text("unshare"))}: ${named(x)}`)));
  const sharing = s.calendar === null ? [el("p", {}, desk.t(text("settings-none")))] : [
    el("p", { class: "appt-wide appt-hint" }, desk.t(text("share-hint"))),
    shared.length ? el("ul", { class: "appt-wide" }, shared) : el("p", { class: "appt-wide" }, desk.t(text("shared-none"))),
    ...pick("share", list.filter((c) => !s.sharedWith.some((x) => x.calendar === c.id)), (id) => void run("shareCalendar", { with: id })),
    ...(truncated ? [el("p", { class: "appt-hint" }, desk.t(text("truncated")))] : []),
  ];
  const { minutes, ready, address, problem } = s.reminder;
  const leads = [15, 30, 60, 120, 1440, 2880];
  const own = minutes !== null && !leads.includes(minutes) ? [el("option", { value: String(minutes), selected: true }, `${desk.t(text("remind-own"))} ${minutes}`)] : [];
  const why = !ready ? "remind-off" : !address ? "remind-no-address" : problem !== null ? "remind-problem" : null;
  const reminding = s.calendar === null ? [] : [
    el("label", { class: "appt-field" }, desk.t(text("field-remind")),
      el("select", { "data-field": "remind", onchange: on((v) => void run("setReminder", v.value ? { minutes: Number(v.value), language: desk.lang } : {})) },
        el("option", { value: "" }, desk.t(text("remind-none"))), ...own,
        ...leads.map((m) => el("option", { value: String(m), selected: m === minutes }, desk.t(text(`remind-${m}`)))))),
    el("p", { class: "appt-wide appt-hint" }, desk.t(text("remind-hint"))),
    ...(minutes !== null && why ? [el("p", { class: "appt-wide", role: "status" }, desk.t(text(why)))] : []),
  ];
  const groups = (s.groupsWithout ?? []).map((g) => ({ id: g.id, name: named(g) }));
  const opening = s.groupsWithout === null ? [] : [
    el("div", { class: "appt-wide" }),
    ...(groups.length ? pick("open-group", groups, (id) => void run("openCalendarFor", { owner: id })) : [el("p", { class: "appt-wide" }, desk.t(text("groups-none")))]),
  ];
  return el("div", { class: "appt-form", role: "group", tabindex: "-1", "aria-label": desk.t(text("settings")) },
    ...reminding, ...sharing, ...opening, el("div", { class: "appt-actions" }, desk.button(desk.t(text("close")), () => desk.end())));
}
