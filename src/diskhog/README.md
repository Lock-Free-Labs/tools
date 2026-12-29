# diskhog

- Shows per-process disk I/O usage on macOS in a continuously updating terminal UI. Displays disk bandwidth
  (read/write bytes per second) for all processes. When run with sudo, also shows IOPS (operations per second)
  using fs_usage. Features include configurable refresh rate, process count limits, and keyboard controls (q/Esc to quit).
- `--refresh <seconds>` sets the time between two refreshes. It takes a decimal number from `0.1` to `60`, for
  example `0.5`. The default is 1 second.
- To install: `cargo install --git https://github.com/timmattison/tools diskhog`
