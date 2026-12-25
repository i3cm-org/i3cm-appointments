# For the tenant administrator

1. Assign `appointments:member` to everyone who works with appointments, best through a group. It lets
   them see whose calendars there are.
2. Everyone opens their calendar once (`openCalendar`). Someone with the profile `appointments:admin`
   can do it for others, and for groups: groups without a calendar are listed under *Settings* on the
   calendar page.

| Profile | For | Gives |
|---|---|---|
| `appointments:member` | people | read the directory of calendars, and so invite and ask for busy times |
| `appointments:admin` | administration | open calendars for others; reads no appointments |

The profiles `organizer`, `invitee` and `reader` are assigned by the module. Do not assign them by hand.

A tenant administrator can read all appointments, as everything else in the tenant.
