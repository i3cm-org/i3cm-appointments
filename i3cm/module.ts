import type { ProfileDef, OperationDef, HookDef, CarrierDef, FilterDef, ScheduleDef } from "@i3cm/lib";

/** Appointments with several participants, for other modules to use. Requires only the base. */
export const module = { name: "appointments", requires: ["base"], version: "0.1.0-alpha.1", minKernel: "0.13.0-beta.1", kernelFeatures: ["clone"] };
/** `directory`: the calendars, readable for every member. `calendars`: two rooms per calendar, made by
 *  the module. `appointments` itself takes an appointment whose last placement would otherwise end. */
export const rooms: string[] = ["appointments", "appointments/directory", "appointments/calendars"];

/**
 * Rights come from rooms. An appointment lies in the own room of its organizer's calendar; the
 * placement rule `atAttendees` puts it into the invited room of each attendee as well. Nobody else
 * reads it: others only learn from `busyData` when someone is busy.
 */
export const profiles: ProfileDef[] = [
  /** Reads the directory of calendars, to invite their owners. Assigned by the tenant administrator. */
  { name: "member", rights: [
    { sign: "+", art: ["read"], types: ["appointments:Calendar"], room: "appointments/directory" } ] },
  /** Assigned by the module to the owner of a calendar at its own room. */
  { name: "organizer", assign: "data", rights: [
    { sign: "+", art: ["read", "write", "create", "delete"], types: ["appointments:Appointment", "appointments:Guest"] },
    { sign: "+", art: ["read"], types: ["appointments:Answer"] } ] },
  /** Assigned by the module to the owner of a calendar at its invited room. */
  { name: "invitee", assign: "data", rights: [
    { sign: "+", art: ["read"], types: ["appointments:Appointment", "appointments:Guest", "appointments:Answer"] } ] },
  /** Assigned by the module at the own room of a calendar to whom its owner shares it with. What the
   *  owner is invited to stays with whoever invited. */
  { name: "reader", assign: "data", rights: [
    { sign: "+", art: ["read"], types: ["appointments:Appointment", "appointments:Guest", "appointments:Answer"] } ] },
  /** Opens calendars for others and sets when past appointments are frozen. Reads no appointments. */
  { name: "admin", includes: ["appointments:member"], rights: [
    { sign: "+", art: ["create"], types: ["appointments:Calendar"], room: "appointments/directory" },
    { sign: "+", art: ["read", "write", "create"], types: ["appointments:Config", "base:ModuleConfig"], room: "appointments" },
    // Group: a right on Carrier does not show the name of a group
    { sign: "+", art: ["read"], types: ["base:Carrier", "base:Group"], room: "root" } ] },
  /** Only for the module's account: keeps calendars with their rooms and assignments, places
   *  invitations and writes answers. */
  { name: "system",
    selfService: "module account: makes calendars and writes answers inside operations that check the caller first",
    rights: [
    { sign: "+", art: ["read", "write", "create"], types: ["appointments:Calendar"], room: "appointments/directory" },
    { sign: "+", art: ["read", "create"], types: ["base:Room"], room: "appointments" },
    // grant does not cover read; without it the module would not find the assignments it made
    { sign: "+", art: ["read", "grant"], types: ["base:Assignment"], room: "appointments/calendars" },
    // delete: the kernel lets an account assign only rights it holds itself (profile organizer)
    { sign: "+", art: ["read", "write", "create", "delete", "place", "remove"], types: ["appointments:Appointment", "appointments:Guest", "appointments:Answer"], room: "appointments" },
    // atAttendees: the kernel asks for place on every type of the object, also on those other modules
    // attached to it (a task); without it nobody could be invited to such an appointment any more
    { sign: "+", art: ["place"], types: ["*"], room: "appointments" },
    { sign: "+", art: ["read", "write", "create", "delete"], types: ["appointments:Reminder"], room: "appointments/calendars" },
    { sign: "+", art: ["read"], types: ["appointments:Config", "base:ModuleConfig"], room: "appointments" },
    { sign: "+", art: ["read"], types: ["base:Carrier", "base:Group", "base:Account", "base:Person"], room: "root" } ] },
  /** Only for the module's second account: reads to compute busy times, and can grant nothing. */
  { name: "busyReader", rights: [
    { sign: "+", art: ["read"], types: ["appointments:Calendar", "appointments:Appointment", "appointments:Answer"], room: "appointments" },
    // who left a group is no longer busy with its appointments
    { sign: "+", art: ["read"], types: ["base:Account", "base:Group", "base:GroupMembership"], room: "root" } ] },
  /** Only for the module's third account: freezes what is long over, and can neither write nor grant. */
  { name: "freezer", rights: [
    { sign: "+", art: ["read", "freeze"], types: ["appointments:Appointment", "appointments:Guest", "appointments:Answer"], room: "appointments" },
    { sign: "+", art: ["read"], types: ["appointments:Config", "base:ModuleConfig"], room: "appointments" } ] },
  /** Only for the module's fourth account: reads what is due and notes what it sent. The right to send
   *  (`mail:sender` at the room of one mailbox) comes from the tenant administrator. */
  { name: "reminder", rights: [
    { sign: "+", art: ["read"], types: ["appointments:Calendar", "appointments:Appointment", "appointments:Answer", "appointments:Config", "base:ModuleConfig"], room: "appointments" },
    { sign: "+", art: ["read", "write"], types: ["appointments:Reminder"], room: "appointments/calendars" },
    { sign: "+", art: ["read"], types: ["base:Account", "base:Group", "base:GroupMembership"], room: "root" } ] },
];
/** The module's own accounts. The first one runs the placement rule and the checks. */
export const carriers: CarrierDef[] = [ { name: "system", profiles: ["system"] }, { name: "busy", profiles: ["busyReader"] }, { name: "freezer", profiles: ["freezer"] }, { name: "reminder", profiles: ["reminder"] } ];

