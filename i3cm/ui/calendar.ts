import { I3cmElement, el } from "@i3cm/ui";
import { agenda, busyDuring, byDay, dayKey, daysOf, directory, exists, op, range, request, shift, type CalendarName, type Draft, type Item, type Reply, type View } from "./calendar-model.ts";

/** Where a click on an entry goes: the object in the built-in view `_id`. */
export function objectAddress(id: string): string {
  return `#${new URLSearchParams({ a: "_id", n: `o:${id}` })}`;
}

const REPLIES: Reply[] = ["accepted", "tentative", "declined"];

/**
 * `<appointments-calendar>`: the caller's appointments as a month or a week, with answers to open
 * invitations and a form for a new appointment that shows who is busy. Without a calendar it offers
 * to open one. The attribute `view="month"` starts with the month; the week is the default.
 *
 * The toolbar, the notes, the form and the grid are four nodes that stay; drawing anew replaces the
 * content of the grid, so that neither the focus nor what someone typed gets lost.
 */
export class CalendarElement extends I3cmElement {
  view: View = "week";
  anchor: Date = new Date();
  draft: Draft | null = null;
  private own: string | null = null;
  private seq = 0;
  private asked = 0;
  private working = false;
  private bar: HTMLElement | null = null;
  private heading!: HTMLElement;
  private controls!: Record<"back" | "on" | View | "add", HTMLElement>;
  private notes!: HTMLElement;
  private formBox!: HTMLElement;
  private body!: HTMLElement;

  override update(): void {
    if (!this.api) return;
    if (!this.bar) {
      this.view = this.getAttribute("view") === "month" ? "month" : "week";
      this.build();
    }
    void this.refresh();
  }

  private build(): void {
    const go = (change: () => void) => () => { change(); void this.refresh(); };
    const step = (n: number) => go(() => (this.anchor = shift(this.view, this.anchor, n)));
    const button = (label: string, onclick: () => void) => this.button(label, onclick);
    this.controls = {
      back: button("‹", step(-1)),
      on: button("›", step(1)),
      week: button(this.t("appointments-calendar-week"), go(() => (this.view = "week"))),
      month: button(this.t("appointments-calendar-month"), go(() => (this.view = "month"))),
      add: this.button(this.t("appointments-calendar-new"), () => void this.act(() => this.begin()), true),
    };
    this.heading = el("strong", { class: "appt-title", "aria-live": "polite" });
    const { back, on, week, month, add } = this.controls;
    this.bar = el("div", { class: "appt-toolbar" }, back,
      button(this.t("appointments-calendar-today"), go(() => (this.anchor = new Date()))), on, this.heading, week, month, add);
    this.notes = el("div", { class: "appt-notes", role: "alert" });
    this.formBox = el("div", { class: "appt-form-box" });
    this.body = el("div", { class: "appt-body" });
    this.replaceChildren(this.bar, this.notes, this.formBox, this.body);
  }

  /** Read the shown range again and draw it; a newer call wins over an older one still running. */
  async refresh(): Promise<void> {
    const mine = ++this.seq;
    const { from, to, days } = range(this.view, this.anchor);
    this.label(from, to);
    try {
      const { calendar, items } = await agenda(this.api, from, to);
      if (mine !== this.seq) return;
      this.own = calendar;
      this.show("add", calendar !== null);
      this.notes.replaceChildren();
      this.body.replaceChildren(calendar ? this.grid(days, byDay(items, days)) : this.welcome());
    } catch (e) {
      if (mine !== this.seq) return;
      this.body.replaceChildren();
      this.problem(e);
    }
  }

  private show(control: "add", visible: boolean): void {
    if (visible) this.controls[control].removeAttribute("hidden");
    else this.controls[control].setAttribute("hidden", "");
  }

  private label(from: Date, to: Date): void {
    const month = this.view === "month";
    const fmt = new Intl.DateTimeFormat(this.lang || undefined, month ? { month: "long", year: "numeric" } : { day: "numeric", month: "short", year: "numeric" });
    const last = new Date(to.getFullYear(), to.getMonth(), to.getDate() - 1);
    this.heading.replaceChildren(month ? fmt.format(this.anchor) : `${fmt.format(from)} – ${fmt.format(last)}`);
    for (const v of ["week", "month"] as const) {
      this.controls[v].setAttribute("aria-pressed", String(this.view === v));
      this.controls[v].setAttribute("appearance", this.view === v ? "primary" : "secondary");
    }
    for (const [c, way] of [["back", "previous"], ["on", "next"]] as const) {
      const text = this.t(`appointments-calendar-${way}-${this.view}`);
      this.controls[c].setAttribute("aria-label", text);
      this.controls[c].setAttribute("title", text);
    }
  }

