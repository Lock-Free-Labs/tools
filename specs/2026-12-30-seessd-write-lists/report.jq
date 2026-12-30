# The report of `measure.sh`. `$mode` is `paths`, `summary` or `top`.

# Text of a name. `bpftrace` writes a byte above 0x7f as `\uffffffXX`, which a JSON parser
# reads as U+FFFF, `ff` and two digits. This report keeps the digits.
def text: gsub("\uffffff(?<byte>[0-9a-f]{2})"; "\\x" + .byte);

def percent($part; $all): if $all == 0 then "n/a" else "\($part * 10000 / $all | round / 100) %" end;
def mib: "\(. / 1048576 * 10 | round / 10) MiB";
def bytes: map(.bytes) | add // 0;

($disks | split(" ")) as $disk_names
| ($numbers | split(" ") | map(select(. != "0"))) as $disk_numbers
# The mount point of each file system: its device number, and the mount of its root.
| (reduce ($mounts | split("\n")[] | split(" ") | select(length > 4 and .[3] == "/")) as $m ({};
    ($m[2] | split(":") | map(tonumber) | .[0] * 1048576 + .[1] | tostring) as $dev
    | .[$dev] //= ($m[4] | if . == "/" then "" else . end))) as $mount_points
| ($edges | split("\n") | map(select(. != "") | split(" ") | map(tonumber))) as $edge
| (reduce ($names[] | select(.type == "value").data) as $n ({};
    .["\($n[1]),\($n[2]),\($n[3])"] = $n[0])) as $changes
| (reduce ($here | split("\n")[] | select(. != "")) as $line ({};
    ($line | index(" ")) as $at | .[$line[$at + 1:]] = $line[:$at])) as $inodes
| reduce inputs as $event ({flushes: 0, walks: {}, paths: {}, sums: {}, kinds: {}, most: 0, events: 0, ticks: 0};
    .events += 1
    | if $event.type == "map" then
        .flushes += 1
        | ($event.data | to_entries[0].value | to_entries) as $entries
        | .most = ([.most, ($entries | length)] | max)
        # The bytes of the first flush come from before the first sample.
        | if .flushes > 1 and .flushes <= $edge[1][0] then reduce $entries[] as $e (.; .sums[$e.key] += $e.value) else . end
      elif $event.type == "value" and ($event.data[0] | IN("name", "end")) then
        $event.data as [$word, $time, $id, $depth, $name]
        | ($id | map(tostring) | join(",")) as $file
        # Two processors can print two paths of one file at the same time.
        | "\($file) \($time)" as $walk
        | if $word == "name" then .walks[$walk][$depth] = ($name | text)
          else
            # The newest complete path is the correct one.
            (.walks[$walk] // []) as $path
            | del(.walks[$walk])
            | if ($path | length) == $depth and all($path[]; . != null) and $time > (.paths[$file].time // 0)
              then .paths[$file] = {time: $time, names: $path} else . end
          end
      elif $event.type == "value" then .ticks += 1
      else .kinds[$event.type] += 1 end)
| . as $all
| [.sums | to_entries[] | (.key | split(",")) as $k | {
    disk: $k[0], dev: $k[1], inode: $k[2], bytes: .value,
    mount: $mount_points[$k[1]],
    path: ($all.paths[$k[1:] | join(",")].names | if . == null then null
           else ($mount_points[$k[1]] // "[\($k[1])]") + "/" + (reverse | join("/")) end),
    change: $changes[$k[1:] | join(",")]
  }] as $rows
| if $mode == "paths" then $rows[] | .path // empty | select(contains("\n") | not)
  elif $mode == "top" then
    range($disk_numbers | length) as $i
    | "== \($disk_names[$i]): files",
      ([$rows[] | select(.disk == $disk_numbers[$i] and .dev != "0")] | sort_by(-.bytes)[:25][]
        | "\(.bytes | mib)\t\(.path // "inode \(.inode) of \(.mount // .dev)")"),
      "== \($disk_names[$i]): file systems",
      ([$rows[] | select(.disk == $disk_numbers[$i] and .dev != "0")] | group_by(.dev)
        | map({mount: (.[0].mount // .[0].dev), bytes: bytes}) | sort_by(-.bytes)[]
        | "\(.bytes | mib)\t\(if .mount == "" then "/" else .mount end)")
  else
    "window    \($edge[1][1] - $edge[0][1] | . * 10 | round / 10) s, \(.ticks) ticks, \(.flushes) flushes, \(.events) lines, at most \(.most) files in one second",
    "messages  \(.kinds | del(.attached_probes) | tostring)",
    (range($disk_numbers | length) as $i
      | (($edge[1][$i + 3] - $edge[0][$i + 3]) * 512) as $disk_bytes
      | [$rows[] | select(.disk == $disk_numbers[$i])] as $mine
      | [$mine[] | select(.dev != "0")] as $files
      | ($files | bytes) as $file_bytes
      | "",
        "\($disk_names[$i])",
        "  /sys/block  \($disk_bytes) B, \($disk_bytes | mib)",
        "  writes.bt   \($mine | bytes) B, \(percent($mine | bytes; $disk_bytes)) of /sys/block",
        "  files       \($file_bytes) B, \(percent($file_bytes; $disk_bytes)) of /sys/block, \($files | length) files",
        (["zeroes", "kernel", "direct", "metadata"] | to_entries[] as $class
          | ([$mine[] | select(.dev == "0" and .inode == ($class.key + 1 | tostring))] | bytes) as $b
          | "  \($class.value + " " * (12 - ($class.value | length)))\($b) B, \(percent($b; $disk_bytes)) of /sys/block"),
        "  with a path \([$files[] | select(.path)] | bytes | percent(.; $file_bytes)) of the bytes of the files",
        "  the build   \([$files[] | select(.path // "" | startswith($build_dir))] | bytes | mib)",
        "  containers  \([$files[] | select(.path // "" | test("^/var/lib/(docker|containerd)/"))] | bytes | mib)",
        "  the path at the end of the run, in parts of the bytes of the files:",
        ({same: "holds the file", newer: "holds a newer file with the same path", renamed: "the file got a new name", unlinked: "the file is deleted", gone: "a parent has a new name, or the cause is unknown"} as $words
          | [$files[] | select(.path) | . + {state: (
              if $inodes[.path] == .inode then "same" elif $inodes[.path] then "newer"
              else .change // "gone" end)}]
          | group_by(.state)[] | "    \(percent(bytes; $file_bytes)) \($words[.[0].state]), \(length) files")),
    ""
  end
