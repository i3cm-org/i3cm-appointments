import { I3cmElement, el } from "@i3cm/ui";
import { appointmentForm, settingsForm, type Desk } from "./calendar-forms.ts";
import { agenda, byDay, copyOf, dayKey, daysOf, directory, draftOf, dues, op, range, shift, type Detail, type Draft, type Due, type Item, type Reply, type Settings, type View } from "./calendar-model.ts";

/** Where a click on an entry goes: the object in the built-in view `_id`. */
export function objectAddress(id: string): string {
  return `#${new URLSearchParams({ a: "_id", n: `o:${id}` })}`;
}

const REPLIES: Reply[] = ["accepted", "tentative", "declined"];

/**
 * `<appointments-calendar>`: the caller's appointments as a month, a week or a day, with answers to open
 * invitations, a form for new appointments and for those the caller organizes, and the settings of
 * the calendar. What is due stands at the top of its day: open tasks of the caller and of their
 * groups. Without a calendar it offers to open one. The attribute `view` starts with `month` or `day`; the week is the default. A click on a
 * date opens its day, where every entry has its buttons.
 *
 * The toolbar, the notes, the form and the grid are nodes that stay; drawing anew replaces the
 * content of the grid, so that neither the focus nor what someone typed gets lost.
 */
export class CalendarElement extends I3cmElement {
  view: View = "week";
  anchor: Date = new Date();
  private own: string | null = null;
  private seq = 0;
  /** The form that is open: `add`, `settings`, or the id of an appointment with its occurrence
   *  (and `copy`). */
  private formOpen: string | null = null;
  /** Counts the forms, so that one closed meanwhile neither closes nor redraws the next. */
  private formNo = 0;
  private working = false;
  private bar: HTMLElement | null = null;
  private heading!: HTMLElement;
  private controls!: Record<"back" | "on" | View | "add" | "settings", HTMLElement>;
  private notes!: HTMLElement;
  private formBox!: HTMLElement;
  private body!: HTMLElement;
  private dueLine!: HTMLElement;
  private remark: string | null = null;
  /** Where the tasks of each day shown go. */
  private slots = new Map<string, HTMLElement>();
  private lastDues: { shown: string; text: string; items: Map<string, Due[]> } | null = null;

