import { aspect } from "@i3cm/lib";

const appointmentNode = {
  attributes: { title: "title", start: "start", end: "end", firstDay: "firstDay", lastDay: "lastDay", location: "location",
    status: "status", recurrence: "recurrence", organizer: "organizer.name" },
  tabs: {
    attendees: { path: "attendees", columns: { name: "name" } },
    answers: { path: "answers", columns: { calendar: "calendar.name", reply: "reply", repliedAt: "repliedAt", comment: "comment" } },
    guests: { path: "guests", columns: { name: "name", email: "email", reply: "reply" } },
  },
};

/** Upcoming: appointments with times that have not ended, by day. Series stand in their own view. */
export const upcoming = aspect("upcoming", {
  entry: { type: "appointments:Appointment", groupBy: ["start.toString().substring(0, 10)"], where: "recurrence.empty() and status != 'cancelled' and end >= now()" },
  nodes: { "appointments:Appointment": appointmentNode },
});

/** All day: appointments over whole days that have not ended, by first day. */
export const allDay = aspect("allDay", {
  entry: { type: "appointments:Appointment", groupBy: ["firstDay.toString()"], where: "recurrence.empty() and status != 'cancelled' and lastDay >= today()" },
  nodes: { "appointments:Appointment": appointmentNode },
});

/** Series: appointments that repeat. */
export const series = aspect("series", {
  entry: { type: "appointments:Appointment", where: "recurrence.exists() and status != 'cancelled'" },
  nodes: { "appointments:Appointment": appointmentNode },
});

/** The directory of calendars. */
export const calendars = aspect("calendars", {
  entry: { type: "appointments:Calendar" },
  nodes: { "appointments:Calendar": { attributes: { name: "name" } } },
});
