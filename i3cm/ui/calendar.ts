import { I3cmElement, el } from "@i3cm/ui";
import { agenda, byDay, clashes, dayKey, daysOf, directory, op, periodOf, range, request, shift, type CalendarName, type Draft, type Item, type Period, type Reply, type View } from "./calendar-model.ts";

/** Where a click on an entry goes: the object in the built-in view `_id`. */
export function objectAddress(id: string): string {
  return `#${new URLSearchParams({ a: "_id", n: `o:${id}` })}`;
}

const REPLIES: Reply[] = ["accepted", "tentative", "declined"];

/**
 * `<appointments-calendar>`: the caller's appointments as a month or a week, with answers to open
 * invitations and a form for a new appointment that shows who is busy. Without a calendar it offers
 * to open one. The attribute `view="month"` starts with the month; the week is the default.
 */
export class CalendarElement extends I3cmElement {
  view: View = "week";
  anchor: Date = new Date();
  draft: Draft | null = null;
  private calendars: CalendarName[] = [];
  private busy: string[] = [];
  private seq = 0;
  private asked = 0;
  private started = false;

  override update(): void {
    if (!this.api) return;
    if (!this.started) {
      this.started = true;
      this.view = this.getAttribute("view") === "month" ? "month" : "week";
    }
    void this.refresh();
  }

  /** Read the shown range again and draw it; a newer call wins over an older one still running. */
  async refresh(): Promise<void> {
    const mine = ++this.seq;
    const { from, to, days } = range(this.view, this.anchor);
    try {
      const { calendar, items } = await agenda(this.api, from, to);
      if (mine !== this.seq) return;
      if (!calendar) return this.replaceChildren(this.welcome());
      const form = this.draft ? [this.form(this.draft)] : [];
      this.replaceChildren(this.toolbar(from, to, calendar), ...form, this.grid(days, byDay(items, days)));
    } catch (e) {
      if (mine === this.seq) this.replaceChildren(this.toolbar(from, to, null), ...this.problem(e));
    }
  }

  private problem(e: unknown): HTMLElement[] {
    const err = e as { description?: string | null; hint?: string | null; message?: string };
    const hint = err.hint ? [el("p", { class: "appt-hint" }, err.hint)] : [];
    return [el("p", { class: "appt-error", role: "alert" }, err.description ?? err.message ?? String(e)), ...hint];
  }

  /** Runs something that writes, then draws anew; an error stays visible above the calendar. */
  private async act(what: () => Promise<unknown>): Promise<void> {
    try {
      await what();
      await this.refresh();
    } catch (e) {
      this.querySelector?.(".appt-error")?.remove();
      this.prepend(...this.problem(e));
    }
  }

  private button(label: string, onclick: () => void, primary = false): HTMLElement {
    return el("fluent-button", { size: "small", appearance: primary ? "primary" : "secondary", onclick }, label);
  }

  private welcome(): HTMLElement {
    return el("div", { class: "appt-welcome" },
      el("p", {}, this.t("appointments-calendar-none")),
      this.button(this.t("appointments-calendar-open"), () => void this.act(() => op(this.api, "openCalendar", {})), true));
  }

  private toolbar(from: Date, to: Date, own: string | null): HTMLElement {
    const go = (change: () => void) => () => { change(); void this.refresh(); };
    const fmt = new Intl.DateTimeFormat(this.lang || undefined, this.view === "month" ? { month: "long", year: "numeric" } : { day: "numeric", month: "short", year: "numeric" });
    const last = new Date(to.getFullYear(), to.getMonth(), to.getDate() - 1);
    const title = this.view === "month" ? fmt.format(this.anchor) : `${fmt.format(from)} – ${fmt.format(last)}`;
    const add = own ? [this.button(this.t("appointments-calendar-new"), () => void this.act(() => this.begin(own)), true)] : [];
    return el("div", { class: "appt-toolbar" },
      this.button("‹", go(() => (this.anchor = shift(this.view, this.anchor, -1)))),
      this.button(this.t("appointments-calendar-today"), go(() => (this.anchor = new Date()))),
      this.button("›", go(() => (this.anchor = shift(this.view, this.anchor, 1)))),
      el("strong", { class: "appt-title" }, title),
      this.button(this.t("appointments-calendar-week"), go(() => (this.view = "week")), this.view === "week"),
      this.button(this.t("appointments-calendar-month"), go(() => (this.view = "month")), this.view === "month"),
      ...add);
  }

  private grid(days: string[], items: Map<string, Item[]>): HTMLElement {
    const weekday = new Intl.DateTimeFormat(this.lang || undefined, { weekday: "short" });
    const today = dayKey(new Date());
    const month = this.anchor.getMonth();
    const head = days.slice(0, 7).map((d) => el("div", { class: "appt-weekday" }, weekday.format(new Date(`${d}T12:00:00`))));
    const cells = days.map((d) => {
      const date = new Date(`${d}T00:00:00`);
      const cls = ["appt-day", d === today ? "appt-today" : "", this.view === "month" && date.getMonth() !== month ? "appt-other" : ""].filter(Boolean).join(" ");
      return el("div", { class: cls, "data-day": d },
        el("div", { class: "appt-date" }, String(date.getDate())),
        (items.get(d) ?? []).map((i) => this.entry(i, d)));
    });
    return el("div", { class: `appt-grid appt-${this.view}` }, head, cells);
  }

