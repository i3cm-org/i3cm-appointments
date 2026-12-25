# For the tenant administrator

1. Assign `appointments:member` to everyone who works with appointments, best through a group. It lets
   them see whose calendars there are.
2. Everyone opens their calendar once (`openCalendar`). Someone with the profile `appointments:admin`
   can do it for others, and for groups: groups without a calendar are listed under *Settings* on the
   calendar page.

| Profile | For | Gives |
|---|---|---|
| `appointments:member` | people | read the directory of calendars, and so invite and ask for busy times |
| `appointments:admin` | administration | open calendars for others, set when past appointments are frozen; reads no appointments |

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

The profiles `organizer`, `invitee` and `reader` are assigned by the module. Do not assign them by hand.

A tenant administrator can read all appointments, as everything else in the tenant.
