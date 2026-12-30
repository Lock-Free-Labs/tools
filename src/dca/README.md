# dca (Draining Cache Analyzer)

- Tells how much data waits in the RAM of a Linux host for its disks, and how long the disks need to
  write it. It takes two readings one interval apart, prints one report as text or as JSON, and stops.
- To install: `cargo install --git https://github.com/timmattison/tools dca`

When programs write faster than a disk can take the data, the kernel keeps the data in RAM as dirty pages. When this backlog gets to a limit, each program that writes must wait. `atop` shows the dirty memory, but not the limits or a time. `btop` and `iostat` show the rate of each disk, but not the data that waits. `dca` does the calculation: (`Dirty` + `Writeback`) ÷ the write rate.

`dca` reads only files: `/proc/meminfo`, `/proc/vmstat`, and the files `stat` and `inflight` of each device in `/sys/block`. It needs no root, and it starts no other program.

## Usage

```bash
dca
dca --interval 5s
dca --device nvme0n1 --device sda
dca --format json
```

- `--interval <DURATION>`: The time between the two readings, for example `500ms` or `1s`. The default is `1s`. A value below `250ms` is an error, because a shorter interval gives a rate with too much noise.
- `--device <NAME>`: A device of `/sys/block` to read. Give the flag again for each more device. The default is each physical disk.
- `--format <FORMAT>`: `human` gives one value on each line, and it is the default. `json` gives one JSON object.
- `-V`, `--version`: Print the version, the git hash, and whether the build was clean.
- `-h`, `--help`: Print the usage.

A report for a person:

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

The backlog is `Dirty` + `Writeback` at the second reading. The write rate is the sum over the devices.

| State | Condition | Time to drain |
| --- | --- | --- |
| `clear` | The backlog is 0. | 0 |
| `draining` | The disks write. | The backlog ÷ the write rate. |
| `held` | The disks do not write, and the backlog is at or below the background limit. | None. The kernel writes these pages when they expire (`vm.dirty_expire_centisecs`). |
| `stalled` | The disks do not write, and the backlog is above the background limit. | None. The disk must write, but it does not. |

The time to drain is the time that the disks need **if no program writes more data**.

## The trend

The trend compares the backlog of the two readings: `falling`, `steady`, or `growing`. For `falling`, the time to drain at the trend is the backlog ÷ its decrease in each second.

Read the trend together with the time to drain. If the programs write as fast as the disk, the time to drain stays the same, and only the trend shows that the backlog does not decrease.

## The limits and the writers

- **Background limit**: above it, the kernel starts to write in the background.
- **Hard limit**: the limit of the dirty memory.
- **Freerun ceiling**: the midpoint of the two (`dirty_freerun_ceiling` in `mm/page-writeback.c` of the kernel). Above it, the kernel pauses each program that writes.

`Writers wait` is `yes` when the backlog is above the freerun ceiling. If the disks write, `Time until writes resume` gives the time until the backlog is at the ceiling again.

## The devices

By default, `dca` reads each entry of `/sys/block` that has a `device` link, which is each physical disk. The devices `loop`, `dm`, `md`, `zram`, and `ram` have no such link. A write to a `dm` device also arrives at its disk, thus a sum over both counts that write two times.

With NVMe multipath, the kernel shows one device for the disk (`nvme0n1`) and one device for each path to it (`nvme0c0n1`). By default, `dca` reads each path and not the disk. Each kernel counts a write on the path that takes it. From Linux 6.2, the kernel counts it on the disk too. Before Linux 6.2, the counters of the disk stay 0.

`--device` takes each entry of `/sys/block`, also one with no `device` link. If you pick a `dm` device, do not also pick its disk. For a disk with NVMe multipath, pick each path and not the disk.

## The exit status

| Status | Meaning |
| --- | --- |
| 0 | `dca` printed the report. |
| 1 | `dca` cannot give a report: this host is not a Linux host, it has no physical disk, a file cannot be read or does not parse, or the output takes no data. A read error names the file. A parse error names the file and the line. |
| 2 | The command line is wrong. For an unknown device, the error lists the devices that exist. |

## What the report does not tell

- **The limits of a cgroup.** The estimate uses the limits of the whole host. A container with a memory limit can have its own, lower dirty limits.
- **The disk of each page.** The backlog is that of the whole host. Some of it can belong to a device that you did not pick with `--device`, or to a network file system. The time to drain is then not correct.
- **The values of macOS.** Its kernel does not give them, thus `dca` needs Linux.

## The name

The name comes from the YouTube channel Drain Cleaning Australia.
