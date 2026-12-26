# Architecture

## Rights come from rooms

The kernel's rights carry no conditions; they act at rooms. The module therefore keeps two rooms per
calendar, below `appointments/calendars`:

| Room | Holds | The owner of the calendar |
|---|---|---|
| `ownRoom` | the appointments the owner organizes | reads and writes (`appointments:organizer`) |
| `invitedRoom` | the appointments the owner is invited to | reads (`appointments:invitee`) |

An appointment is created in the own room of its organizer. The placement rule `atAttendees` places it
in the invited room of every calendar linked at `attendees`, and takes it out when the link ends. No
code hands out rights per appointment. The kernel asks the module's account for `place` on every type an
object carries, so that account holds it on `*` in the module's rooms: an appointment with a task attached
can be shared too, and whoever is invited still reads only the types of this module there.

The calendar of a group has an invited room only. Its members read what lies there, and each answers
with a calendar of their own. Someone who joins the group later sees its earlier invitations as well.

## Who writes what

An organizer has write on the whole appointment, and with it on its parts. Three things must still
come from the module alone, so hooks compare the writing account with the module's own:

- **answers** (`checkAnswers`): nobody answers for someone else;
- **`revision`, `seriesEnd`, `timeChangedAt` and the answer of a guest** (`guardFields`): nobody makes an old answer valid again;
- **calendars** (`checkCalendars`).

`checkAppointments` checks the end state of every order that touches an appointment: its times, its
rule, and that it lies in the own room of its organizer, so that nobody invites in someone else's
name.

## Answers and revisions

An answer names the `revision` it was given to. The hook `onAppointmentStep` counts `revision` when
someone writes a time, the zone or the rule. Answers to an earlier revision stay readable and count as
outstanding. An answer also names the attendee calendar it came through (`via`): it counts only while
that calendar is still invited. The operation `endSeries` writes the rule as the module's account, so it keeps the
answers.

## Series are computed

A series is one object. Its occurrences are computed over wall-clock time in `zone`, so 10 o'clock
stays 10 o'clock when summer time starts. An occurrence moved on its own is an appointment that points
to the series (`changedFrom`, `originalStart`); the series leaves its original start out (`skipped`).

## Busy times

`busyData` first reads the calendars asked for with the caller's rights. Only then it reads
appointments, as the account `busy`, which can read and nothing else. Whoever accepted as a member of an invited group is
busy as long as they belong to it, also through another group. It answers joined periods without
ids, titles or counts.

## Due tasks are asked for, not copied

The calendar page lists open tasks of the module `tasks` assigned to the caller or one of their groups on the
day they are due, with the caller's own rights and through the filter `@tasks:open`. Nothing of them is stored
here. They keep nobody busy, and the appointments neither wait for them nor depend on them. A task tied to a role
and assigned to nobody is not among them, as in the list of one's own tasks in `tasks`.

## What is over is frozen

The schedule `freezePast` freezes appointments some time after their last occurrence, as the account
`freezer`, which can read and freeze and nothing else. There is no way back, so what was entered late or
moved into the past (`timeChangedAt`) stays open as long again. An occurrence moved on its own waits for
its series: a frozen one could no longer be cancelled together with it. The kernel lets a frozen object be
deleted; `guardDelete` refuses that for appointments. An order fails as a whole, so the run asks for each appointment whether it can be frozen (`may`) and leaves out those that are blocked or that
work of another module holds open.

## Reminders remember what was told

The schedule `remindDue` acts as the account `reminder`, which reads appointments and notes what it sent. The
right to send comes from the tenant administrator, for one mailbox. What a person was told of is kept as a list
of occurrences (id and start) at their `Reminder`, not as a point in time: a point in time would miss
whoever is invited at short notice, and an appointment that moved. Entries of what has begun are dropped.

Mails and notes are written in one order, so a run that fails has sent nothing. Since a refused call would fail
every later run as well, the module checks the mailbox and its rights beforehand and stops after some seconds,
long before the kernel would end the order. Reading stops as well: each run starts at another place, so that a
tenant with very many series is read over several runs.

An answer given through a group stays when the person leaves the group. A mail would tell them what they can no
longer read, so the run asks whether they still belong to it.

The module calls `mail` by name and does not list it in `requires`: without it everything else works.

## `concerns` holds ids

What an appointment is about is kept as ids, not as references. A reference keeps its target from being
deleted, and whoever wants to delete a document may not even see the appointment that holds it.
