# runat

- TUI tool to run commands at a specified time with a real-time countdown display. Supports various
  time formats including RFC3339, local time, and time-only (runs today or tomorrow). Shows
  current time, target time, and remaining time with styled output. Press Ctrl-C to cancel.
- A clock time that is past today means tomorrow at that clock time, also when the clocks change in the
  night. If that is 13 hours away or more, `runat` takes the time 12 hours before it. For example,
  `runat 9:00` at 10:00 PM runs at 9:00 AM tomorrow, and `runat 9:00` at 2:00 PM runs at 9:00 PM today.
- To install: `cargo install --git https://github.com/timmattison/tools runat`
