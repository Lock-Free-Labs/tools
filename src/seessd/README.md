# seessd (See SSD)

- Shows the SMART values and the write rate of 1 to 3 NVMe disks of a Linux host. On a terminal, it
  shows a [live view](#the-block-of-a-disk) with a history of the writes and of the reads. In a pipe,
  or with `--one-shot`, it takes two readings, prints [one frame](#one-frame) with no history, and
  stops.
- To install: `cargo install --git https://github.com/timmattison/tools seessd`

`smartctl` gives the data that a disk read and wrote as a count of data units, and one data unit is 512,000 bytes. Its scaled value has no decimals above 100 TB, and it shows no rate. `seessd` shows each byte, a scaled value with 2 decimals at each magnitude, and the rate with its history.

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
- `--window <DURATION>`: The length of the history of the live view, for example `15m` or `2h`. The default is `15m`. A long window keeps at most about 4,096 samples, and it loses no byte and no peak. A window shorter than 10 intervals is an error. One frame has no history, thus the default window does not limit its interval.
- `--units <UNITS>`: `iec` gives KiB, MiB, GiB, and TiB, and it is the default. `si` gives kB, MB, GB, and TB, which are the units of `smartctl` and of the TBW rating of a disk.
- `-V`, `--version`: Print the version, the git hash, and whether the build was clean.
- `-h`: Print the usage. `--help` also describes the block of a disk.

Press `q`, `Esc`, or Ctrl-C to stop the live view. The history is in memory only, thus it starts empty at each start of `seessd`.

## The block of a disk

This is the block of one disk with `--window 34s`, in a terminal of 81 columns:

```
nvme0  Samsung SSD 990 PRO 4TB   43 °C   spare 100 % (threshold 10 %)   used 3 %
  read      96,640,785,920,000 B    87.89 TiB
  written  104,855,616,512,000 B    95.36 TiB
  write  ▁▁▁▁▂▂▂▂▃▃▃▃▄▄▄▄▅▅▅▅▆▆▆▆▇▇▇▇▇▇▇▇▄▄   312.0 MiB/s   12.91 GiB in 34s
  read   ▁▁▁▁▁▁▁▁▁▂▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁▁     3.0 MiB/s  249.00 MiB in 34s
```

| Part | Its value |
| --- | --- |
| Title | The disk, its model, and its temperature. |
| `spare` | The spare blocks that stay. The disk reports a fault when this value is below the threshold. |
| `used` | The part of the rated life that the disk used, as the manufacturer estimates it. It can be above 100 %. |
| `read` and `written` | The bytes that the host read and wrote in the life of the disk: the exact count, and the scaled value. |
| `write` and `read` | The rate: its history, its value of now, and the bytes of the window. Until the run is as long as the window, the text gives the time of the run, for example `in 12m 03s`. A reading that started before the window gives only a part of its bytes, which is an estimate, because the counters do not tell when the bytes moved. |

- **A scaled value drops the digits after its last decimal.** It does not round up, thus it never shows more data than the disk moved.
- **The rate** is the difference between the two newest readings ÷ the measured time between them. If a counter decreases, the difference is 0. The namespaces of one disk sum.
- **The newest column of the history** is at the right edge. A column shows the largest rate of its readings, thus a short peak stays visible. A space is a column with no reading.
- **The height** goes from 0 to the largest rate of the disk in the window, in 7 equal parts. The two rows of a disk have one scale, thus their heights compare. Two disks have two scales.
- **The first frame** comes after two readings that are 250 ms apart, also when the interval is longer.
- **On a narrow terminal**, the end of the title goes to the next line. The histories go away when fewer than 8 columns stay for them.
- **On a low terminal**, whole disks go away from the bottom, and a line such as `+2 more disks` gives their count.

## One frame

With `--one-shot`, and when standard output is not a terminal, `seessd` takes two readings that are one interval apart. Thus it prints the true rates and the bytes between the two readings. The text after the bytes names the interval, or the measured time when the two differ by 1 % or more:

```
nvme0  Samsung SSD 990 PRO 4TB   SMART data needs root. Run: sudo "$(command -v seessd)" nvme0
  write    15.7 MiB/s   15.76 MiB in 1s
  read    172.2 MiB/s  172.29 MiB in 1s
```

## When a value is not available

Only root can read the SMART values. Without root, the rates continue, and each block gives the command for root. `sudo` does not search the `PATH` of your shell, thus the command gives the full path of `seessd`.

| Text | What to do |
| --- | --- |
| `SMART data needs root. Run: …` | Run the command that the text gives. |
| `No SMART data: cannot open /dev/nvme0: …. Run: ls -l '/dev/nvme0'` | The device file did not open. The command shows if it exists. |
| `No SMART data: cannot read the log page of /dev/nvme0: …. Run: sudo dmesg` | The driver or the disk refused the command. Before `Run:`, the text gives the error of the system or the NVMe status. The command shows the messages of the driver. |
| `No SMART data: the disk does not answer the command for its log page. Run: sudo dmesg` | At each reading, the live view waits at most 200 ms for all disks together. It waits for a command only in the reading that sent it. The text stays until the next reading. When an answer comes after its reading, the next reading shows those older values, or the error of that answer. With older values, a red line is above the disks until a disk answers in time. The charts, the keys, and the other disks continue. The command stays in the driver until the time limit of the driver, which is 60 s by default. After `q`, the shell can wait for the end of that command, because the kernel cannot end a process in it. The command shows the messages of the driver. |
| `No rates: the disk has no block device. Run: sudo dmesg` | The disk has no namespace, thus `seessd` reads no counter of it. The driver can remove the device after a fault, and `sudo dmesg` shows its messages. After you make a namespace, start `seessd` again, because it finds the namespaces one time. |
| A red line above the disks, with `Run: …` | The newest reading of the disk failed, and its last good values stay. Run the command that the text gives. The next good reading removes the line. If the disk went away and came back, start `seessd` again. If the command works and the line stays, report the problem with the output of the command and of `uname -r`. |
| `… data units are too many for a count of bytes` | The disk gives a count that is not possible. No fix is known. |

An error of the first two readings ends `seessd` with the exit status 1. A SMART value that is not available does not.

## The sources

| Value | Source |
| --- | --- |
| temperature, spare, threshold, used, and the two totals | the SMART / Health Information log page (log `0x02`) of the controller, through the ioctl `NVME_IOCTL_ADMIN_CMD` on `/dev/nvme<N>`. It needs root. |
| the model | `/sys/class/nvme/nvme<N>/model` |
| the rates and the bytes | the fields 3 and 7 of `/sys/block/<device>/stat`, for each namespace of the disk |

`seessd` reads the log page and the counters at each interval. A disk that does not answer gets no second command before its answer. It finds the disks, their models, and their namespaces one time, at its start.

`seessd` shows only NVMe disks, and only on Linux. On each other platform, it prints one line and stops with the exit status 1. [`dca`](../dca/README.md) shows the data that waits in RAM for the disks.
