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
| `endSeries` | `id`, `from` (a day or a time after the first occurrence) | ends the series before it and cancels the occurrences from then on that were moved on their own |
| `respond` | `id`, `reply` (`accepted`, `tentative`, `declined`), `comment`? | answers an invitation of the caller or of one of its groups |

`openCalendar`, `openCalendarFor`, `shareCalendar`, `unshareCalendar`, `endSeries`, `respond` and `settingsData` run only
on the request of a person, not of an agent or of other code.

An appointment is cancelled by writing `status: "cancelled"`. It can be deleted afterwards, or when
nobody else takes part.

## Data sources

| Data source | Parameters | Answer |
|---|---|---|
| `busyData` | `calendars` (1 to 50), `from`, `to`, `except`? (an appointment the caller may change, left out) | `{calendars: [{calendar, busy: [{start, end} or {firstDay, lastDay}]}]}` |
| `agendaData` | `from`, `to`, `calendars`?, `cancelled`? | `{calendar, items: [...]}`: the caller's own calendar (`null` without one) and the occurrences in the caller's calendars, with `reply` and `outstanding` |
| `appointmentData` | `id` | the appointment with `mayChange`, `room` (where whoever may change it creates a further guest, else `null`), `attendees`, `throughGroups` (`[{calendar, name, group, reply}]`; the second lists who answered as a member of an invited group) `guests` (`[{id, name, email, reply}]`) and, of a series, `moved` (`[{id, title, location, attendees, guests}]`: the occurrences moved on their own that still stand); only answers to the current time count |
| `settingsData` | — | `{calendar, sharedWith: [{calendar, name}], groupsWithout}`: whom the caller's calendar is shared with, and for `appointments:admin` the groups without a calendar (`null` for others) |
| `calendarFileData` | `id` | `{mediaType, text}`: an iCalendar file (RFC 5545) |

A period is at most 92 days long. A computation covers at most 2000 appointments of the whole tenant that
may take place in the period (for `agendaData`: those the caller reads), every series without an end
included; beyond that it answers `appointments.too_many`.

In a calendar file a series names its time zone by its IANA name, without a `VTIMEZONE`. The file names no `METHOD`.
