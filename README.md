# i3cm-appointments

The appointments module of i3cm: calendars of people and groups, appointments with several
participants, answers and series. Other modules may build on it.

i3cm is a base for business applications: it stores versioned objects with rights and offers tasks,
documents and mail as basic functions. This module needs only the base; reminders go out through the module `mail`.

**State:** a first pre-release is being prepared, see the [changelog](CHANGELOG.md). The module needs kernel
0.13.0-alpha.3 or later.

## What it does

- **Calendars.** Everyone who works with appointments opens a calendar. A group may have one too;
  whoever invites it invites its members.
- **Invitations.** Attendees see the appointment in their calendar and accept, accept tentatively or
  decline. Guests without an account are recorded with name and email address.
- **Busy times.** Colleagues who are not invited see when someone is busy, never why.
- **New times.** When the time changes, earlier answers no longer count.
- **Series.** A series is one appointment with a rule. One occurrence can be left out or moved, and a
  series ends at a day without touching what took place.
- **Sharing.** Whoever wants to show more shares what they organize with a colleague or a group.
- **A calendar page.** Day, week and month, with the tasks that are due, answers to invitations, and
  forms for new and existing appointments, with guests, that name who is busy at that time.
- **What is over.** 90 days after its last occurrence an appointment is frozen: it stays readable and can
  be copied, but not changed. The administration sets the number of days, or turns this off.
- **Copies.** An appointment serves as the draft of a new one, with the same people.
- **Reminders.** Whoever wants to gets a mail before an appointment, as long before as they choose. The
  administration sets the mailbox they are sent from.
- **Calendar files.** An appointment can be read as an iCalendar file.

Not there yet: mail to guests, synchronisation with calendars outside.

## Documentation

- [Architecture](docs/architecture.md)
- [Types](docs/developer/types.md) and [operations](docs/developer/operations.md)
- [Profiles for the tenant administrator](docs/tenant-admin/README.md)

## Building

```sh
cd ops
cargo test -p appointments-logic
cargo build --release --target wasm32-wasip2
```

The tests of the calendar page need the frame of the kernel:

```sh
I3CM_FRAME_UI=<kernel>/ui TZ=Europe/Berlin node --experimental-strip-types \
  --import ./test/ui/frame-hook.mjs --test test/ui/*.test.mjs
```

Checking and packing the module needs a checkout of the kernel, see "Module repos" in its developer
documentation.

## License

Apache-2.0, see [LICENSE](LICENSE).