  private problem(e: unknown): void {
    const err = e as { description?: string | null; hint?: string | null; message?: string };
    this.notes.replaceChildren(
      el("p", { class: "appt-error" }, err.description ?? err.message ?? String(e)),
      ...(err.hint ? [el("p", { class: "appt-hint" }, err.hint)] : []));
  }

  /** Runs something once at a time: a second click while it runs does nothing. */
  private async act(what: () => Promise<unknown>): Promise<boolean> {
    if (this.working) return false;
    this.working = true;
    this.setAttribute("aria-busy", "true");
    try {
      await what();
      return true;
    } catch (e) {
      this.problem(e);
      return false;
    } finally {
      this.working = false;
      this.removeAttribute("aria-busy");
    }
  }

  /** Like `act` for something that writes: draws anew and tells the frame. */
  private async write(what: () => Promise<unknown>): Promise<boolean> {
    if (!(await this.act(what))) return false;
    await this.refresh();
    this.changed();
    return true;
  }

  private button(label: string, onclick: () => void, primary = false, name?: string): HTMLElement {
    return el("fluent-button", { size: "small", appearance: primary ? "primary" : "secondary", "aria-label": name, onclick }, label);
  }

  private welcome(): HTMLElement {
    return el("div", { class: "appt-welcome" },
      el("p", {}, this.t("appointments-calendar-none")),
      this.button(this.t("appointments-calendar-open"), () => void this.write(() => op(this.api, "openCalendar", {})), true));
  }

  private grid(days: string[], items: Map<string, Item[]>): HTMLElement {
    const weekday = new Intl.DateTimeFormat(this.lang || undefined, { weekday: "short" });
    const full = new Intl.DateTimeFormat(this.lang || undefined, { weekday: "long", day: "numeric", month: "long" });
    const today = dayKey(new Date());
    const month = this.anchor.getMonth();
    const head = days.slice(0, 7).map((d) => el("div", { class: "appt-weekday", "aria-hidden": "true" }, weekday.format(new Date(`${d}T12:00:00`))));
    const cells = days.map((d) => {
      const date = new Date(`${d}T12:00:00`);
      const cls = ["appt-day", d === today ? "appt-today" : "", this.view === "month" && date.getMonth() !== month ? "appt-other" : ""].filter(Boolean).join(" ");
      return el("div", { class: cls, "data-day": d, role: "group", "aria-label": full.format(date) },
        el("div", { class: "appt-date", "aria-hidden": "true" }, String(date.getDate())),
        (items.get(d) ?? []).map((i) => this.entry(i, d, days[0])));
    });
    return el("div", { class: `appt-grid appt-${this.view}` }, head, cells);
  }

  private entry(i: Item, day: string, firstShown: string): HTMLElement {
    const time = new Intl.DateTimeFormat(this.lang || undefined, { hour: "2-digit", minute: "2-digit" });
    // time, place and buttons stand on the day it begins (or the first one shown)
    const begins = day === daysOf(i)[0] || day === firstShown;
    const clock = i.start && dayKey(new Date(i.start)) === day ? `${time.format(new Date(i.start))} ` : "";
    const state = i.status === "cancelled" ? "cancelled" : i.outstanding ? "outstanding" : i.reply ?? (i.status === "tentative" ? "tentative" : "accepted");
    const label = this.t(`appointments-calendar-state-${i.organizes && state === "accepted" ? "organizes" : state}`);
    const name = `${clock}${i.title}, ${label}`;
    const link = el("a", { class: "appt-entry-title", href: objectAddress(i.id), title: name, "aria-label": name }, `${clock}${i.title}`);
    const detail = this.view === "week" && begins;
    const where = detail && i.location ? [el("div", { class: "appt-where" }, i.location)] : [];
    const answer = async (r: Reply) => {
      const done = await this.write(() => op(this.api, "respond", { id: i.id, reply: r }));
      // the button pressed is gone; the appointment it belonged to is where to go on
      if (done) this.body.querySelector<HTMLElement>(`[data-id="${i.id}"] a`)?.focus?.();
    };
    const answers = detail && i.invited && i.status !== "cancelled"
      ? [el("div", { class: "appt-answers" }, REPLIES.filter((r) => r !== i.reply).map((r) => {
          const text = this.t(`appointments-calendar-reply-${r}`);
          return this.button(text, () => void answer(r), false, `${text}: ${i.title}`);
        }))]
      : [];
    return el("div", { class: `appt-entry appt-is-${state}`, "data-id": i.id }, link, ...where, ...answers);
  }

