# Changelog

Notable changes per version of the `appointments` module, newest first. i3cm is not stable before 1.0;
read the entry of every version you skip.

## 0.1.0-alpha.1 (unreleased)

First version, a pre-release. Needs kernel 0.13.0-beta.1 or later. The component is built against WIT
`i3cm:module@0.12.0`.

- Calendars of people and groups; whoever invites a group invites its members.
- Appointments with attendees, answers, guests without an account, and series of which single occurrences
  can be moved or left out. A series can go on at another time of day from one occurrence on. A new time
  makes earlier answers outstanding.
- Colleagues see when someone is busy, never why. Sharing a calendar shows what its owner organizes, not
  what they are invited to.
- A calendar page with day, week and month, forms that name who is busy, copies, and the open tasks of the
  module `tasks` on the day they are due.
- The kernel's `clone` copies an appointment with its attendees and guests, without their answers.
- Reminders by mail through the module `mail` (0.16.0-alpha.1 or later), once the administration has set up a
  mailbox for them.
- Appointments are frozen 90 days after their last occurrence, unless configured otherwise. This is on from
  the start and cannot be undone: a frozen appointment is neither changed nor deleted.

Known limits:

- Guests get no mail yet, nor does someone who is uninvited.
- A calendar cannot be closed, so a group that has one cannot be deleted.
- The weekday or the rule of a series is changed by ending it and starting a new one.
- With the module `tasks` active, its own calendar stands in the menu as well.
- In tenants with very many appointments `busyData` and the calendar page refuse periods with more than 2000
  candidates.
- A run sends about 20 reminders a minute. With large meetings or very many appointments some come late, in
  the extreme not at all (see `docs/developer/operations.md`).
- Empty `reminderMailbox` before you retire that mailbox: every run fails otherwise.
