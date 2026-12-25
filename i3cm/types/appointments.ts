import { ns, indexed, partOf, noFreeze, noClone, notClonable, Ref, Text, DateTime, LocalDate, Int, Enum, Formatted, Recurrence } from "@i3cm/lib";
import { Carrier, ModuleConfig, Room } from "@i3cm/base";

/**
 * The calendar of a person or a group. It lies in the directory room, where members of the module
 * read it to invite its owner. It has two rooms that only the module sets: `ownRoom` holds the
 * appointments its owner organizes, `invitedRoom` those the owner is invited to. Whoever owns the
 * calendar writes in the first and reads in the second. The calendar of a group has only the second:
 * a group is invited, its members invite and answer from their own calendars.
 */
@ns("appointments")
@noFreeze
@notClonable
export class Calendar {
  /** The name shown to others: the person or group. */
  @indexed name!: string;
  /** The calendar of a group: it is invited, and its members answer one by one. */
  group!: boolean;
  /** The account or group the calendar belongs to; an owner has at most one. */
  owner!: Ref<Carrier, "calendar", "0..1">;
  /** Set by the module only; missing on the calendar of a group. */
  ownRoom?: Ref<Room, "ownRoomOf", "0..1">;
  /** Set by the module only; the placement rule `atAttendees` puts invitations here. */
  invitedRoom!: Ref<Room, "invitedRoomOf", "0..1">;
}

/**
 * An appointment. It runs either from `start` to `end` or, all day, from `firstDay` to `lastDay`
 * (both inclusive), never both. A series is one appointment with a `recurrence`; its occurrences are
 * computed in `zone`, so that 10 o'clock stays 10 o'clock when summer time starts. The names follow
 * iCalendar (RFC 5545).
 *
 * A clone is a new appointment with the same attendees and guests, none of whom has answered yet.
 * What the module counts starts anew, and the clone of an occurrence moved on its own stands alone.
 */
@ns("appointments")
export class Appointment {
  @indexed title!: string;
  description?: Text<"MD">;
  location?: string;
  @indexed start?: DateTime;
  @indexed end?: DateTime;
  @indexed firstDay?: LocalDate;
  @indexed lastDay?: LocalDate;
  /** IANA name of the time zone, e.g. `Europe/Berlin`; required for a series with times. */
  zone?: string;
  /** `cancelled`: called off; the appointment stays visible as such. */
  @indexed status!: Enum<"confirmed" | "tentative" | "cancelled">;
  /** The appointment keeps nobody busy. */
  free?: boolean;
  /** Counts the changes of its time; written by the module only. Answers given to an earlier revision are outstanding again. */
  @noClone revision?: Int;
  recurrence?: Recurrence;
  /** When the last occurrence of a series with an end is over; written by the module only. */
  @indexed @noClone seriesEnd?: DateTime;
  /** When someone last wrote the time of the existing appointment; written by the module only. */
  @indexed @noClone timeChangedAt?: DateTime;
  /** Starts of occurrences left out: RFC 3339 in UTC, or `YYYY-MM-DD` in an all-day series. */
  skipped?: string[];
  /** The start this appointment had in its series, in the form of `skipped`. */
  @noClone originalStart?: string;
  /** On an occurrence moved on its own: the series it belongs to. */
  @noClone changedFrom?: Ref<Appointment, "changedOccurrences">;
  organizer!: Ref<Calendar, "organized">;
  attendees!: Ref<Calendar, "invitations">[];
  /**
   * What the appointment is about: ids of a project, a document, a customer. Ids, not references: a
   * reference would keep its target from being deleted, by an appointment whoever deletes may not
   * even see.
   */
  @indexed concerns?: string[];
}

/**
 * What an attendee answered. Written only by the module (operation `respond`), so that nobody
 * answers for someone else. It counts for the appointment's `revision` it names. A clone of the
 * appointment leaves it out.
 */
@ns("appointments")
@notClonable
export class Answer {
  @partOf appointment!: Ref<Appointment, "answers">;
  calendar!: Ref<Calendar, "givenAnswers">;
  @indexed reply!: Enum<"accepted" | "tentative" | "declined">;
  repliedAt!: DateTime;
  revision!: Int;
  /** The id of the attendee calendar the invitation came through: the own one or that of a group. The
   *  answer counts while that calendar is still invited. */
  via!: string;
  comment?: string;
}

/** An attendee without an account, recorded with name and mail address. The answer is written by the module only. */
@ns("appointments")
export class Guest {
  @partOf visit!: Ref<Appointment, "guests">;
  name!: string;
  email?: Formatted<"email">;
  @noClone reply?: Enum<"accepted" | "tentative" | "declined">;
  @noClone repliedAt?: DateTime;
  /** The revision of the appointment the reply was given to. */
  @noClone revision?: Int;
}

/**
 * How long before an appointment its owner is reminded by mail. It lies in the own room of the
 * calendar, where neither its owner nor whoever the calendar is shared with reads it: the module
 * writes it (operation `setReminder`) and shows it to its owner (`settingsData`).
 */
@ns("appointments")
@noFreeze
@notClonable
export class Reminder {
  calendar!: Ref<Calendar, "reminder", "0..1">;
  minutes!: Int;
  /** The language of the mails. */
  language!: Enum<"de" | "en">;
  /** Occurrences still to come that a mail was sent for: id and start. */
  sent?: string[];
  /** Why the last mail could not be made: the error id of the module `mail`. */
  problem?: string;
}

/** The module's configuration in the tenant. */
@ns("appointments")
export class Config extends ModuleConfig {
  /** Days after its last occurrence when an appointment is frozen: 90 if empty, never if 0, else at least 30. Freezing cannot be undone. */
  freezeAfterDays?: Int;
  /** The id of the mailbox (`mail:Mailbox`) reminders are sent from; none are sent if empty. */
  reminderMailbox?: string;
}