  override update(): void {
    if (!this.api) return;
    if (!this.bar) {
      const start = this.getAttribute("view");
      this.view = start === "month" || start === "day" ? start : "week";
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
      day: button(this.t("appointments-calendar-day"), go(() => (this.view = "day"))),
      week: button(this.t("appointments-calendar-week"), go(() => (this.view = "week"))),
      month: button(this.t("appointments-calendar-month"), go(() => (this.view = "month"))),
      add: this.button(this.t("appointments-calendar-new"), () => void this.act(() => this.begin()), true),
      settings: button(this.t("appointments-calendar-settings"), () => void this.act(() => this.open("settings", (desk) => this.settings(desk)))),
    };
    this.heading = el("strong", { class: "appt-title", "aria-live": "polite" });
    const { back, on, day, week, month, add, settings } = this.controls;
    this.bar = el("div", { class: "appt-toolbar" }, back,
      button(this.t("appointments-calendar-today"), go(() => (this.anchor = new Date()))), on, this.heading, day, week, month, add, settings);
    this.notes = el("div", { class: "appt-notes", role: "alert" });
    this.formBox = el("div", { class: "appt-form-box" });
    this.dueLine = el("div", { class: "appt-hint", role: "status" });
    this.body = el("div", { class: "appt-body" });
    this.replaceChildren(this.bar, this.notes, this.formBox, this.dueLine, this.body);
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
      if (calendar) void this.fillDues(from, to, mine);
      else this.dueNote(null);
    } catch (e) {
      if (mine !== this.seq) return;
      this.body.replaceChildren();
      this.dueNote(null);
      this.problem(e);
    }
  }

  /** Adds what is due once it is read: the appointments neither wait for it nor depend on it. What was
   *  read last for the same days stands there meanwhile. */
  private async fillDues(from: Date, to: Date, mine: number): Promise<void> {
    const shown = `${from.getTime()} ${to.getTime()}`;
    const draw = (items: Map<string, Due[]>) => { for (const [day, slot] of this.slots) slot.replaceChildren(...(items.get(day) ?? []).map((d) => this.due(d))); };
    const before = this.lastDues?.shown === shown ? this.lastDues : null;
    if (before) draw(before.items);
    try {
      const { items, truncated } = await dues(this.api, from, to);
      if (mine !== this.seq) return;
      const text = JSON.stringify([...items]);
      // drawn again only when it changed: a link in it may have the focus
      if (before?.text !== text) draw(items);
      this.lastDues = { shown, text, items };
      this.dueNote(truncated ? "due-truncated" : null);
    } catch (e) {
      if (mine !== this.seq) return;
      this.lastDues = null;
      draw(new Map());
      // without the module tasks nothing is due
      this.dueNote((e as { error_id?: string }).error_id === "type.unknown" ? null : "due-unknown");
    }
  }

  /** A remark on the tasks, apart from the errors: said once, not with every drawing. */
  private dueNote(which: string | null): void {
    if (this.remark === which) return;
    this.remark = which;
    this.dueLine.replaceChildren(...(which ? [this.t(`appointments-calendar-${which}`)] : []));
  }

  private show(control: "add", visible: boolean): void {
    if (visible) this.controls[control].removeAttribute("hidden");
    else this.controls[control].setAttribute("hidden", "");
  }

  private label(from: Date, to: Date): void {
    const month = this.view === "month";
    const fmt = new Intl.DateTimeFormat(this.lang || undefined, month ? { month: "long", year: "numeric" } : this.view === "day" ? { weekday: "long", day: "numeric", month: "long", year: "numeric" } : { day: "numeric", month: "short", year: "numeric" });
    const last = new Date(to.getFullYear(), to.getMonth(), to.getDate() - 1);
    this.heading.replaceChildren(this.view !== "week" ? fmt.format(this.anchor) : `${fmt.format(from)} – ${fmt.format(last)}`);
    for (const v of ["day", "week", "month"] as const) {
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

  /** A task that is due: it leads to the task, where it is worked on. */
  private due(d: Due): HTMLElement {
    const at = d.at ? ` ${new Intl.DateTimeFormat(this.lang || undefined, { hour: "2-digit", minute: "2-digit" }).format(new Date(d.at))}` : "";
    const text = `${this.t(`appointments-calendar-${d.deadline ? "deadline" : "due"}`)}${at}: ${d.title}`;
    return el("div", { class: `appt-entry appt-due${d.deadline ? " appt-deadline" : ""}`, "data-task": d.id },
      el("a", { class: "appt-entry-title", href: objectAddress(d.id), title: text }, text));
  }

  private grid(days: string[], items: Map<string, Item[]>): HTMLElement {
    this.slots = new Map(days.map((d) => [d, el("div", { class: "appt-dues" })]));
    const weekday = new Intl.DateTimeFormat(this.lang || undefined, { weekday: "short" });
    const full = new Intl.DateTimeFormat(this.lang || undefined, { weekday: "long", day: "numeric", month: "long" });
    const today = dayKey(new Date());
    const month = this.anchor.getMonth();
    const single = this.view === "day";
    const show = (date: Date) => {
      this.anchor = date;
      this.view = "day";
      const drawn = this.refresh(), mine = this.seq;
      void drawn.then(() => {
        // the date pressed is gone with the grid; whoever went on elsewhere keeps the focus
        const at = document.activeElement;
        if (mine === this.seq && (!at || at === document.body || !at.isConnected)) (this.controls.day as { focus?: () => void }).focus?.();
      });
    };
    // the heading of a single day names it already
    const head = single ? [] : days.slice(0, 7).map((d) => el("div", { class: "appt-weekday", "aria-hidden": "true" }, weekday.format(new Date(`${d}T12:00:00`))));
    const cells = days.map((d) => {
      const date = new Date(`${d}T12:00:00`);
      const cls = ["appt-day", d === today ? "appt-today" : "", this.view === "month" && date.getMonth() !== month ? "appt-other" : ""].filter(Boolean).join(" ");
      return el("div", { class: cls, "data-day": d, role: "group", "aria-label": full.format(date) },
        ...(single ? [] : [el("button", { class: "appt-date", type: "button", "aria-label": `${this.t("appointments-calendar-show-day")}: ${full.format(date)}`, onclick: () => show(date) }, String(date.getDate()))]),
        this.slots.get(d)!,
        (items.get(d) ?? []).map((i) => this.entry(i, d, days[0])));
    });
    return el("div", { class: `appt-grid appt-by-${this.view}` }, head, cells);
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
    const detail = this.view !== "month" && begins;
    const where = detail && i.location ? [el("div", { class: "appt-where" }, i.location)] : [];
    const answer = async (r: Reply) => {
      const done = await this.write(() => op(this.api, "respond", { id: i.id, reply: r }));
      // the button pressed is gone; the appointment it belonged to is where to go on
      if (done) this.body.querySelector<HTMLElement>(`[data-id="${i.id}"] a`)?.focus?.();
    };
    const answers = detail && i.invited && !i.frozen && i.status !== "cancelled"
      ? [el("div", { class: "appt-answers" }, REPLIES.filter((r) => r !== i.reply).map((r) => {
          const text = this.t(`appointments-calendar-reply-${r}`);
          return this.button(text, () => void answer(r), false, `${text}: ${i.title}`);
        }))]
      : [];
    const edit = this.t("appointments-calendar-edit");
    const copy = this.t("appointments-calendar-copy");
    const change = detail && i.organizes
      ? [el("div", { class: "appt-answers" },
          ...(i.frozen || i.status === "cancelled" ? [] : [this.button(edit, () => void this.act(() => this.edit(i)), false, `${edit}: ${name}`)]),
          this.button(copy, () => void this.act(() => this.copy(i)), false, `${copy}: ${name}`))]
      : [];
    return el("div", { class: `appt-entry appt-is-${state}`, "data-id": i.id }, link, ...where, ...answers, ...change);
  }

  /** Opens a form. Only one is open at a time: with another one open it says so and goes there, so
   *  that nothing typed gets lost. */
  private async open(which: string, make: (desk: Desk) => Promise<HTMLElement>): Promise<void> {
    if (this.formOpen === null) {
      const form = await make(this.desk(++this.formNo));
      this.formOpen = which;
      this.formBox.replaceChildren(form);
    } else if (this.formOpen !== which) {
      this.notes.replaceChildren(el("p", { class: "appt-hint" }, this.t("appointments-calendar-one-form")));
    }
    // the settings begin with taking back a share: there the form itself gets the focus
    const first = this.formOpen === "settings" ? null : this.formBox.querySelector<HTMLElement>("[data-field]");
    (first ?? this.formBox.querySelector<HTMLElement>(".appt-form"))?.focus?.();
  }

  private begin(): Promise<void> {
    return this.open("add", async (desk) => {
      const { calendars, truncated } = await directory(this.api, this.own);
      const today = dayKey(new Date()), { days } = range(this.view, this.anchor);
      const draft: Draft = { title: "", day: days.includes(today) ? today : days[0], last: "", from: "10:00", until: "11:00", allDay: false, location: "", repeat: "", attendees: [], guests: [] };
      return appointmentForm(desk, draft, calendars, truncated);
    });
  }

  private edit(i: Item): Promise<void> {
    return this.open(`${i.id} ${i.occurrence}`, async (desk) => {
      const [detail, { calendars, truncated }] = await Promise.all([
        op<Detail>(this.api, "appointmentData", { id: i.id }), directory(this.api, this.own)]);
      return appointmentForm(desk, draftOf(i, detail), calendars, truncated, { item: i, detail });
    });
  }

  /** A new appointment like this one; nothing is written before the form is saved. */
  private copy(i: Item): Promise<void> {
    return this.open(`${i.id} ${i.occurrence} copy`, async (desk) => {
      const [detail, { calendars, truncated }] = await Promise.all([
        op<Detail>(this.api, "appointmentData", { id: i.id }), directory(this.api, this.own)]);
      // a long directory is cut off: whoever was invited stays in the list
      const list = [...detail.attendees.filter((a) => a.name !== null && !calendars.some((c) => c.id === a.calendar))
        .map((a) => ({ id: a.calendar, name: a.name! })), ...calendars];
      return appointmentForm(desk, copyOf(i, detail, list, dayKey(new Date())), list, truncated);
    });
  }

  private async settings(desk: Desk): Promise<HTMLElement> {
    const mine = this.formNo;
    const [s, { calendars, truncated }] = await Promise.all([op<Settings>(this.api, "settingsData", {}), directory(this.api, this.own)]);
    return settingsForm(desk, s, calendars, truncated, async () => {
      const open = () => this.formOpen === "settings" && this.formNo === mine;
      if (!open()) return;
      await this.act(async () => {
        const form = await this.settings(desk);
        if (open()) this.formBox.replaceChildren(form);
      });
      if (open()) this.formBox.querySelector<HTMLElement>(".appt-form")?.focus?.();
    });
  }

  private desk(no: number): Desk {
    return {
      api: this.api, lang: this.lang, t: (k) => this.t(k),
      button: (...a) => this.button(...a),
      write: (what) => this.write(what),
      show: (day) => (this.anchor = new Date(`${day}T12:00:00`)),
      // while it writes nothing closes: a form gone would look as if nothing had been written
      end: () => { if (this.formNo === no && this.formOpen !== null && !this.working) this.end(); },
    };
  }

  /** Closes the form; the focus goes back to where it was opened. */
  private end(): void {
    const from = this.formOpen;
    this.formOpen = null;
    this.formBox.replaceChildren();
    this.notes.replaceChildren();
    const back = from === "settings" ? this.controls.settings
      : from === "add" ? this.controls.add : this.body.querySelector<HTMLElement>(`[data-id="${from?.split(" ")[0]}"] a`) ?? this.controls.add;
    (back as { focus?: () => void }).focus?.();
  }
}
