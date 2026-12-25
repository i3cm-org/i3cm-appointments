# Types

| Type | What it is |
|---|---|
| `appointments:Calendar` | the calendar of an account or a group (`group`), at most one each; written by the module only |
| `appointments:Appointment` | an appointment or a series |
| `appointments:Answer` | part of an appointment: what one attendee answered; written by the module only |
| `appointments:Guest` | part of an appointment: a participant without an account |
| `appointments:Reminder` | how long before an appointment the owner of a calendar gets a mail (`minutes`, `language`), and what was sent already; written and read by the module only |
| `appointments:Config` | the configuration of the module in the tenant: `freezeAfterDays`, `reminderMailbox` |

## Times

Either `start` and `end`, or `firstDay` and `lastDay` (all day, both inclusive). `skipped` and
`originalStart` name a start as RFC 3339 in UTC without fractions, or as `YYYY-MM-DD` for all day.

## Supported recurrence rules

A subset of RFC 5545; weeks start on Monday.

| Part | Values |
|---|---|
| `FREQ` | `DAILY`, `WEEKLY`, `MONTHLY`, `YEARLY` |
| `INTERVAL` | 1 to 1000 |
| `COUNT` or `UNTIL` | never both; `UNTIL` as a day, a time in UTC (`…Z`) or a time in the zone of the series |
| `BYDAY` | `WEEKLY`: weekdays; `MONTHLY`: weekdays, also with an ordinal (`1TU`, `-1FR`) |
| `BYMONTHDAY` | `MONTHLY` only, also negative (`-1` is the last day) |

The rule must include the start of the appointment itself. A series with times needs `zone`. Days that
do not exist, such as the 31st of a shorter month, are left out.
