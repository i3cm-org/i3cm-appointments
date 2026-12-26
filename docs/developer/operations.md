# Operations

Called with `POST /v1/modules/appointments/ops/{operation}`. Calendars and appointments are named by id.

| Operation | Parameters | What it does |
|---|---|---|
| `openCalendar` | — | opens the caller's calendar under the name of the person; again, it changes nothing |
| `openCalendarFor` | `owner` (account or group), `name`? | the same for others, with the profile `appointments:admin` |
| `shareCalendar`, `unshareCalendar` | `with` (a calendar) | lets its owner read what the caller organizes, or ends that |
| `schedule` | `title`, a time, `attendees`?, `guests`? (`[{name, email?}]`), `description`?, `location`?, `zone`?, `recurrence`?, `concerns`?, `free`?, `tentative`? | creates an appointment in the caller's calendar; at most 200 participants, also when some are added later |
| `skipOccurrence` | `id`, `start` | leaves out one occurrence of a series |
| `changeOccurrence` | `id`, `originalStart`, the new time, `title`?, `description`?, `location`? | moves one occurrence; everyone answers it anew |
| `retimeSeries` | `id`, `from` (the start of an occurrence), `start` (on the same day in the zone of the series) and `end`, not both as before, `title`?, `description`?, `location`? | gives the series another time of day from this occurrence on; everyone answers anew. The series ends before it and a new one goes on (`id`, with the old one as `endedSeries`); from the first occurrence on, the series itself changes. Occurrences left out stay left out, those moved on their own keep their time |
| `endSeries` | `id`, `from` (a day or a time after the first occurrence) | ends the series before it and cancels the occurrences from then on that were moved on their own |
| `respond` | `id`, `reply` (`accepted`, `tentative`, `declined`), `comment`? | answers an invitation of the caller or of one of its groups |
| `setReminder` | `minutes`? (5 to 10080), `language`? (German if it starts with `de`, else English) | sets how long before an appointment the caller gets a mail; without `minutes` none any more |

`openCalendar`, `openCalendarFor`, `shareCalendar`, `unshareCalendar`, `retimeSeries`, `endSeries`, `respond`, `setReminder` and `settingsData` run only
on the request of a person, not of an agent or of other code.

What `changeOccurrence` and `retimeSeries` split off a series is a new appointment without the types of other
modules: a task attached to the series stays there.

An appointment is cancelled by writing `status: "cancelled"`. It can be deleted afterwards, or when
nobody else takes part, until it is frozen. References protect their target: a series can be deleted only
together with the occurrences moved on their own, in one order, or after them (`object.referenced`
otherwise). An account or a group that has a calendar cannot be deleted. Deactivate the account instead; for
a group there is no way yet, since a calendar cannot be closed.

The kernel's order operation `clone` copies an appointment, a series with its rule. Pass as `room` the own room of
its organizer's calendar (`ownRoom` of the `appointments:Calendar`). Whoever is invited and clones into their own
calendar is refused with `appointments.not_organizer`. The clone has the same attendees and guests, without any
answer; attendees whose calendars the caller cannot read are left out and counted in `omitted.unreadable`. The clone of an
occurrence moved on its own no longer belongs to the series, and the clone of a frozen appointment is open. The
clone of a series does not take along the occurrences moved on their own; their starts stay left out (`skipped`).
The clone of a cancelled appointment is cancelled until `status` is written.
Calendars and reminders cannot be cloned. A clone refers to its original (`clonedFrom`), which cannot be deleted
while the clone exists, unless the clone is frozen or that link is removed. A task that names an appointment
(`concerns` of a `tasks:Task`) keeps it from being deleted in the same way.

`freezePast` runs as the schedule of the module, once an hour, a portion each time; the operation cannot
be called otherwise. It freezes appointments whose last occurrence ended more than `freezeAfterDays` days ago (90
without a configuration, never with 0, else at least 30) and that were neither created nor given another
time since then. It leaves out those that are blocked or that work of another module still holds open. An
occurrence moved on its own is frozen after its series, a series without an end never. A
frozen appointment refuses every change, and being deleted, with `appointments.frozen` or the kernel's `object.frozen`; its
data sources go on answering, with `frozen: true`.

`remindDue` runs as the schedule of the module, every minute; nobody else can start it. It sends each person
with a reminder one mail with all that begins within their lead time and that they were not told of yet, up to
five minutes early: what they organize, what they are invited to unless they declined, and what a group of
theirs is invited to once they accepted, also tentatively, and as long as they belong to the group. Whole days
count from 8 o'clock of the first day. That hour and the times in the mail are in the time zone of the tenant.
A new start is told again, a new end is not. Titles and places are cut after 200 letters.

The mails go out through `mail:sendRendered`. A run stops after some seconds and answers `more`; the next one
goes on. With the module `mail` 0.16 a run sends about 20 mails, so of more than some 100 people to be reminded
of the same start the last are told late, and those not reached before it starts are not told at all. Reading
ends early as well, after some 2500 series and appointments of the days ahead; each run starts at another place,
so with more of them a reminder comes some minutes late, and with very many and a short lead time maybe not at
all. An address
the module `mail` refuses is noted (`problem` in `settingsData`) and not tried again for the same occurrence.

It sends nothing and answers `problem` while the mailbox cannot be used: `off` (none is configured), `mailbox`
(the account `reminder` cannot read it), `right` (it may not send from it), `smtp` (it has no `smtpServer`)
or `sender` (its sender is not a plain address). `ready` in `settingsData` is then false. Only a retired
mailbox is not noticed beforehand: every run fails with `mail.mailbox_retired`, and nothing is lost or noted.

## Data sources

| Data source | Parameters | Answer |
|---|---|---|
| `busyData` | `calendars` (1 to 50), `from`, `to`, `except`? (an appointment the caller may change, left out) | `{calendars: [{calendar, busy: [{start, end} or {firstDay, lastDay}]}]}` |
| `agendaData` | `from`, `to`, `calendars`?, `cancelled`? | `{calendar, items: [...]}`: the caller's own calendar (`null` without one) and the occurrences in the caller's calendars, with `reply`, `outstanding` and `frozen` |
| `appointmentData` | `id` | the appointment with `mayChange`, `frozen`, `room` (where whoever may change it creates a further guest, else `null`), `attendees`, `throughGroups` (`[{calendar, name, group, reply}]`; the second lists who answered as a member of an invited group) `guests` (`[{id, name, email, reply}]`) and, of a series, `moved` (`[{id, title, location, attendees, guests}]`: the occurrences moved on their own that still stand); only answers to the current time count |
| `settingsData` | — | `{calendar, sharedWith: [{calendar, name}], groupsWithout, reminder: {minutes, problem, ready, address}}`: when the caller is reminded (`ready`: there is a mailbox reminders can be sent from, `address`: the account has a mail address), whom the caller's calendar is shared with, and for `appointments:admin` the groups without a calendar (`null` for others) |
| `calendarFileData` | `id` | `{mediaType, text}`: an iCalendar file (RFC 5545) |

A period is at most 92 days long. A computation covers at most 2000 appointments of the whole tenant that
may take place in the period (for `agendaData`: those the caller reads), every series without an end
included; beyond that it answers `appointments.too_many`.

In a calendar file a series names its time zone by its IANA name, without a `VTIMEZONE`. The file names no `METHOD`.
