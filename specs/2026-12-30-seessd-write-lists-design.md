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

The program has one probe, the tracepoint `block_bio_queue`. The kernel calls it one time
for each write command (a `bio`) of each block device. The probe keeps only the commands
of the NVMe disks that `seessd` shows. A command holds the memory pages of its data, and
the kernel knows the file of each page of the page cache:

```
bio of nvme0n1 → page → first page of its folio → address space → inode → names
```

The probe adds the bytes to the sum of the inode only if the page is in writeback
(`PG_writeback`). This is decision D-1095-3 as one test of one flag.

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
| eBPF in the binary with `aya` | The same data. It needs `bpf-linker` and a nightly toolchain, and the build cache needs a recorded exception. It removes the start time and the memory of `bpftrace`. |
| fanotify with a filesystem mark | It gives no byte count. |
| `/proc/PID/io` | It gives no file name. |

### Bytes that belong to no file

The program counts these bytes in 4 classes, thus no byte disappears:

| Class | Bytes |
|---|---|
| `zeroes` | A command that writes zeroes. The kernel counts it as written, and it moves no data. |
| `kernel` | A buffer of the kernel, for example the log of XFS. |
| `direct` | `O_DIRECT` of a program. Such a write has no page writeback, thus D-1095-3 leaves it out of the lists. |
| `metadata` | A page of the block device, for example the journal and the inode tables of ext4. |

Swap is not in a class. A page of the swap cache is in writeback, and the program takes
the inode of the swap file. Thus `/swap.img` is a row as each other file.

## The measurement

### On 99-ts

The script [`measure.sh`](2026-12-30-seessd-write-lists/measure.sh) runs `writes.bt` during
a `cargo build` and compares its sum with `/sys/block/<disk>/stat`.

**The result is not here yet.** The script needs root, and Tim runs it (D-1095-1).

### In a test machine

The program ran first in a QEMU machine with the kernel of 99-ts (`7.0.0-48-generic`),
`bpftrace` 0.25.0, and two emulated NVMe disks. Each test wrote files of a known size. The
first machine had 6 processors. The second one had 32 processors and the lockdown level
`integrity`, as 99-ts has.

| Test | Processors | Bytes in `/sys/block` | Bytes of `writes.bt` |
|---|---|---|---|
| ext4 on `dm-linear`, XFS on two loop devices, overlay, and `mmap` | 6 | 158,694,400 | 158,694,400 |
| ext4 on the disk itself, in the same run | 6 | 42,057,728 | 42,057,728 |
| 3 writers with `fsync` for 14 s, during the flushes of the maps | 6 | 793,588,736 | 793,588,736 |
| Each case of the first row, a swap file, and `O_DIRECT` | 32 | 308,796,928 | 308,796,928 |
| ext4 on the disk itself, in the same run, with a `sync` of 8,000 files | 32 | 58,003,456 | 58,003,456 |

- Each of 1,000 small files on the direct loop device had its correct size.
- The swap file got 147,738,624 bytes, which is the count of the kernel (`pswpout`).
- The `sync` of 8,000 files lost no name. Each file had 12 names in its path.
- The emulated processor makes each time too large, thus this machine gives no cost.

## From an inode to a path

1. **Below the root of the file system**, the probe goes from the directory entry of the
   inode to each parent, 64 levels at most, and it prints each name. It does this one time
   in each second for each file with new bytes. Thus the names are those at the time of
   the writeback. The kernel can remove the entry of a file from memory before the
   writeback. Such a file gets no name, and its row gives the inode and the mount point.
2. **The mount point** comes from `/proc/self/mountinfo`: the first mount of that device
   number whose root is `/`. If only a bind mount exists, the row removes the root of that
   mount from the path. If no mount exists, the row starts with the device number, for
   example `[7:17]/store/object`.
3. **Docker (D-1095-4).** The files of a container are files of the upper layer, and each
   overlay mount names that layer in its option `upperdir`. If a path is below an
   `upperdir`, the row shows the same file below the mount point of the overlay. On 99-ts,
   Docker keeps its layers with containerd, thus the two paths are:

   ```
   /var/lib/containerd/io.containerd.snapshotter.v1.overlayfs/snapshots/14/fs/app/log
   /var/lib/docker/rootfs/overlayfs/4e1a416765d8…/app/log
   ```

   A layer with no mount, for example of a build that ended, keeps its first path.

**`path()` of `bpftrace` is not necessary.** The kernel permits it only in some
functions, such as `filp_close`. A file that stays open, for example a log, gives no such
event.

### Files that go away

Each row that is on the screen gets one `lstat` for each new frame. If the path is not
there, or its device or its inode is different, the row gets the mark `(gone)`, and it
stays until its bytes leave the window. The word is `gone` and not `deleted`, because a
rename also frees the path. A probe on each delete and each rename of the host does not
help here: a rename of a parent directory changes the path of each file below it, and
gives no event for them.

## From a write to a disk

