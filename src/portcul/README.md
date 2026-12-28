# portcul (portcullis)

- Shows each process that listens on a port in a table in the terminal. Move with the arrow keys or `j`/`k`.
  Press `d` or Enter to send SIGTERM to the selected process after a confirmation, and press `r` to read the
  table again. The table refreshes each 2 s, and `--refresh <seconds>` changes the interval (0.1 s or more).
- Press `D` (Shift+D) to send SIGKILL, for a process that ignores SIGTERM. The confirmation is red, and it
  starts with `Force kill (SIGKILL)`. A process cannot ignore SIGKILL, and it cannot save its data first, thus
  try `d` before `D`. No other key sends SIGKILL.
- `portcul list [port]` prints one line for each process and address. `portcul kill <port>` sends SIGTERM to
  each process on the port after a confirmation, and `--yes` skips the confirmation. After the confirmation,
  `kill` reads the list again, and it sends nothing to a process that no longer listens on the port. `list`
  and `kill` exit with status 1 when no process listens on the port, and `kill` also exits with status 1 when a
  kill fails or a process no longer listens.
- To install: `cargo install --git https://github.com/timmattison/tools portcul`
