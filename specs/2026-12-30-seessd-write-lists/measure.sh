#!/usr/bin/env bash
#
# Measures which part of the bytes that each NVMe disk gets `writes.bt` can give to a
# file, during a `cargo build`. The spec `../2026-12-30-seessd-write-lists-design.md`
# holds the result.
#
#     sudo specs/2026-12-30-seessd-write-lists/measure.sh
#
# It takes about 90 seconds. It does these steps:
#
#   1. It starts `bpftrace` as root, with `writes.bt` and with probes on each rename,
#      each new link, and each delete of the last name of a file.
#   2. It runs `cargo build` as the user who called sudo, in an empty target directory
#      and with no use of the build cache.
#   3. It compares the bytes of `writes.bt` with `/sys/block/<disk>/stat`.
#   4. It writes the result to `target/seessd-1095/` of this checkout, and gives that
#      directory to the user.
#
# It installs nothing. It turns `kernel.bpf_stats_enabled` on for the run, and then it
# puts the old value back. The raw events go to RAM first, thus they add no disk writes
# to the measurement.

set -euo pipefail

usage() {
  sed -n '3,/^$/s/^# \{0,1\}//p' "${BASH_SOURCE[0]}"
}

fail() {
  echo "measure.sh: $1" >&2
  exit 1
}

case "${1:-}" in
  '') ;;
  -h | --help) usage; exit 0 ;;
  *) fail "unknown argument: $1. Run it with no argument." ;;
esac

here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
repo=$(cd -- "$here/../.." && pwd)
out="$repo/target/seessd-1095"

[[ $EUID -eq 0 ]] || fail "only root can start bpftrace. Run: sudo '$here/measure.sh'"
[[ -n "${SUDO_UID:-}" && -n "${SUDO_GID:-}" && "$SUDO_UID" != 0 ]] \
  || fail "the build must not run as root. Start this script with sudo from your own account."
for tool in bpftrace jq setpriv getent gzip timeout; do
  command -v "$tool" > /dev/null || fail "the command $tool is missing. Install its package, and run this script again."
done

user=$(getent passwd "$SUDO_UID" | cut -d: -f1)
home=$(getent passwd "$SUDO_UID" | cut -d: -f6)

# Runs a command as the user who called sudo, with a small environment. The flag is
# different in each run. Thus `mbx` has no output for it, and the build compiles each
# crate, and writes it to the target directory and to the store of `mbx`.
run=$(date +%s)
as_user() {
  setpriv --reuid="$SUDO_UID" --regid="$SUDO_GID" --init-groups \
    env -i HOME="$home" USER="$user" LOGNAME="$user" LANG=C.UTF-8 \
    PATH="$home/.local/share/mbx/bin:$home/.cargo/bin:/usr/local/bin:/usr/bin:/bin" \
    CARGO_TARGET_DIR="$out/build" RUSTFLAGS="--cfg seessd_1095_$run" "$@"
}

# The NVMe disks, and their device numbers in the form of the kernel. A path of NVMe
# multipath (`nvme0c1n1`) is hidden, and it has no `dev` file. The disk of that path
# (`nvme0n1`) is an entry of its own.
disks=()
numbers=()
for path in /sys/block/nvme*n*; do
  [[ -e "$path/stat" && -e "$path/dev" ]] || continue
  IFS=: read -r major minor < "$path/dev"
  numbers+=($((major << 20 | minor)))
  disks+=("${path##*/}")
