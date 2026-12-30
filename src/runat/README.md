# runat

- TUI tool to run commands at a specified time with a real-time countdown display. Supports various
  time formats including RFC3339, local time, and time-only (runs today or tomorrow). Shows
  current time, target time, and remaining time with styled output. Press Ctrl-C to cancel.
- A clock time that is past today means tomorrow at that clock time, also when the clocks change in the
  night. For example, `runat 9:00` at 10:00 PM runs at 9:00 AM tomorrow.
- If a clock time is 13 hours away or more, today or tomorrow, `runat` takes the time 12 hours before it.
  For example, `runat 9:00` at 2:00 PM runs at 9:00 PM today, and `runat 15:00` at 1:00 AM runs at 3:00 AM
  today. To prevent this step, give the date too: `runat "2026-06-15 15:00"`.
- To install: `cargo install --git https://github.com/timmattison/tools runat`