  private entry(i: Item, day: string): HTMLElement {
    const time = new Intl.DateTimeFormat(this.lang || undefined, { hour: "2-digit", minute: "2-digit" });
    // time, place and buttons stand on the day it begins (or the first one shown)
    const begins = day === daysOf(i)[0] || day === range(this.view, this.anchor).days[0];
    const clock = i.start && dayKey(new Date(i.start)) === day ? `${time.format(new Date(i.start))} ` : "";
    const state = i.status === "cancelled" ? "cancelled" : i.outstanding ? "outstanding" : i.reply ?? (i.status === "tentative" ? "tentative" : "accepted");
    const label = this.t(`appointments-calendar-state-${i.organizes && state === "accepted" ? "organizes" : state}`);
    const link = el("a", { class: "appt-entry-title", href: objectAddress(i.id), title: `${i.title} – ${label}` }, `${clock}${i.title}`);
    const where = this.view === "week" && begins && i.location ? [el("div", { class: "appt-where" }, i.location)] : [];
    const answers = this.view === "week" && begins && i.invited && i.status !== "cancelled"
      ? [el("div", { class: "appt-answers" }, REPLIES.filter((r) => r !== i.reply).map((r) =>
          this.button(this.t(`appointments-calendar-reply-${r}`), () => void this.act(() => op(this.api, "respond", { id: i.id, reply: r })))))]
      : [];
    return el("div", { class: `appt-entry appt-is-${state}`, "data-id": i.id }, link, ...where, ...answers);
  }

  private async begin(own: string): Promise<void> {
    this.calendars = await directory(this.api, own);
    this.busy = [];
    this.draft ??= { title: "", day: dayKey(new Date()), from: "10:00", until: "11:00", allDay: false, location: "", repeat: "", attendees: [] };
  }

  /** Asks who is busy at the time of the draft and marks them, without drawing the form anew. */
  private async check(d: Draft): Promise<void> {
    const mine = ++this.asked;
    const p = periodOf(d);
    const chosen = d.attendees.slice(0, 50);
    let busy: string[] = [];
    if (p && chosen.length) {
      const from = "start" in p ? p.start : new Date(`${p.firstDay}T00:00:00`).toISOString();
      const to = "end" in p ? p.end : new Date(`${p.lastDay}T23:59:59`).toISOString();
      const r = await op<{ calendars: { calendar: string; busy: Period[] }[] }>(this.api, "busyData", { calendars: chosen, from, to });
      busy = clashes(p, r.calendars);
    }
    if (mine !== this.asked || this.draft !== d) return;
    this.busy = busy;
    const names = this.calendars.filter((c) => busy.includes(c.id)).map((c) => c.name).join(", ");
    this.querySelector(".appt-busy")?.replaceChildren(names ? `${this.t("appointments-calendar-busy")} ${names}` : "");
  }

  private form(d: Draft): HTMLElement {
    const changed = (set: (v: HTMLInputElement) => void) => (ev: Event) => {
      set(ev.target as HTMLInputElement);
      void this.check(d).catch(() => undefined);
    };
    const field = (key: string, attrs: Record<string, unknown>, set: (v: HTMLInputElement) => void) =>
      el("label", { class: "appt-field" }, this.t(`appointments-calendar-field-${key}`), el("input", { ...attrs, "data-field": key, onchange: changed(set) }));
    const repeat = el("select", { "data-field": "repeat", onchange: changed((v) => (d.repeat = v.value as Draft["repeat"])) },
      (["", "DAILY", "WEEKLY", "MONTHLY"] as const).map((r) => el("option", { value: r, selected: d.repeat === r }, this.t(`appointments-calendar-repeat-${r || "none"}`))));
    const people = this.calendars.map((c) => el("label", { class: "appt-person" },
      el("input", { type: "checkbox", checked: d.attendees.includes(c.id), "data-calendar": c.id, onchange: changed((v) => {
        d.attendees = v.checked ? [...d.attendees, c.id] : d.attendees.filter((x) => x !== c.id);
      }) }), c.name));
    const save = () => void this.act(async () => {
      const r = request(d, Intl.DateTimeFormat().resolvedOptions().timeZone);
      if (!r) throw new Error(this.t("appointments-calendar-incomplete"));
      await op(this.api, "schedule", r);
      this.draft = null;
      this.anchor = new Date(`${d.day}T12:00:00`);
    });
    return el("div", { class: "appt-form" },
      field("title", { type: "text", value: d.title }, (v) => (d.title = v.value)),
      field("day", { type: "date", value: d.day }, (v) => (d.day = v.value)),
      field("from", { type: "time", value: d.from }, (v) => (d.from = v.value)),
      field("until", { type: "time", value: d.until }, (v) => (d.until = v.value)),
      field("allDay", { type: "checkbox", checked: d.allDay }, (v) => (d.allDay = v.checked)),
      field("location", { type: "text", value: d.location }, (v) => (d.location = v.value)),
      el("label", { class: "appt-field" }, this.t("appointments-calendar-field-repeat"), repeat),
      el("div", { class: "appt-people", role: "group", "aria-label": this.t("appointments-calendar-field-attendees") }, people),
      el("p", { class: "appt-busy", role: "status" }),
      this.button(this.t("appointments-calendar-save"), save, true),
      this.button(this.t("appointments-calendar-discard"), () => { this.draft = null; void this.refresh(); }));
  }
}