done
[[ ${#disks[@]} -gt 0 ]] || fail "this host has no NVMe disk."

work=$(mktemp -d /dev/shm/seessd-1095.XXXXXX)
stats=/proc/sys/kernel/bpf_stats_enabled
old_stats=$(cat "$stats")
children=()

# Stops each child, puts the kernel setting back, and removes the raw events from RAM.
clean_up() {
  trap - EXIT
  if [[ ${#children[@]} -gt 0 ]]; then
    kill -TERM "${children[@]}" 2> /dev/null || true
    wait "${children[@]}" 2> /dev/null || true
  fi
  echo "$old_stats" > "$stats"
  rm -rf "$work"
}
trap clean_up EXIT
trap 'exit 130' INT TERM HUP

# The complete program: `writes.bt`, and then the probe that gives it the disks.
{
  cat "$here/writes.bt"
  printf 'begin {'
  printf ' @disks[(uint32)%s] = 1;' "${numbers[@]}"
  printf ' }\n'
} > "$work/writes.bt"

# Starts one bpftrace program, and waits until its probes are attached. `timeout` ends it
# when this script dies with no cleanup.
trace() {
  local name=$1 begin=$EPOCHREALTIME
  shift
  FORCE_COLOR=1 CLICOLOR_FORCE=1 timeout 600 bpftrace -f json "$@" \
    > "$work/$name.json" 2> "$work/$name.err" &
  children+=($!)
  for _ in {1..600}; do
    grep -qs '"attached_probes"' "$work/$name.json" && {
      echo "$begin $EPOCHREALTIME" > "$work/$name.start.txt"
      return
    }
    kill -0 "${children[-1]}" 2> /dev/null || break
    sleep 0.1
  done
  # The log of the kernel tells why it refuses a program, and only `-v` gives it.
  timeout 60 bpftrace -v --dry-run -f json "$@" > "$out/$name.log" 2>&1 || true
  cp "$work/$name.err" "$out/"
  chown -R "$SUDO_UID:$SUDO_GID" "$out"
  cat "$work/$name.err" >&2
  fail "bpftrace did not attach the probes of $name. The log of the kernel is in $out/$name.log. Tell the issue that the run failed."
}

# Writes the size of the event file and the written sectors of each disk, 10 times each
# second. A flush at byte N of the event file thus has its counters.
sample() {
  local line disk fields
  while :; do
    line="$EPOCHREALTIME $(stat -c %s "$work/writes.json")"
    for disk in "${disks[@]}"; do
      read -r -a fields < "/sys/block/$disk/stat"
      line+=" ${fields[6]}"
    done
    echo "$line"
    sleep 0.1
  done
}

rm -rf "$out"
as_user mkdir -p "$out"
chmod 700 "$out"

echo 1 > "$stats"
echo "Starting bpftrace …"
# shellcheck disable=SC2016 # `$i` is a variable of bpftrace.
trace names -e '
  fentry:vfs_rename {
    $i = args.rd->old_dentry->d_inode;
    if ($i->i_sb->s_bdev != 0) {
      print(("renamed", (uint32)$i->i_sb->s_dev, (uint64)$i->i_ino, (uint32)$i->i_generation));
    }
  }
  fentry:vfs_link {
    $i = args.old_dentry->d_inode;
    if ($i->i_sb->s_bdev != 0) {
      print(("renamed", (uint32)$i->i_sb->s_dev, (uint64)$i->i_ino, (uint32)$i->i_generation));
    }
  }
  fentry:vfs_unlink {
    $i = args.dentry->d_inode;
    // With a different name, the file stays. The report keeps the last record of a file.
    if ($i->i_sb->s_bdev != 0 && $i->i_nlink == 1) {
      print(("unlinked", (uint32)$i->i_sb->s_dev, (uint64)$i->i_ino, (uint32)$i->i_generation));
    }
  }'
trace writes "$work/writes.bt"
tracer=${children[-1]}
sample > "$work/samples.txt" &
children+=($!)

cd "$repo"
build=(cargo build --locked -p seessd -p gsw -p dca -p krt)
echo "Running as $user: ${build[*]} …"
load=$(cut -d' ' -f1-3 /proc/loadavg)
start=$SECONDS
as_user "${build[@]}" > "$work/build.log" 2>&1 \
  || { tail -20 "$work/build.log" >&2; fail "the build failed. Repair it, and run this script again."; }
seconds=$((SECONDS - start))

# The kernel keeps a dirty page for 30 s. `sync` gives the pages of the build to the disk.
echo "The build took $seconds s. Writing the dirty pages to the disks …"
sync
sleep 2.5

# The cost, from the kernel and from /proc. The child of `timeout` is bpftrace.
bpftrace_pid=$(cat "/proc/$tracer/task/$tracer/children")
bpftrace_pid=${bpftrace_pid%% *}
cat "/proc/$bpftrace_pid"/fdinfo/* 2> /dev/null \
  | awk '/^prog_id:/ {id = $2} /^run_time_ns:/ {ns[id] = $2} /^run_cnt:/ {runs[id] = $2}
         END {for (id in runs) print runs[id], ns[id]}' | sort -rn > "$work/cost.txt" || true
awk -v ticks="$(getconf CLK_TCK)" '{print ($14 + $15) / ticks}' "/proc/$bpftrace_pid/stat" > "$work/cpu.txt"
awk '/^VmRSS:/ {print $2}' "/proc/$bpftrace_pid/status" > "$work/rss.txt"

kill -TERM "${children[@]}"
wait "${children[@]}" 2> /dev/null || true
children=()

echo "Making the report …"
# The raw data goes to the disk first. If the report fails, the data stays.
gzip -c "$work/writes.json" > "$out/writes.json.gz"
gzip -c "$work/names.json" > "$out/names.json.gz"
cp /proc/self/mountinfo "$work/mountinfo.txt"
cp "$work"/{samples,cost,cpu,rss,build,mountinfo}.* "$work"/*.err "$work"/*.start.txt "$out/"
chown -R "$SUDO_UID:$SUDO_GID" "$out"

# The first flush, and the last flush that comes before the last sample. Each line has the
# number of the flush, and then the first sample after it, with the counters of the disks.
grep -b '^{"type": "map"' "$work/writes.json" | cut -d: -f1 > "$work/flushes.txt"
awk 'NR == FNR {size[NR] = $2; line[NR] = $0; samples = NR; next}
     {while (at < samples && size[at] <= $1) at++}
     size[at] > $1 {count++; edge = count " " line[at]; if (count == 1) print edge}
     END {print edge}' "$work/samples.txt" "$work/flushes.txt" > "$work/edges.txt"

report() {
  jq -n -r --arg mode "$1" --arg disks "${disks[*]}" --arg numbers "${numbers[*]}" \
    --arg build_dir "$out/build/" \
    --rawfile mounts "$work/mountinfo.txt" --rawfile edges "$work/edges.txt" \
    --rawfile here "$work/here.txt" --slurpfile names "$work/names.json" \
    -f "$here/report.jq" "$work/writes.json"
}
: > "$work/here.txt"
report paths > "$work/paths.txt"
# The inode that each path has now. A path with no file gives no line.
tr '\n' '\0' < "$work/paths.txt" \
  | xargs -0 -r stat --printf '%i %n\n' > "$work/here.txt" 2> /dev/null || true
{
  echo "date      $(date '+%Y-%m-%d %-I:%M %p')"
  echo "kernel    $(uname -r), $(bpftrace --version), $(nproc) processors, load average $load"
  echo "build     ${build[*]}, $seconds s"
  report summary
  # The probe of the disk has the most runs, and then the probes of the new names.
  awk '{printf "cost      %d runs of a probe, %.2f us for each run\n", $1, $2 / $1 / 1000}' "$work/cost.txt"
  awk '{printf "start     bpftrace attached its probes after %.1f s\n", $2 - $1}' "$work/writes.start.txt"
  echo "bpftrace  $(cat "$work/cpu.txt") s of CPU time with its start, $(cat "$work/rss.txt") KiB of memory"
  echo "errors    $(cat "$work"/*.err | wc -l) lines on standard error"
} > "$out/report.txt"
report top > "$out/top.txt"
rm -rf "$out/build"
chown -R "$SUDO_UID:$SUDO_GID" "$out"

cat "$out/report.txt"
echo
echo "DONE. The files with the most bytes are in $out/top.txt."