/** Puts an appointment into the invited room of every attendee, and takes it out again. */
export const placements = [
  { name: "atAttendees", type: "appointments:Appointment", on: "attendees", action: "place", target: "attendees.invitedRoom", fallback: "@appointments" },
];

export const filters: Record<string, FilterDef> = {
  /** Appointments that take place. */
  active: { type: "appointments:Appointment", where: "status != 'cancelled'" },
};

/**
 * Code in ops/.
 * - openCalendar opens the caller's calendar, openCalendarFor one for another account or a group
 *   (profile admin). Both hand out rights, so only a person starts them.
 * - shareCalendar lets another account or a group read what the caller organizes, unshareCalendar
 *   ends it.
 * - schedule invites; skipOccurrence and changeOccurrence change one occurrence of a series. They act
 *   with the caller's rights.
 * - retimeSeries gives a series another time of day from one occurrence on; earlier ones keep theirs.
 * - endSeries ends a series at a day: what took place stays, later occurrences moved on their own
 *   are cancelled, and answers stay valid.
 * - respond checks that the caller is invited and writes the answer as the module's account.
 * - setReminder sets how long before an appointment the caller gets a mail; remindDue sends what is
 *   due through the module `mail`; the schedule runs it.
 * - freezePast freezes appointments long over; the schedule runs it. guardConfig checks the number of days.
 * - busyData tells when calendars are busy, without saying why; agendaData lists the caller's
 *   occurrences in a period; appointmentData gives one appointment with its attendees and their
 *   answers, settingsData whom the caller's calendar is shared with; calendarFileData gives an
 *   appointment as an iCalendar file.
 * - guardFields keeps `revision`, `seriesEnd`, `timeChangedAt` and the answer of a guest for the module's account.
 *   onAppointmentStep counts `revision` when an update writes the time, and notes when a series ends. checkAppointments,
 *   checkAnswers and checkCalendars check the end state of each order; guardDelete keeps an
 *   appointment with participants from being deleted before it is cancelled, and a frozen one for good.
 */
export const operations: OperationDef[] = [
  { name: "openCalendar", impersonates: ["system"], humanOnly: true },
  { name: "openCalendarFor", impersonates: ["system"], humanOnly: true },
  { name: "shareCalendar", impersonates: ["system"], humanOnly: true },
  { name: "unshareCalendar", impersonates: ["system"], humanOnly: true },
  { name: "schedule" },
  { name: "skipOccurrence" },
  { name: "changeOccurrence" },
  { name: "retimeSeries", impersonates: ["system"], humanOnly: true },
  { name: "endSeries", impersonates: ["system"], humanOnly: true },
  { name: "respond", impersonates: ["system"], humanOnly: true },
  { name: "setReminder", impersonates: ["system"], humanOnly: true },
  { name: "remindDue", impersonates: ["system", "reminder"] },
  { name: "freezePast", impersonates: ["system", "freezer"] },
  { name: "guardConfig", hookOnly: true },
  { name: "busyData", impersonates: ["busy"], dataSource: true },
  { name: "agendaData", dataSource: true },
  { name: "appointmentData", dataSource: true },
  { name: "settingsData", impersonates: ["system", "reminder"], humanOnly: true, dataSource: true },
  { name: "calendarFileData", dataSource: true },
  { name: "onAppointmentStep", impersonates: ["system"], hookOnly: true },
  { name: "guardFields", impersonates: ["system"], hookOnly: true },
  { name: "checkAppointments", hookOnly: true },
  { name: "checkAnswers", hookOnly: true },
  { name: "checkCalendars", hookOnly: true },
  { name: "guardDelete", hookOnly: true },
];
export const hooks: HookDef[] = [
  { type: "appointments:Config", on: "create", phase: "before", op: "guardConfig" },
  { type: "appointments:Config", on: "update", phase: "before", op: "guardConfig" },
  { type: "appointments:Appointment", on: "create", phase: "before", op: "guardFields" },
  { type: "appointments:Appointment", on: "update", phase: "before", op: "guardFields" },
  { type: "appointments:Guest", on: "create", phase: "before", op: "guardFields" },
  { type: "appointments:Guest", on: "update", phase: "before", op: "guardFields" },
  { type: "appointments:Appointment", on: "create", phase: "after", op: "onAppointmentStep" },
  { type: "appointments:Appointment", on: "update", phase: "after", op: "onAppointmentStep" },
  { type: "appointments:Appointment", on: "delete", phase: "before", op: "guardDelete" },
  { type: "appointments:Appointment", phase: "transaction", on: ["create", "update", "attach", "link", "unlink", "part"], op: "checkAppointments" },
  { type: "appointments:Answer", phase: "transaction", on: ["create", "update", "attach", "detach", "delete", "link", "unlink"], op: "checkAnswers" },
  { type: "appointments:Calendar", phase: "transaction", on: ["create", "update", "attach", "detach", "delete"], op: "checkCalendars" },
];
/** Each run takes a portion; what is left waits for the next one. */
export const schedules: ScheduleDef[] = [
  { op: "freezePast", rrule: "FREQ=HOURLY;BYMINUTE=20" },
  { op: "remindDue", rrule: "FREQ=MINUTELY" },
];
