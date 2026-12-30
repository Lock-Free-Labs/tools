# portcul (portcullis)

- Shows each process that listens on a TCP port or has a UDP port in a table in the terminal. Move with the
  arrow keys or `j`/`k`. Press `d` or Enter to send SIGTERM to the selected process after a confirmation, and
  press `r` to read the table again. The table refreshes each 2 s, and `--refresh <seconds>` changes the
  interval. It takes a decimal number, for example `0.5`, and the minimum is 0.1 s.
- The `Proto` column shows the protocol of the port: `TCP` or `UDP`. A TCP socket has a row only while it
  listens. UDP has no state that tells a server from a client, thus each UDP socket with a port other than 0
  has a row, and a client such as a web browser has rows too. A process with TCP port 53 and UDP port 53 has two
  rows.
- On a screen of 45 columns or more, the port, the protocol, and the PID are always whole. A process name keeps
  at least 15 columns, and the address gets the columns that stay. At 80 columns, each address is whole, and a
  process name of more than 15 columns loses its end.
- The color of a port shows its range. A privileged port (1 to 1023), which often needs root, is yellow. A
  registered port (1024 to 49151) has the default color of the terminal. An ephemeral port (49152 to 65535) has
  the default color too, but dimmed. The selected row is white on gray for each range. If `NO_COLOR` is set,
  the table has no colors.
- Press `D` (Shift+D) to send SIGKILL, for a process that ignores SIGTERM. The confirmation is red, and it
  starts with `Force kill (SIGKILL)`. A process cannot ignore SIGKILL, and it cannot save its data first, thus
  try `d` before `D`. No other key sends SIGKILL.
- `portcul 8080` shows only port 8080, and `portcul 3000-3999` shows only the ports of the range, with its two
  ends. The number is the whole port, thus `portcul 80` does not show port 8080. The TCP port and the UDP port of
  a number each have a row. The title of the table names the ports, for example `Ports: 3000-3999`.
- A table of selected ports stays open when it has no row, and a process that opens such a port later gets a row.
  No key changes the ports. To see each port again, exit, and run `portcul`.
- Press `/` and type to filter the table. It shows only the rows whose process name or port number contains the
  text: `80` shows port 80 and port 8080. The case of the letters makes no difference. While you type, each
  letter is text, and the arrow keys move the selection. Enter keeps the filter and returns to the normal keys,
  so `d` or Enter then opens the kill confirmation for the selected row. Press `/` again to change the filter.
  Esc clears the filter and returns to the normal keys. With the normal keys and no filter, Esc exits.
- `portcul list [ports]` prints a plain table and exits. It accepts one port or a range too, for example
  `portcul list 3000-3999`. The table has one row for each process, port, protocol, and address, and it shows the
  same TCP and UDP ports as the interactive table. No value loses its end:

  ```text
  Port  Proto  PID   Process          Address
  53    UDP    812   systemd-resolve  127.0.0.53
  80    TCP    1234  nginx            0.0.0.0
  3000  TCP    5678  node             127.0.0.1
  ```

- If the standard output of `portcul` is not a terminal, `portcul` with no subcommand prints the table of
  `portcul list`. Thus `portcul | grep node`, `portcul 3000-3999 | grep node`, and `portcul > ports.txt` work.
- Write the ports after the subcommand. `portcul 3000-3999 list` is an error, because a subcommand does not read
  the ports before it.
- `portcul kill <port>` sends SIGTERM to each process that listens on the TCP port after a confirmation, and
  `--yes` skips the confirmation. It accepts one port, and no range. After the confirmation, `kill` reads the list
  again, and it sends nothing to a process that no longer listens on the port. It never stops a process that has
  only the UDP port of that number, because that process can be a client. To stop one, select its row in the table
  and press `d`.
- `list` exits with status 1 and writes a message to standard error when it has no row to print. `portcul` with no
  subcommand does the same when its standard output is not a terminal. `kill` exits with status 1 when no process
  listens on the TCP port, when a kill fails, or when a process no longer listens.
- To install: `cargo install --git https://github.com/timmattison/tools portcul`