| The write goes to | The row | The disk |
|---|---|---|
| `/`, which is LVM (`dm-0`) on `nvme0n1p3` | the file | `nvme0`, one time |
| an XFS on a loop device with direct I/O | the file in that XFS | the disk of the backing file, one time |
| an XFS on a loop device without direct I/O | the backing file | the disk of the backing file, one time |
| a container | the file, below `/var/lib/docker` | the disk of the upper layer, one time |
| swap | the swap file | its disk, one time |
| tmpfs, a network file system, or a disk that `seessd` does not show | none | none |

A loop device with direct I/O gives the pages of the inner file to the disk. Without
direct I/O, the kernel copies the data into the page cache of the backing file, and the
disk gets those pages. On 99-ts, `loop17` and `loop18` have direct I/O, and `loop19`
(`/home/ghrunner/.cache/mbx`) does not. Its row is thus
`/home/ghrunner/.local/share/mbx-cache/cache.img`. The command
`losetup --direct-io=on /dev/loop19` gives the inner files.

`seessd` gives the device number of each namespace of its disks to the program, from
`/sys/block/<namespace>/dev`. The first number of each key is that device, and it selects
the disk of the row.

## The child process

- **Start:** `bpftrace -f json - <N> <N> <N>`, with the text of `writes.bt` on standard
  input. `<N>` is `major << 20 | minor` of a namespace, or 0. The live view starts it only
  as root. `--one-shot` does not start it, because one frame has no history.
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
- **Versions:** the program ran only with `bpftrace` 0.25.0, which 99-ts has. When
  `bpftrace` refuses the program, the line in the place of the lists gives its message.

## The lines of the child

[`events.jsonl`](2026-12-30-seessd-write-lists/events.jsonl) holds real lines from the test
machine, made under `FORCE_COLOR=1 CLICOLOR_FORCE=1`. No line has a color code. The last two
lines come from runs with a map and a buffer that were too small.

| Line | Meaning |
|---|---|
| `attached_probes` | The probes operate. The lists start. |
| `value` with `["name", key, depth, text]` | One name of the path of a file. Depth 0 is the file. |
| `value` with `["end", key, depth, ""]` | The path is complete, with `depth` names. |
| `map` with one map, `@even` or `@odd` | The bytes of each key since the last map. |
| `value` with `["tick", n]` | One second ended. |
| `helper_error` | The map was full, and one write got lost. |
| `lost_events` | The buffer was full, and `count` names got lost. |

- **A key** is the disk, the device of the file system, the inode, and the generation of
  the inode. The generation keeps a new file apart from a deleted file with the same inode.
  In a `value` line, the key is an array. In a `map` line, it is text with commas.
- **A key with the device 0** is a class: 1 `zeroes`, 2 `kernel`, 3 `direct`, 4 `metadata`.
- **A name belongs to its depth.** Two processors can print the same path at the same time,
  thus the parser does not append names in their order.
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
parameter. `seessd` gives each map the time at which it read the line.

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
- **The file list** has the files with the most bytes, the largest first. Equal files are
  in the order of their paths.
- **The directory list** has the directories with the most bytes, the largest first. The
  bytes of a directory are those of each file and each rest below it. A directory is not in
  the list when one of its direct subdirectories has at least 90% of its bytes (D-1095-5),
  thus when `10 × child ≥ 9 × directory` in `u128`. A direct subdirectory is sufficient,
  because a deeper one never has more bytes.
- **A path is text of the host**, thus `/` includes a loop device below it.

**The invariant:** for each disk, the bytes of `/` are equal to the bytes of all of the
files in the window, for each `--max-files`.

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
  The difference is the 4 classes. Thus the lists never hide a part of the writes.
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
- **NVMe multipath** has no test.
- **More than 16,384 files in one second** fill the map. The title gives the count of the
  lost writes.
- **Three numbers are not in the type data of the kernel:** the shift of the swap entry
  (58), the range of the page types (`0xf0` to `0xfe`), and the two low bits of the address
  space. If a new kernel changes one of them, the bytes go to a wrong class, and
  `measure.sh` finds it.
- **A confidential kernel lockdown** stops each read of `bpftrace`. 99-ts has the level
  `integrity`, which permits it.

## The work after this spec

Each part is one issue, below the size limit of one review:

| Part | Its content | Its tests |
|---|---|---|
| 1. Events | `writes.bt` moves to `src/seessd/src/`, and `events.jsonl` moves to the fixtures. The parser of the lines, and the start and the end of the child. | The parser reads `events.jsonl`. Each malformed line adds 1 to a count and causes no panic. A child with a killed reader ends. |
| 2. Aggregation | The entries, the window, the bound, and the two lists. | Old events expire. A directory includes its subdirectories. The rule of 90%. The bound, and the invariant of `/`. |
| 3. Paths | `/proc/self/mountinfo`, the overlay rule, and the mark `(gone)`. The device numbers of the namespaces. | A fixture of `mountinfo` with `dm`, both kinds of loop device, overlay, and an unknown device. Each write counts for the correct disk one time, or for none. |
| 4. Screen | The columns, the lines without root and without `bpftrace`, the two options, and the README. It needs parts 1 to 3. | A render at a fixed width with 1, 2, and 3 disks, and the `sudo` line. |
| 5. Check on 99-ts | A person compares the lists with a known write. It has the label `manual-verification`, and it needs part 4. | None. |
