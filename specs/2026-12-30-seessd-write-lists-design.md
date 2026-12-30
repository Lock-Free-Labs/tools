# seessd: the files and the directories with the most data written

Issue: #1095 (branch `issue-1095`), a follow-up of issue #1093.

`seessd` shows how much data each disk gets. This design adds the files and the
directories that get this data: two lists for each disk, for a window of the last
minutes.

## Decisions

Tim made these decisions on issue #1095 on 2026-12-30:

| Decision | Answer |
|---|---|
| D-1095-1: who runs the steps that need root on 99-ts | The run writes one script and holds the issue. Tim runs the script with `sudo`. No sudoers rule, and no privileged container. |
| D-1095-2: what branch `issue-1095` delivers | This spec and the measurement. Follow-up issues build the lists. |
| D-1095-3: what a row counts | The bytes that the disk gets. The count is at page writeback only, and the other probes only find the path. |
| D-1095-4: the writes of Docker containers | They count one time for the disk of the upper layer, and the row shows the host path below `/var/lib/docker`. |
| D-1095-5: the parents in the directory list | A directory is not in the list when one of its subdirectories holds at least 90% of its bytes. |

## The mechanism

`seessd` starts `bpftrace` as a child process with the program
[`writes.bt`](2026-12-30-seessd-write-lists/writes.bt), and it reads the JSON lines of
that child.

One probe counts the bytes, the tracepoint `block_bio_queue`. The kernel calls it one time
for each write command (a `bio`) of each block device. The probe keeps only the commands
of the NVMe disks that `seessd` shows. A command holds the memory pages of its data, and
the kernel knows the file of each page of the page cache:

```
bio of nvme0n1 → page → first page of its folio → address space → inode → names
```

The probe adds the bytes to the sum of the inode only if the page is in writeback
(`PG_writeback`). This is decision D-1095-3 as one test of one flag.

The probe reads each page of a command. The size of a command is a number of 32 bits, thus
its limit of 1,048,576 pages of 4 KiB is sufficient. The limit of 256 pages in the kernel
(`BIO_MAX_VECS`) does not apply to a registered buffer of `io_uring`.

