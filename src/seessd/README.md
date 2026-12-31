# seessd (See SSD)

- Shows the SMART values, the write rate, and the requests in flight of 1 to 3 NVMe disks of a Linux
  host, and the write backlog, which is the data that waits in RAM for the disks. On a terminal, it
  shows a [live view](#the-live-view) with a history of the rates, of the requests in flight, and of
  the backlog, with the bytes of the last 1m, 5m, 15m, and 1h, and with the time and the bytes since
  its start. In a pipe, or with `--one-shot`, it takes two readings, prints [one frame](#one-frame)
  with no history, and stops.
- To install: `cargo install --git https://github.com/timmattison/tools seessd`

`smartctl` gives the data that a disk read and wrote as a count of data units, and one data unit is 512,000 bytes. Its scaled value has no decimals above 100 TB, and it shows no rate. `seessd` shows each byte, a scaled value with 2 decimals at each magnitude, and the rate with its history.

A rate does not tell if a disk is busy, or if programs write faster than the disk can take the data. The requests in flight and the backlog of the host show this.

`seessd` starts no other program, and it does not need `smartmontools`.

## Usage

```bash
sudo "$(command -v seessd)"
seessd nvme0
seessd /dev/nvme1 nvme0n1 --units si
seessd --window 2h --interval 5s
seessd --one-shot
```

- `[DISK]...`: The disks, 3 at most, in the order of the screen. `nvme0`, `/dev/nvme0`, and `nvme0n1` all name the controller 0. A name such as `nvme0n1` works only when the host has that device, and with NVMe multipath it names the controller of its path. A disk that you name two times shows one time. The default is each NVMe disk. An unknown name and a fourth disk are errors, and the message lists the disks of the host. On a host with more than 3 disks, name the disks.
- `--one-shot`: Print one frame and stop, also when standard output is a terminal.
- `--interval <DURATION>`: The time between two readings, for example `500ms` or `1s`. The default is `1s`. A value below `250ms` is an error, because a shorter interval gives a rate with too much noise.
- `--window <DURATION>`: The length of the history in the charts of the live view, for example `15m` or `2h`. The default is `15m`. The screen does not name this length. The bytes of the last 1m, 5m, 15m, and 1h, and since the start, do not depend on it. A long window keeps at most about 4,096 samples, and it loses no peak. A window shorter than 10 intervals is an error. One frame has no history, thus the default window does not limit its interval.
- `--units <UNITS>`: `iec` gives KiB, MiB, GiB, and TiB, and it is the default. `si` gives kB, MB, GB, and TB, which are the units of `smartctl` and of the TBW rating of a disk.
- `-V`, `--version`: Print the version, the git hash, and whether the build was clean.
- `-h`: Print the usage. `--help` also describes the blocks of a frame.

Press `q`, `Esc`, or Ctrl-C to stop the live view. The history is in memory only, thus it starts empty at each start of `seessd`.

## The live view

This is the view of one disk with `--interval 10s --window 700s`, 700 seconds after the start, in a terminal of 101 columns:

```
host   Dirty        1.10 GiB  ▁▁▁▁▂▂▂▂▃▃▃▃▄▄▄▄▅▅▅▅▆▆▆▆▇▇▇▇▇▇▇▇▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂▂
       Writeback   10.00 MiB  ▁▁▁▁▂▂▂▂▃▃▃▃▄▄▄▄▅▅▅▅▆▆▆▆▇▇▇▇▅▅▅▅▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁

nvme0  Samsung SSD 990 PRO 4TB   43 °C   spare 100 % (threshold 10 %)   used 3 %
  read      96,640,785,920,000 B    87.89 TiB
  written  104,855,616,512,000 B    95.36 TiB
  write  ▁▁▁▁▂▂▂▂▃▃▃▃▄▄▄▄▅▅▅▅▆▆▆▆▇▇▇▇▇▇▇▇▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄   312.0 MiB/s
  read   ▁▁▁▁▁▁▁▁▁▂▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁     3.0 MiB/s
  written  1m    18.28 GiB  5m    91.40 GiB  15m  ≥238.82 GiB  1h  ≥238.82 GiB  11m 40s   238.82 GiB
  read     1m   180.00 MiB  5m   900.00 MiB  15m    ≥3.48 GiB  1h    ≥3.48 GiB  11m 40s     3.48 GiB
  writes in flight  ▁▁▁▁▁▁▁▁▂▂▂▂▃▃▃▃▄▄▄▄▅▅▅▅▆▆▆▆▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇   76
  reads in flight   ▁▁▁▁▁▁▁▁▁▇▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁    0
```

The block `host` is above the disks. The kernel keeps written data in RAM, and `/proc/meminfo` gives this data only for the whole host, and not for each disk. Thus the block shows one time, also with 3 disks, and it includes the data for a disk that `seessd` does not show.

| Part | Its value |
| --- | --- |
| `Dirty` | The dirty pages: the data that waits for a write. |
| `Writeback` | The pages that the kernel writes to a disk now. |
| Title | The disk, its model, and its temperature. |
| `spare` | The spare blocks that stay. The disk reports a fault when this value is below the threshold. |
| `used` | The part of the rated life that the disk used, as the manufacturer estimates it. It can be above 100 %. |
| `read` and `written` | The bytes that the host read and wrote in the life of the disk: the exact count, and the scaled value. |
| `write` and `read` | The rate: its history and its value of now. |
| `written` and `read`, each with `1m`, `5m`, `15m`, and `1h` | The bytes that the host wrote and read in the last 1, 5, 15, and 60 minutes. `≥` marks a span that is longer than the run. `seessd` then knows only the bytes since its start, and the true value is the same or larger. A reading that started before the span gives only a part of its bytes, which is an estimate, because the counters do not tell when the bytes moved. |
| `written` and `read`, the last field, for example `11m 40s` | The time since the start of `seessd`, and all of the bytes that the host wrote and read in that time. Both go from the first reading of the disk to its newest good reading. After a failed reading, the two stay, and the next good reading adds the time and the bytes of the gap. From 100 days, the time is `>99d`, and the bytes continue. |
| `writes in flight` and `reads in flight` | The requests that the disk did not complete at the newest reading, and their history. |

- **A scaled value drops the digits after its last decimal.** It does not round up, thus it never shows more data than the disk moved.
- **The rate** is the difference between the two newest readings ÷ the measured time between them. If a counter decreases, the difference is 0. The namespaces of one disk sum, also for the requests in flight.
- **The newest column of a history** is at the right edge. A column shows the largest value of its readings, thus a short peak stays visible. A space is a column in which no reading has a value. Each history has the same count of columns, thus a column covers the same time in each row.
- **The height** goes from 0 to the largest value of the row in the window, in 7 equal parts. Thus a steady backlog of 1 GiB with changes of 1 MiB draws a flat line. The two rates of a disk have one scale, thus their heights compare. Each other row has its own scale, and so has each disk.
- **The first frame** comes after two readings that are 250 ms apart, also when the interval is longer.
- **On a narrow terminal**, the end of the title goes to the next line, and so do the last fields of the rows `written` and `read` that do not fit. In a terminal with fewer than 101 columns, the time and the bytes since the start are thus on a line below. The histories go away when fewer than 8 columns stay for them.
- **On a low terminal**, the requests in flight of each disk go away first, and then the bytes of the spans and since the start. Then whole disks go away from the bottom, and a line such as `+2 more disks` gives their count. If the first disk does not fit, it loses its last lines. The first line of the errors and the block `host` stay. A terminal that is too low for these lines shows the first ones of them.

## One frame

With `--one-shot`, and when standard output is not a terminal, `seessd` takes two readings that are one interval apart. Thus it prints the true rates and the bytes between the two readings. The text after the bytes names the interval, or the measured time when the two differ by 1 % or more:

```
host   Dirty       31.52 MiB
       Writeback    1.25 MiB

nvme0  Samsung SSD 990 PRO 4TB   SMART data needs root. Run: sudo "$(command -v seessd)" nvme0
  write    15.7 MiB/s   15.76 MiB in 1s
  read    172.2 MiB/s  172.29 MiB in 1s
  writes in flight    4
  reads in flight     1
```

The backlog and the requests in flight are the values of the second reading.

## When a value is not available

Only root can read the SMART values. Without root, the rates continue, and each block gives the command for root. `sudo` does not search the `PATH` of your shell, thus the command gives the full path of `seessd`.

The backlog and the requests in flight need no root. When the host does not give one of these values, its row shows `n/a`, and the other values continue.

| Text | What to do |
| --- | --- |
| `n/a` in the row `Dirty` or `Writeback` | Run `cat /proc/meminfo`. If the file has no line for the value, the kernel does not give it. If the line is there and the row stays `n/a`, report the problem with the output of the command and of `uname -r`. |
| `n/a` in a row of the requests in flight | Run `cat /sys/block/nvme0n1/inflight` with the name of each namespace of the disk. The file gives the count of the reads and the count of the writes. If each file has the two counts and the row stays `n/a`, report the problem with the output of the command and of `uname -r`. |
| `SMART data needs root. Run: …` | Run the command that the text gives. |
| `No SMART data: cannot open /dev/nvme0: …. Run: ls -l '/dev/nvme0'` | The device file did not open. The command shows if it exists. |
| `No SMART data: cannot read the log page of /dev/nvme0: …. Run: sudo dmesg` | The driver or the disk refused the command. Before `Run:`, the text gives the error of the system or the NVMe status. The command shows the messages of the driver. |
| `No SMART data: the disk does not answer the command for its log page. Run: sudo dmesg` | At each reading, the live view waits at most 200 ms for all disks together. The text stays until a reading finds an answer of this disk. If that answer is late, its error shows for one interval, or its older values show with a red line above the disks. The red line stays until this disk answers in time. The driver ends the command for the log page after 60 s by default, thus the shell can wait for that end after `q`. The command `sudo dmesg` shows the messages of the driver. |
| `No rates: the disk has no block device. Run: sudo dmesg` | The disk has no namespace, thus `seessd` reads no counter of it, and the block has no rows for the bytes of the spans, for the bytes since the start, and for the requests in flight. The driver can remove the device after a fault, and `sudo dmesg` shows its messages. After you make a namespace, start `seessd` again, because it finds the namespaces one time. |
| A red line above the disks, with `Run: …` | The newest reading of the disk failed, and its last good SMART values, rates, and bytes of the spans stay, and so do the time and the bytes since the start. The requests in flight keep no old value. Run the command that the text gives. The next good reading removes the line. If the disk went away and came back, start `seessd` again. If the command works and the line stays, report the problem with the output of the command and of `uname -r`. |
| `… data units are too many for a count of bytes` | The disk gives a count that is not possible. No fix is known. |

An error of a counter in the first two readings ends `seessd` with the exit status 1. A value that shows `n/a` and a SMART value that is not available do not.

## The sources

| Value | Source |
| --- | --- |
| temperature, spare, threshold, used, and the two totals | the SMART / Health Information log page (log `0x02`) of the controller, through the ioctl `NVME_IOCTL_ADMIN_CMD` on `/dev/nvme<N>`. It needs root. |
| the model | `/sys/class/nvme/nvme<N>/model` |
| the rates and the bytes | the fields 3 and 7 of `/sys/block/<device>/stat`, for each namespace of the disk |
| the requests in flight | the two counts of `/sys/block/<device>/inflight`, reads and then writes, for each namespace of the disk |
| `Dirty` and `Writeback` | the lines of these names in `/proc/meminfo` |

`seessd` reads the log page, the counters, and the backlog at each interval. A disk that does not answer gets no second command before its answer. It finds the disks, their models, and their namespaces one time, at its start.

`seessd` shows only NVMe disks, and only on Linux. On each other platform, it prints one line and stops with the exit status 1. [`dca`](../dca/README.md) also shows the limits of the backlog, the time that the disks need to write it, and the devices that are not NVMe disks.
