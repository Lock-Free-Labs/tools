# dca (Draining Cache Analyzer)

- Tells how much data waits in the RAM of a Linux host for its disks, and how long the disks need to
  write it. On a terminal, it shows a [live view](#the-live-view) with the history of the backlog, of the
  requests in flight, and of the time to drain. In a pipe, or with `--one-shot` or `--format json`, it
  takes two readings one interval apart, prints one report as text or as JSON, and stops.
- To install: `cargo install --git https://github.com/timmattison/tools dca`

When programs write faster than a disk can take the data, the kernel keeps the data in RAM as dirty pages. When this backlog gets to a limit, each program that writes must wait. `atop` shows the dirty memory, but not the limits or a time. `btop` and `iostat` show the rate of each disk, but not the data that waits. `dca` does the calculation: (`Dirty` + `Writeback`) ÷ the write rate.

`dca` reads only files: `/proc/meminfo`, `/proc/vmstat`, and the files `stat` and `inflight` of each device in `/sys/block`. It needs no root, and it starts no other program.

## Usage

```bash
dca
dca --window 2h --interval 5s
dca --one-shot
dca --device nvme0n1 --device sda
dca --format json
```

- `--one-shot`: Print one report and stop, also when standard output is a terminal.
- `--interval <DURATION>`: The time between two readings, for example `500ms` or `1s`. The default is `1s`. A value below `250ms` is an error, because a shorter interval gives a rate with too much noise.
- `--window <DURATION>`: The length of the history of the live view, for example `15m` or `2h`. The default is `15m`. A long window keeps at most about 4,096 samples, and a peak stays visible. A window shorter than 10 intervals is an error. The report has no history, thus the default window does not limit its interval.
- `--device <NAME>`: A device of `/sys/block` to read. Give the flag again for each more device. The default is each physical disk.
- `--format <FORMAT>`: `human` gives one value on each line, and it is the default. `json` gives one JSON object, and it always gives the report, also on a terminal.
- `-V`, `--version`: Print the version, the git hash, and whether the build was clean.
- `-h`: Print the usage. `--help` also describes each row and each glyph of the live view.

## The live view

When standard output is a terminal, `dca` takes a reading each interval and draws the frame again. This is the frame of `dca --window 10s` on a disk that writes the last part of a backlog:

```
dca · draining                             1:32:23 PM

 Dirty             512 MiB  ▁▂▄▇▇▆▅▄▃▂
 Writeback          10 MiB  ▇▇▇▇▇▇▇▇▇▇
 Time to drain          3s  ▁▂▄▇▇▆▅▄▃▂  trend 2s
 nvme0n1 reads           0  ▁▁▁▁▁▁▁▁▁▁
 nvme0n1 writes         16  ▁▂▄▇▇▆▅▄▃▂

 write 138 MiB/s · read 0 B/s
 limits 2 GiB and 8 GiB · writers wait above 5 GiB
 10s
```

Press `q`, `Esc`, or Ctrl-C to stop. The history is in memory only, thus it starts empty at each start of `dca`.

| Row | Its value |
| --- | --- |
| Header | [The state](#the-states) on the left, and the local time on the right. When writers wait, the header adds `writers wait` in red. If the disks write, it also adds the time until writes resume. |
| `Dirty` | The dirty pages: the data that waits for a write. |
| `Writeback` | The pages that the kernel writes to a disk now. |
| `Time to drain` | The time that the disks need to write both, if no program writes more data. It is `none` in the states `held` and `stalled`. `trend` gives [the time to drain at the trend](#the-trend), or `steady`, or `growing`. |
| `<name> reads` | The read requests in flight at the device. |
| `<name> writes` | The write requests in flight at the device. |
| Footer | The write rate and the read rate of all of the devices, the background limit and the hard limit, the freerun ceiling, and the window. |

After its value, each row draws its history. All of the columns together cover the window, and the newest column is at the right edge. A column shows the largest value of its readings, thus a short peak stays visible.

| Glyph | Meaning |
| --- | --- |
| `▁` to `▇` | The level, in 7 equal parts from 0 to the largest value of the row. Each row has its own scale. In the row `Time to drain`, the states `clear` and `held` draw `▁`. |
| A red glyph | Only in the row `Dirty`: in this column, the backlog was above the freerun ceiling, thus writers waited. |
| `╳` | Only in the row `Time to drain`: in this column, the state was `stalled`, thus no time applies. |
| A space | The column has no reading. At the start, each column before the first reading is a space. A column that covers less time than one interval can be a space too. |

- **The rates and the trend** cover the time from the oldest reading of the last 5 seconds, because a rate over 1 second has too much noise. If the interval is longer than 5 seconds, they cover one interval.
- **The first frame** comes after two readings that are 250 ms apart, also when the interval is longer.
- **If a reading fails**, its error is in red above the rows, and the last good values stay. The next good reading removes the error.
- **On a narrow terminal**, the sparklines go away when fewer than 8 columns stay for them. The header loses its clock when its other text needs the columns.
- **On a low terminal**, the last devices go away first, and a line such as `+2 more devices` gives their count. Then the footer goes away, and last the error of a reading that failed. The header and the first three rows stay.

## The report

`dca --one-shot` prints a report for a person:

```
State                       draining
Dirty pages                 1.7 GiB
Writeback pages             8 MiB
Backlog                     1.7 GiB
Background limit            2 GiB
Freerun ceiling             5 GiB
Hard limit                  8 GiB
Write rate                  138 MiB/s
Read rate                   0 B/s
Time to drain               12s
Trend                       falling
Time to drain at the trend  12s
Writers wait                no
nvme0n1 write rate          138 MiB/s
nvme0n1 read rate           0 B/s
nvme0n1 writes in flight    157
nvme0n1 reads in flight     0
```

The same report as JSON:

```json
{
  "state": "draining",
  "dirty_bytes": 1815085056,
  "writeback_bytes": 8388608,
  "backlog_bytes": 1823473664,
  "background_limit_bytes": 2147483648,
  "hard_limit_bytes": 8589934592,
  "freerun_ceiling_bytes": 5368709120,
  "write_bytes_per_second": 144703488,
  "read_bytes_per_second": 0,
  "drain_seconds": 12.6,
  "backlog_trend": "falling",
  "trend_drain_seconds": 12.1,
  "writers_wait": false,
  "seconds_until_writes_resume": null,
  "devices": [
    {
      "name": "nvme0n1",
      "inflight_reads": 0,
      "inflight_writes": 157,
      "read_bytes_per_second": 0,
      "write_bytes_per_second": 144703488
    }
  ]
}
```

A time that does not apply is `null`. A rate rounds up to the next whole byte, thus a small rate is never 0. A rate of 0 means that the device moved no data, or that its counter decreased. A counter decreases when the device goes away and comes back between the two readings.

## The states

The backlog is `Dirty` + `Writeback` at the newest reading. The write rate is the sum over the devices.

| State | Condition | Time to drain |
| --- | --- | --- |
| `clear` | The backlog is 0. | 0 |
| `draining` | The disks write. | The backlog ÷ the write rate. |
| `held` | The disks do not write, and the backlog is at or below the background limit. | None. The kernel writes these pages when they expire (`vm.dirty_expire_centisecs`). |
| `stalled` | The disks do not write, and the backlog is above the background limit. | None. The disk must write, but it does not. |

The time to drain is the time that the disks need **if no program writes more data**.

## The trend

The trend compares the backlog of two readings: `falling`, `steady`, or `growing`. For `falling`, the time to drain at the trend is the backlog ÷ its decrease in each second.

Read the trend together with the time to drain. If the programs write as fast as the disk, the time to drain stays the same, and only the trend shows that the backlog does not decrease.

## The limits and the writers

- **Background limit**: above it, the kernel starts to write in the background.
- **Hard limit**: the limit of the dirty memory.
- **Freerun ceiling**: the midpoint of the two (`dirty_freerun_ceiling` in `mm/page-writeback.c` of the kernel). Above it, the kernel pauses each program that writes.

In the report, `Writers wait` is `yes` when the backlog is above the freerun ceiling. If the disks write, `Time until writes resume` gives the time until the backlog is at the ceiling again. The live view gives the same two facts in its header.

## The devices

By default, `dca` reads each entry of `/sys/block` that has a `device` link, which is each physical disk. The devices `loop`, `dm`, `md`, `zram`, and `ram` have no such link. A write to a `dm` device also arrives at its disk, thus a sum over both counts that write two times.

With NVMe multipath, the kernel shows one device for the disk (`nvme0n1`) and one device for each path to it (`nvme0c0n1`). By default, `dca` reads each path and not the disk. Each kernel counts a write on the path that takes it. From Linux 6.2, the kernel counts it on the disk too. Before Linux 6.2, the counters of the disk stay 0.

`--device` takes each entry of `/sys/block`, also one with no `device` link. If you pick a `dm` device, do not also pick its disk. For a disk with NVMe multipath, pick each path and not the disk.

## The exit status

| Status | Meaning |
| --- | --- |
| 0 | `dca` printed the report, or a person stopped the live view. A closed terminal also ends the live view with the status 0, when the parent set SIGHUP to ignore. `dca` sees the close in approximately 1 second. If `dca` paints a frame first, that paint fails, and the status is 1. |
| 1 | `dca` cannot give a report or a live view: this host is not a Linux host, it has no physical disk, a file cannot be read or does not parse, the output or the terminal takes no data, or the live view cannot read the keys of the terminal. After the start of the live view, a reading that fails does not stop `dca`. A read error names the file. A parse error names the file and the line. |
| 2 | The command line is wrong, for example a window shorter than 10 intervals. For an unknown device, the error lists the devices that exist. |

## What `dca` does not tell

- **The limits of a cgroup.** The estimate uses the limits of the whole host. A container with a memory limit can have its own, lower dirty limits.
- **The disk of each page.** The backlog is that of the whole host. Some of it can belong to a device that you did not pick with `--device`, or to a network file system. The time to drain is then not correct.
- **The values of macOS.** Its kernel does not give them, thus `dca` needs Linux.

## The name

The name comes from the YouTube channel Drain Cleaning Australia.