Two more probes, on the end of the kernel functions `vfs_rename` and `vfs_link`, count
nothing. They only give the [new path of a file](#files-that-get-a-new-name).

### Why the probe is at the disk

| Place | Result |
|---|---|
| **`block_bio_queue` of the disk** | Each byte counts one time, because one command of the disk moves it. The sum equals `/sys/block/<disk>/stat`. No code maps a `dm` or a loop device to a disk, because the kernel did it. |
| `vfs_write` | It counts the bytes that programs write. It does not see `mmap`, and it counts data that never gets to the disk. D-1095-3 refuses it. |
| `do_writepages`, one step above the disk | It gives the inode directly. But a buffered loop device writes each byte two times at this place, one time for the inner file and one time for the backing file. `seessd` must then map each device to a disk, and remove the second count. |
| `block_rq_issue`, one step below | It fires again when the kernel sends a request again, and one request holds a chain of commands. |

### Why `bpftrace`

| Mechanism | Result |
|---|---|
| **A `bpftrace` child** | No new toolchain, and no build input. The program reads the types of the running kernel (BTF), thus a field that moves needs no change. |
| eBPF in the binary with `aya` | The same data. It needs `bpf-linker` and a nightly toolchain, and the build cache needs a recorded exception. It removes the start time (0.7 s) and the memory (216 MiB) of `bpftrace`. |
| fanotify with a filesystem mark | It gives no byte count. |
| `/proc/PID/io` | It gives no file name. |

### Bytes that belong to no file

The program counts these bytes in 4 classes, thus no byte disappears:

| Class | Bytes |
|---|---|
| `zeroes` | A command that writes zeroes. The kernel counts it as written, and it moves no data. |
| `kernel` | A buffer of the kernel, for example the log of XFS. |
| `direct` | `O_DIRECT` of a program. Such a write has no page writeback, thus D-1095-3 leaves it out of the lists. |
| `metadata` | A page of the block device, for example the journal and the inode tables of ext4. Swap on a partition or on an LVM volume is here too. |

A swap file is in no class. A page of the swap cache is in writeback, and the program takes
the inode of the swap area. Thus `/swap.img` is a row as each other file. For swap on a
partition, that inode is the block device, thus the lists show no such swap.

## The measurement

### On 99-ts

The script [`measure.sh`](2026-12-30-seessd-write-lists/measure.sh) ran on 2026-12-30 at
3:09 PM, on the kernel `7.0.0-48-generic` with 32 processors and `bpftrace` 0.25.0. It
compares the sum of `writes.bt` with `/sys/block/<disk>/stat` during this command, with no
use of the build cache:

```
cargo build --locked -p seessd -p gsw -p dca -p krt
```

The build took 20 s, and the window was 22 s. The other work of the host continued, with a
load average of 25.

**`writes.bt` saw 100% of the bytes of each disk, to the byte:**

| | `nvme0n1` | `nvme1n1` |
|---|---|---|
| Bytes in `/sys/block` | 2,986,889,216 | 20,504,576 |
| Bytes of `writes.bt` | 2,986,889,216 (100%) | 20,504,576 (100%) |
| Files | 2,872,717,312 (96.18%) | 19,812,352 (96.62%) |
| `zeroes` | 0 | 0 |
| `kernel` | 52,363,264 (1.75%) | 0 |
| `direct` | 0 | 0 |
| `metadata` | 61,808,640 (2.07%) | 692,224 (3.38%) |
| Count of the files | 9,789 | 15 |
| Part of the bytes of the files that has a path | 99.99% | 100% |

- **The build** wrote 1,173.5 MiB to its target directory. Of the bytes of the files on
  `nvme0n1`, 1,510.4 MiB went to an XFS on a loop device with direct I/O, and 1,229.3 MiB
  went to `/`.
- **Containers** gave no bytes to a disk in this window. Thus only the test machine proves
  D-1095-4.
- **Nothing got lost.** The child gave 88,701 lines, and at most 4,050 files in one second.
- **The cost:** the probe ran 485,754 times, for 0.17 µs each time. `bpftrace` attached its
  probes after 0.7 s. It used 0.87 s of CPU time with its start, and 216 MiB of memory.

**This run changed the design.** The script also recorded each rename and each delete, and
it looked at each path at the end of the run:

| The path that the file had at its writeback | `nvme0n1` | `nvme1n1` |
|---|---|---|
| holds the file | 95.86% (9,663 files) | 0 |
| does not hold it, because the file got a new name | 0.53% (46 files) | 100% (15 files) |
| does not hold it, because the file is deleted | 3.36% (62 files) | 0 |
| does not hold it, because a parent got a new name, or for an unknown reason | 0.24% (12 files) | 0 |

On `nvme1n1`, a program writes each new version of a file with a temporary name, gives it to
the disk with `fsync`, and then gives it its real name. Without a probe on renames, each row
of that disk showed a path that did not exist, and the versions of 3 files took 15 rows.
`writes.bt` thus got two probes on names after this run, for a new name and for a new link.
The two probes ran only in the test machine, thus their cost on 99-ts is not known. The host
had about 290 renames each second.

The probe that counts the bytes also changed after this run, in three ways:

- It takes the disks from the map `@disks`. In this run, it took at most 3 disks.
- It reads each page of a command. In this run, it read at most 1,024 parts of a command.
- `O_DIRECT` from huge pages is in the class `direct`. In this run, such bytes were in the
  class `kernel`.

This run saw each byte of its two disks, thus the first two changes do not change its numbers.

### In a test machine

The program also ran in a QEMU machine with the kernel of 99-ts, `bpftrace` 0.25.0, and two
emulated NVMe disks. Each test of the table wrote files of a known size. The first machine
had 6 processors, and its program had no probe on `vfs_rename` or on `vfs_link`. The second
one had 32 processors and the lockdown level `integrity`, as 99-ts has. Its program had the
probe on `vfs_rename`, and not the probe on `vfs_link`.

| Test | Processors | Bytes in `/sys/block` | Bytes of `writes.bt` |
|---|---|---|---|
| ext4 on `dm-linear`, XFS on two loop devices, overlay, and `mmap` | 6 | 158,694,400 | 158,694,400 |
| ext4 on the disk itself, in the same run | 6 | 42,057,728 | 42,057,728 |
| 3 writers with `fsync` for 14 s, during the flushes of the maps | 6 | 793,588,736 | 793,588,736 |
| Each case of the first row, a swap file, and `O_DIRECT` | 32 | 307,240,960 | 307,240,960 |
| ext4 on the disk itself, in the same run, with a `sync` of 8,000 files | 32 | 57,987,072 | 57,987,072 |
| Renames on ext4 on `dm-linear`, on the direct loop device, and on overlay | 32 | 69,556,736 | 69,556,736 |
| Renames on ext4 on the disk itself, in the same run | 32 | 122,982,400 | 122,982,400 |

- Each of 1,000 small files on the direct loop device had its correct size.
- One `O_DIRECT` write of 16 MiB from a registered buffer of `io_uring` has 4,096 pages, and
  each byte of it is in the class `direct`. The same is true for `O_DIRECT` from huge pages.
- The swap file got 147,574,784 bytes, which is the count of the kernel (`pswpout`).
- Swap on a whole disk got 33,554,432 bytes, all of them in the class `metadata`.
- The `sync` of 8,000 files lost no name. Each file had 12 names in its path.
- Each renamed file had its new path: in the same directory, with fewer and with more
  levels, after an exchange of two names, and 4 s after its writeback.
- 8 processes gave a new name to 8,000 files, and no name got lost.
- Two processes wrote 1,500 versions of one file each, with `fsync` and then a rename. Each
  of the 3,000 versions had the path of its real name.
- A rename that failed, and a rename of a file that got no bytes, gave no line.
- A later run had the probe on `vfs_link` too. A file with `link` and then `unlink`, and a
  file from `O_TMPFILE` with `linkat`, had their real path on ext4, on an XFS on the direct
  loop device, and on overlay. Without that probe, their rows had the temporary name, for
  example `pack.tmp` or `#24`.
- A machine with 4 NVMe disks gave equal bytes for each disk: two namespaces of one
  controller, one usual disk, and one disk with two multipath paths. The program without
  the map `@disks` took 3 disks, and it counted 0 of the 4,292,608 bytes of the fourth disk.
- The emulated processor makes each time too large, thus this machine gives no cost.

## From an inode to a path

1. **Below the root of the file system**, the probe goes from the directory entry of the
   inode to each parent, 64 levels at most, and it prints each name. It does this one time
   in each second for each file with new bytes. Thus the names are those at the time of
   the writeback. The kernel can remove the entry of a file from memory before the
   writeback. Such a file gets no name, and its row is `inode 812 of /data`, with its inode
   and its mount point.
2. **The mount point** comes from `/proc/self/mountinfo`: a mount of that device number that
   holds the file. Item 6 selects it when there is more than one. The root of a bind mount can
   be a directory of the file system, and the row removes that root from the path. If no
   mount holds the file, the row starts with the device number, for example
   `[7:17]/store/object`.
3. **Docker (D-1095-4).** The files of a container are files of the upper layer, and each
   overlay mount names that layer in its option `upperdir`. If a path is below an
   `upperdir`, the row shows the same file below the mount point of the overlay. On 99-ts,
   Docker keeps its layers with containerd, thus the two paths are:

   ```
   /var/lib/containerd/io.containerd.snapshotter.v1.overlayfs/snapshots/14/fs/app/log
   /var/lib/docker/rootfs/overlayfs/<container>/app/log
   ```

   A layer whose mount `seessd` did not see keeps its first path.
4. **The text of `mountinfo`.** The kernel writes a space, a tab, a new line, and a backslash
   of a path as octal text, for example `\040`, and in `upperdir` also a comma. The parser
   divides a line into its fields and options first. Then it decodes the root, the mount
   point, and `upperdir`. Without this step, each file below `/media/My Disk` gets a wrong
   path and a wrong `(gone)`.
5. **The mounts change during a run**, for example when a container starts. `seessd` reads
   `mountinfo` at `attached_probes` and at each tick. One read took 86 µs on 99-ts, with 69
   mounts. After each read, items 2 and 3 select the mounts of each file again, also of a file
   whose names came before the change. A mount that goes away stays known for one window. A
   mount that came and went between two ticks is not known.
6. **If more than one mount holds a file**, for example after `mount --bind /data /mnt/x`,
   these rules apply one after the other, until one mount stays:
   - A mount of the newest `mountinfo` wins over each mount that went away.
   - Of the mounts that went away, the one that went away last wins.
   - A mount with the root `/` wins over a mount with a different root.
   - The first mount in `mountinfo` wins. The kernel puts each new mount at the end.

   Thus a bind mount of `/data` that comes and goes changes no row. Item 2 selects from the
   mounts of the device, and then item 3 selects from the overlay mounts only. For this
   reason, each earlier row of a container that ended keeps its path for one window, although
   the file system of its layer is still mounted.

**`path()` of `bpftrace` is not necessary.** The kernel permits it only in some
functions, such as `filp_close`. A file that stays open, for example a log, gives no such
event.

### Rows with no path of the host

A file with no name, and a file of a device with no mount, have no path of the host. Each of
them still has a parent directory, thus its bytes get to `/` as those of each other file:

| The row | Its parent directory |
|---|---|
| `inode 812 of /data` | the mount point, `/data` |
| `[7:17]/store/object` | `[7:17]/store`, and then `[7:17]` |
| `inode 812 of [7:17]` | `[7:17]` |
| `[7:17]`, which is only in the directory list | `/` |

Such a row never gets the mark `(gone)`, because an `lstat` of its text tells nothing about
the file.

The code holds the kind of a path in a type, and not only in the text, because a directory
of `/` can also have the name `[7:17]`.

### Files that get a new name

Many programs write a file with a temporary name, sync it, and then give it its real name.
The names at the time of the writeback are then the temporary ones. A file gets its real name
in one of two ways:

- A rename.
- A new link, and then the removal of the temporary name. Git does this for each pack, and a
  file from `O_TMPFILE` gets its first name in this way.

The program follows both ways:

- **The probes:** `fexit:vfs_rename` and `fexit:vfs_link`. If the call was good, and the
  first probe counted the file, they print the new path of the file. An exchange of two names
  gives two paths. If the first name of a link stays, the new path is also a correct name.
- **The files that it knows:** the program keeps the last 65,536 files that got bytes. A
  new name of a different file prints nothing. If a file leaves this map before it gets its
  new name, its row keeps the old path until the file gets more bytes.
- **The order:** two processors can print two paths of one file at the same time. Each path
  thus has the time at which its walk started, and the path with the latest time is the
  correct one. The first probe puts the file into the map before it reads the path. Thus a
  new name at that moment gives a second path, with a later time.
- **A rename of a parent directory** gives no path, because the kernel gives one event for
  the directory and none for its files. The row keeps the old path until the file gets more
  bytes. In the measurement, such files had at most 0.24% of the bytes.

### Files that go away

**A row is a path, and not an inode.** When a new version replaces a file, the path stays,
and the bytes of the two versions are in one row.

Each row on the screen that has a path of the host gets one `lstat` for each new frame. If
nothing is at the path, the row gets the mark `(gone)`, and it stays until its bytes leave
the window. The word is `gone` and not `deleted`, because a rename of a parent directory
and an unmount also free the path. A different inode at the path gets no mark, because it is
a new version of the file.

A probe on each delete is not necessary, because the `lstat` finds the same fact.

## From a write to a disk

| The write goes to | The row | The disk |
|---|---|---|
| `/`, which is LVM (`dm-0`) on `nvme0n1p3` | the file | `nvme0`, one time |
| an XFS on a loop device with direct I/O | the file in that XFS | the disk of the backing file, one time |
| an XFS on a loop device without direct I/O | the backing file | the disk of the backing file, one time |
| a container | the file, below `/var/lib/docker` | the disk of the upper layer, one time |
| a swap file | the swap file | its disk, one time |
| swap on a partition or on an LVM volume | none, because it is in the class `metadata` | none |
| tmpfs, a network file system, or a disk that `seessd` does not show | none | none |

A loop device with direct I/O gives the pages of the inner file to the disk. Without
direct I/O, the kernel copies the data into the page cache of the backing file, and the
disk gets those pages. 99-ts has both kinds. For a loop device without direct I/O, the row
is its image file, and `losetup --direct-io=on /dev/loop<N>` gives the inner files.

`seessd` counts each namespace of each disk that it shows. Some namespaces can belong to
one disk of the screen, thus to one column, and there is no limit of 3 for them. `seessd`
gives the device number of each namespace to the program, from
`/sys/block/<namespace>/dev`. The first number of each key is that device, and it selects
the column of the row.

With NVMe multipath, `seessd` sees a path, for example `nvme0c1n1`. The path is hidden,
thus it has no `dev` file. `blockdev::disk_of_path` gives its disk (`nvme0n1`), and that
disk has the `dev` file. The kernel calls the tracepoint one time, at that disk. If two
shown controllers have a path to one disk, its bytes are in the column of the first
controller. Thus each byte counts one time.

## The child process

- **Start:** `bpftrace -f json -`, with the text of `writes.bt` and after it one generated
  line on standard input. That line is a `begin` probe, which puts the number
  (`major << 20 | minor`) of each namespace into the map `@disks`:
  `begin { @disks[(uint32)271581184] = 1; @disks[(uint32)271581185] = 1; }`. The live view
  starts the child only as root. `--one-shot` does not start it, because one frame has no
  history.
- **Environment:** `childenv::command`, and no variable that starts with `BPFTRACE_`. Such
  a variable wins over the `config` block of the program.
- **Terminal:** `ttydetach::detach_from_terminal`, thus a Ctrl-C reaches only `seessd`.
- **Stop:** `seessd` sends SIGTERM when the view ends, and it waits for the child. If
  `seessd` dies with no cleanup, the next line of the child finds a closed pipe, and
  SIGPIPE ends the child. The line `tick` comes each second for this reason. The test
  machine proved it: the reader got SIGKILL on a quiet disk, and no `bpftrace` stayed.
- **No bytes get lost between two maps.** `print` and `clear` of `bpftrace` are
  asynchronous. The probe thus fills one of two maps, and the interval prints and clears
  the other one.
- **`max_strlen` is 1,024, and each `str` gives its own size.** With a smaller
  `max_strlen`, `str` of `bpftrace` 0.25.0 writes one byte after its buffer. On a host with
  32 processors, that byte is after the last buffer, and the kernel refuses the program with
  the error -13. The first run of `measure.sh` on 99-ts stopped for this reason. With 6
  processors, the program loads, and the byte goes into a different buffer. Versions 0.25.1
  and 0.26.0 have the same code.
- **Versions:** the program ran only with `bpftrace` 0.25.0 and the kernel 7.0 of 99-ts. When
  `bpftrace` refuses the program, the line in the place of the lists gives its message.

## The lines of the child

[`events.jsonl`](2026-12-30-seessd-write-lists/events.jsonl) holds real lines from the test
machine, made under `FORCE_COLOR=1 CLICOLOR_FORCE=1`. No line has a color code. The last two
lines come from runs with a map and a buffer that were too small.

| Line | Meaning |
|---|---|
| `attached_probes` | The probes operate. The lists start. |
| `value` with `["name", time, file, depth, text]` | One name of a path of a file. Depth 0 is the file. |
| `value` with `["end", time, file, depth, ""]` | The path is complete, with `depth` names. |
| `map` with one map, `@even` or `@odd` | The bytes of each key in one second. A second with no bytes has no such line, because `bpftrace` prints nothing for an empty map. |
| `value` with `["tick", n]` | One second ended. This line comes each second, after the `map` line of that second. |
| `helper_error` | The map was full, and one write got lost. |
| `lost_events` | The buffer was full, and `count` names got lost. |

- **A file** is the device of its file system, its inode, and the generation of the inode.
  The generation keeps a new file apart from a deleted file with the same inode.
- **A key** of a map is the disk and the file. In a `value` line, the file is an array. In a
  `map` line, the key is text with commas.
- **A key with the device 0** is a class: 1 `zeroes`, 2 `kernel`, 3 `direct`, 4 `metadata`.
- **The names of one path have the same file and the same time.** Lines of two paths can mix,
  thus the parser puts each name at its depth, and not in the order of the lines.
- **The complete path with the latest time is the path of the file.** A path with no `end`
  goes away after 2 ticks. A path of a file with no bytes in the window goes away after 2
  ticks too.
- **A byte above `0x7f` arrives as `\uffffffe6`.** A JSON parser reads U+FFFF, and then the
  text `ffe6`. The parser changes each U+FFFF with `ff` and two hexadecimal digits back into
  one byte. No name can hold a different U+FFFF, because its bytes also arrive in this form.
- **A name is bytes**, and it can hold a new line or an escape sequence. The screen shows
  U+FFFD for each control character and for each byte that is not UTF-8.
- **A line that does not fit this table is malformed.** It changes no sum, and it causes no
  panic. The title of the lists shows the count of the malformed lines, of the lost writes,
  and of the lost names, if one of them is above 0.

## Aggregation

One pure function takes the events and a time, and gives the two lists. Its clock is a
parameter. `seessd` gives each map and each tick the time at which it read the line.

- **`--files-window <DURATION>`:** the default is `2m`. `durations::parse` reads it. A
  window below `10s` is an error, because the events come one time each second.
- **`--max-files <N>`:** the default is 10,000. 0 is an error.
- **A bucket** is the bytes of one file in one part of the window. A window has at most 120
  parts, and a part is at least 1 s. A bucket leaves when its newest event is older than the
  window.
- **An entry** is one file, or the rest of one directory. When the count of entries is
  above `--max-files`, the entry with the smallest sum goes away, and its buckets move to
  the rest of its parent directory. If two sums are equal, the entry with the older last
  write goes first. Thus a directory with 100,000 small files keeps its bytes, and the
  memory has a bound of `--max-files` × 120 buckets for each disk. The rest of `/` never
  goes away, and it is not a row of the file list.
- **A new path** of a file, from a new name or from a change of the mounts, moves all of its
  bytes, because its buckets belong to the file and not to the path. Bytes that are in the
  rest of a directory stay there.
- **The file list** has the paths with the most bytes, the largest first. A row is the sum of
  each file that has this path now. Thus the versions of one file are one row, but each
  version is one entry. Equal rows are in the order of their paths. A file with no name is a
  row of its own.
- **The directory list** has the directories with the most bytes, the largest first. The
  bytes of a directory are those of each file and each rest below it. A directory is not in
  the list when one of its direct subdirectories has at least 90% of its bytes (D-1095-5),
  thus when `10 × child ≥ 9 × directory` in `u128`. A direct subdirectory is sufficient,
  because a deeper one never has more bytes.
- **A path is text of the host**, thus `/` includes a loop device below it. It also includes
  the [rows with no path of the host](#rows-with-no-path-of-the-host).

**The invariant:** for each disk, the bytes of `/` are equal to the bytes of all of the
files in the window, for each `--max-files` and after each new path.

## The screen

```
files  2m   4.21 of 4.38 GiB              files  2m   1.02 of 1.03 GiB
  1.10 GiB  /home/t…/deps/libgsw.rlib       600.00 MiB  /data/build/image.bin
812.00 MiB  /swap.img                       310.00 MiB  /data/tmp/part-3 (gone)
directories                               directories
  4.21 GiB  /                               1.02 GiB  /data
  2.31 GiB  /home/t…/target/debug/deps    600.00 MiB  /data/build
```

- The lists are below the block of the last disk, after one empty line. Each disk has one
  column, in the order of the blocks. The columns have equal widths and 2 spaces between
  them.
- **The title** gives the window, the bytes of the files, and all bytes that the disk got.
  - All bytes come from the write counters of `/sys/block`, through `blockdev`, for the disks
    whose numbers the program has. `seessd` reads them at `attached_probes` and at each tick,
    also at a tick with no map before it. It puts the difference into the part of the window
    of that tick. With a read only at each map, the end of a burst waits for the next write,
    which can come minutes later. The title then shows those old bytes as lost writes.
  - The difference of the two numbers is the 4 classes and the lost writes. Thus the title
    shows each write that the lists do not have, also when the child lost it.
  - The probe sees a write before the disk completes it, and the counter changes after that.
    If the sum of the child is thus the larger one, the title gives that sum.
- **A row** gives the bytes in 10 columns, 2 spaces, and the path.
  `textfit::truncate_middle` shortens the path. The mark `(gone)` stays complete.
- **The height:** the file list and the directory list get equal parts of the lines that
  stay below the blocks, and at most 10 rows each. The lists go away when fewer than 3 rows
  stay for each one, or when a column has fewer than 24 columns. They go away before the
  requests in flight do.
- **Without root**, one line takes the place of the lists, with the disks and the options
  of the run:

  ```
  The lists of the files need root. Run: sudo "$(command -v seessd)" nvme0 nvme1
  ```

- **Until the first tick**, the line is `The lists of the files start …`.
- **When `bpftrace` is missing**, the line gives `Run: sudo apt install bpftrace`. When the
  child ends, the line gives the first line of its standard error, and the charts continue.

## Limits

- **An encrypted disk (`dm-crypt`), RAID 5, and compression of btrfs** copy the data into
  new pages. The disk then gets pages of the kernel, and their bytes are in the class
  `kernel`. The title shows it. 99-ts has none of them.
- **More than 16,384 files in one second** fill the map. The title gives the count of the
  lost writes, and their bytes are in the difference of its two numbers. The measurement had
  at most 4,050 files.
- **A file with more than one hard link** shows one of its names. If that name goes away and
  a different one stays, the row has the mark `(gone)` until the file gets more bytes.
- **Two numbers are not in the type data of the kernel:** the shift of the swap entry (58),
  and the two low bits of the address space. If a new kernel changes one of them, the bytes
  go to a wrong class, and `measure.sh` finds it.
- **A confidential kernel lockdown** stops each read of `bpftrace`. 99-ts has the level
  `integrity`, which permits it.

## The work after this spec

Each part is one issue, below the size limit of one review:

| Part | Its content | Its tests |
|---|---|---|
| 1. Events | `writes.bt` moves to `src/seessd/src/`, and `measure.sh` reads it there. `events.jsonl` moves to the fixtures. The parser of the lines, and the start and the end of the child. | The parser reads `events.jsonl`. Two mixed paths, a later path, and a path with no end. A new link gives the later path. Each malformed line adds 1 to a count and causes no panic. A child with a killed reader ends. |
| 2. Aggregation | The entries, the window, the bound, the new paths, the bytes of `/sys/block`, and the two lists. | Old events expire. A directory includes its subdirectories. The rule of 90%. Three versions of one file are one row. A rename to a different directory moves the bytes. The bound, and the invariant of `/`, also with a file that has no name and a file of a device with no mount. A tick with no map, where the counter of a disk increased, puts the bytes into its own part, and a later map does not get them. |
| 3. Paths | `/proc/self/mountinfo`, the overlay rule, and the mark `(gone)`. The device numbers of the namespaces. | A fixture of `mountinfo` with `dm`, both kinds of loop device, overlay, and an unknown device. A mount point with a space, and an `upperdir` with a comma. An overlay mount that appears after the first bytes of its file gives the row its path, and the row keeps that path for one window after the mount goes away, although the file system of its layer stays mounted. A second mount of a mounted file system, which comes and goes, changes no path and gives no `(gone)`. If the first mount goes away and the second one stays, the row gets the path of the second one. Of two mounts that went away, the later one gives the path. A mount with the root `/` wins over a mount with a different root that is before it. Each write counts for the correct disk one time, or for none. A path with nothing at it has the mark `(gone)`, and its row stays until its bytes leave the window. A path with a new inode has no mark, and a row with no path of the host has none. A disk with two namespaces has one column, and a multipath path counts at its disk. |
| 4. Screen | The columns, the lines without root and without `bpftrace`, the two options, and the README. It needs parts 1 to 3. | A render at a fixed width with 1, 2, and 3 disks, and the `sudo` line. A title where the child has fewer bytes than the disk, and one where it has more. A title with the counts of the malformed lines, of the lost writes, and of the lost names, each one above 0. A shortened path with a complete `(gone)`. |
| 5. Check on 99-ts | A person compares the lists with a known write, a renamed file, a pack of `git clone`, and a write in a container, and runs `measure.sh` again for the cost of the two probes on names. It has the label `manual-verification`, and it needs part 4. | None. |
