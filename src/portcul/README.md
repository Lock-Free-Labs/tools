# portcul (portcullis)

- Shows each process that listens on a port in a table in the terminal. Move with the arrow keys or `j`/`k`.
  Press `d` or Enter to send SIGTERM to the selected process after a confirmation, and press `r` to read the
  table again. The table refreshes each 2 s, and `--refresh <seconds>` changes the interval. It takes
  a decimal number, for example `0.5`, and the minimum is 0.1 s.
- The color of a port shows its range. A privileged port (1 to 1023), which often needs root, is yellow. A
  registered port (1024 to 49151) has the default color of the terminal. An ephemeral port (49152 to 65535) has
  the default color too, but dimmed. The selected row is white on gray for each range. If `NO_COLOR` is set,
  the table has no colors.
- Press `D` (Shift+D) to send SIGKILL, for a process that ignores SIGTERM. The confirmation is red, and it
  starts with `Force kill (SIGKILL)`. A process cannot ignore SIGKILL, and it cannot save its data first, thus
  try `d` before `D`. No other key sends SIGKILL.
- Press `/` and type to filter the table. It shows only the rows whose process name or port number contains the
  text: `80` shows port 80 and port 8080. The case of the letters makes no difference. While you type, each
  letter is text, and the arrow keys move the selection. Enter keeps the filter and returns to the normal keys,
  so `d` or Enter then opens the kill confirmation for the selected row. Press `/` again to change the filter.
  Esc clears the filter and returns to the normal keys. With the normal keys and no filter, Esc exits.
- `portcul list [port]` prints one line for each process and address. `portcul kill <port>` sends SIGTERM to
  each process on the port after a confirmation, and `--yes` skips the confirmation. After the confirmation,
  `kill` reads the list again, and it sends nothing to a process that no longer listens on the port. `list`
  and `kill` exit with status 1 when no process listens on the port, and `kill` also exits with status 1 when a
  kill fails or a process no longer listens.
- To install: `cargo install --git https://github.com/timmattison/tools portcul`