  private async begin(): Promise<void> {
    if (!this.draft) {
      const { calendars, truncated } = await directory(this.api, this.own);
      const today = dayKey(new Date()), { days } = range(this.view, this.anchor);
      this.draft = { title: "", day: days.includes(today) ? today : days[0], from: "10:00", until: "11:00", allDay: false, location: "", repeat: "", attendees: [] };
      this.formBox.replaceChildren(this.form(this.draft, calendars, truncated));
    }
    this.formBox.querySelector<HTMLElement>("input")?.focus?.();
  }

  private end(): void {
    this.draft = null;
    this.asked++;
    this.formBox.replaceChildren();
    (this.controls.add as { focus?: () => void }).focus?.();
  }

  private form(d: Draft, calendars: CalendarName[], truncated: boolean): HTMLElement {
    const status = el("p", { class: "appt-busy", role: "status" });
    /** Asks who is busy at the time of the draft; the newest question counts. */
    const check = async () => {
      const mine = ++this.asked;
      let text = "";
      if (!exists(d)) text = this.t("appointments-calendar-no-such-time");
      else {
        try {
          const busy = await busyDuring(this.api, d);
          const names = calendars.filter((c) => busy.includes(c.id)).map((c) => c.name).join(", ");
          if (names) text = `${this.t("appointments-calendar-busy")} ${names}`;
        } catch (e) {
          // nothing shown would read as "everyone is free"
          const err = e as { description?: string | null; message?: string };
          text = `${this.t("appointments-calendar-busy-unknown")} ${err.description ?? err.message ?? ""}`.trim();
        }
      }
      if (mine === this.asked && this.draft === d) status.replaceChildren(text);
    };
    const typed = (set: (v: HTMLInputElement) => void) => (ev: Event) => set(ev.target as HTMLInputElement);
    const timed = (set: (v: HTMLInputElement) => void) => (ev: Event) => { set(ev.target as HTMLInputElement); void check(); };
    const field = (key: string, attrs: Record<string, unknown>) =>
      el("label", { class: "appt-field" }, this.t(`appointments-calendar-field-${key}`), el("input", { ...attrs, "data-field": key }));
    const repeat = el("select", { "data-field": "repeat", onchange: typed((v) => (d.repeat = v.value as Draft["repeat"])) },
      (["", "DAILY", "WEEKLY", "MONTHLY"] as const).map((r) => el("option", { value: r }, this.t(`appointments-calendar-repeat-${r || "none"}`))));
    const people = calendars.map((c) => el("label", { class: "appt-person" },
      el("input", { type: "checkbox", "data-calendar": c.id, onchange: timed((v) => {
        d.attendees = v.checked ? [...d.attendees, c.id] : d.attendees.filter((x) => x !== c.id);
      }) }), c.name));
    const names = calendars.map((c) => c.name.toLocaleLowerCase());
    const search = calendars.length > 12
      ? [el("label", { class: "appt-field" }, this.t("appointments-calendar-field-search"), el("input", { type: "search", "data-field": "search", oninput: typed((v) => {
          const wanted = v.value.trim().toLocaleLowerCase();
          people.forEach((p, n) => (names[n].includes(wanted) ? p.removeAttribute("hidden") : p.setAttribute("hidden", "")));
        }) }))]
      : [];
    const save = async () => {
      const done = await this.write(async () => {
        const r = request(d, Intl.DateTimeFormat().resolvedOptions().timeZone);
        if (!r) throw new Error(this.t(exists(d) ? "appointments-calendar-incomplete" : "appointments-calendar-no-such-time"));
        await op(this.api, "schedule", r);
        this.anchor = new Date(`${d.day}T12:00:00`);
      });
      if (done) this.end();
    };
    return el("div", { class: "appt-form", role: "group", "aria-label": this.t("appointments-calendar-new") },
      field("title", { type: "text", oninput: typed((v) => (d.title = v.value)) }),
      field("day", { type: "date", value: d.day, onchange: timed((v) => (d.day = v.value)) }),
      field("from", { type: "time", value: d.from, onchange: timed((v) => (d.from = v.value)) }),
      field("until", { type: "time", value: d.until, onchange: timed((v) => (d.until = v.value)) }),
      field("allDay", { type: "checkbox", onchange: timed((v) => (d.allDay = v.checked)) }),
      field("location", { type: "text", oninput: typed((v) => (d.location = v.value)) }),
      el("label", { class: "appt-field" }, this.t("appointments-calendar-field-repeat"), repeat),
      ...search,
      el("div", { class: "appt-people", role: "group", "aria-label": this.t("appointments-calendar-field-attendees") }, people),
      ...(truncated ? [el("p", { class: "appt-hint" }, this.t("appointments-calendar-truncated"))] : []),
      status,
      this.button(this.t("appointments-calendar-save"), () => void save(), true),
      this.button(this.t("appointments-calendar-discard"), () => this.end()));
  }
}
