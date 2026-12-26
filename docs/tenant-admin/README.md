# For the tenant administrator

1. Assign `appointments:member` to everyone who works with appointments, best through a group. It lets
   them see whose calendars there are.
2. Everyone opens their calendar once (`openCalendar`). Someone with the profile `appointments:admin`
   can do it for others, and for groups: groups without a calendar are listed under *Settings* on the
   calendar page.

| Profile | For | Gives |
|---|---|---|
| `appointments:member` | people | read the directory of calendars, and so invite and ask for busy times |
| `appointments:admin` | administration | open calendars for others, set when past appointments are frozen and which mailbox sends reminders; reads no appointments |

## Past appointments are frozen

90 days after its last occurrence an appointment is frozen, with its answers and guests. Everyone who saw
it still does, but nobody changes or deletes it any more. What was entered later, or moved into the past, stays open for 90 days
from then on. A series without an end is never frozen. **This cannot be undone**: the names and mail
addresses of guests then stay until the operator redacts them. To set another number of days (at least 30), or `0` to
freeze nothing, create the configuration once and change it later like any object:

```json
{"ops": [{"op": "create", "ref": "c", "room": "<id of the room appointments>",
          "types": {"appointments:Config": {"freezeAfterDays": 365}}}]}
```

(`POST /v1/orders`; `GET /v1/rooms` lists the ids of the rooms, `GET /v1/modules/appointments/config`
shows the configuration.) What is frozen already stays frozen.

## Accounts and groups with a calendar stay

An account or a group that has a calendar cannot be deleted (`object.referenced`). Deactivate the account instead.
For a group there is no way yet, since a calendar cannot be closed: open one only for groups that are to last.

## Reminders by mail

Everyone sets under *Settings* on the calendar page how long before an appointment they get a mail. Mails go
to the address of the account. Nothing is sent until you have set this up:

1. Create a mailbox of its own for reminders with the module `mail` (`mail:createMailbox`, with
   `smtpServer`; raise its `sendRate` when many people meet at the same time), and note the ids of the mailbox and its room. **Take no mailbox people work with:** the
   right to send includes reading and changing every mail in it.
2. Assign `mail:sender` at that room to the module's account `reminder`. Its id is the `carrier` of the
   assignment of `appointments:reminder` in `GET /v1/assignments`:

   ```json
   {"profile": "mail:sender", "carrier": "<id of the account>", "room": "<id of the mailbox's room>"}
   ```

   (`POST /v1/assignments`)
3. Write the id of the mailbox to `reminderMailbox` of the configuration (see above).

The mails name title, time and place of appointments and stay in that mailbox. Whoever may read it learns
when everyone meets whom about what, so give nobody else the right to read there.

While something is missing, the calendar page tells everyone who set a reminder that none go out. What is
missing says `problem` in the answer of the schedule, see `remindDue` in the
[operations](../developer/operations.md). Before you retire the mailbox, empty `reminderMailbox`: from a retired
mailbox every run of the schedule fails.

The profiles `organizer`, `invitee` and `reader` are assigned by the module. Do not assign them by hand.

A tenant administrator can read all appointments, as everything else in the tenant.
