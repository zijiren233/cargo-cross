#!/usr/bin/env bash
# Build real projects with cargo-cross and check their executables.
#
#   scripts/test-projects.sh [--list] [--group <i>/<n>] [--only <name>[,<name>...]] <target>...
#
# The projects come from tests/projects.tsv, one per line, columns separated
# by a tab: name, repository, ref, crate directory, arguments for cargo build,
# and the executables expected in target/<triple>/release, separated by
# spaces. The last column is empty when every executable of that directory
# counts as built, and a dash for a library, where the build alone counts.
#
# Every project is cloned once, built for every target in turn, and its
# target directory is removed after the build. The build log of a project is
# kept in <work>/log, the results in <work>/results.tsv, and the first error
# lines of a failed build go to the standard output. An executable of a
# Windows target has to get by with the libraries of Windows: one that imports
# a library of the toolchain, as libstdc++-6.dll, counts as failed.
#
# tests/known-failures.tsv names the builds that fail for a reason of their
# own, in the project or in the host: project, target (* for every one), host
# (linux, macos, windows or *), and the reason. Such a build is reported as
# xfail and does not count; one that passes is reported as xpass. The exit
# status is the number of the other failed builds, capped at 125.
#
# Environment:
#   CARGO_CROSS_BIN     cargo-cross binary, default target/release/cargo-cross
#   PROJECTS_WORK       clones, logs, results and toolchains, default under
#                       the temp directory of the host
#   CROSS_COMPILER_DIR  toolchains, default <work>/toolchains
#   RUSTUP_TOOLCHAIN    Rust toolchain passed to cargo-cross, default stable
set -u

here=$(cd "$(dirname "$0")" && pwd)
bin=${CARGO_CROSS_BIN:-$here/../target/release/cargo-cross}
work=${PROJECTS_WORK:-${RUNNER_TEMP:-/tmp}/cargo-cross-projects}
export CROSS_COMPILER_DIR=${CROSS_COMPILER_DIR:-$work/toolchains}
toolchain=${RUSTUP_TOOLCHAIN:-stable}
table=$here/../tests/projects.tsv
known=$here/../tests/known-failures.tsv
python=$(command -v python3 || command -v python)
group= only= list=

case "$(uname -s)" in
  Darwin) host_os=macos ;;
  Linux) host_os=linux ;;
  MINGW* | MSYS* | CYGWIN*) host_os=windows ;;
  *) host_os="$(uname -s)" ;;
esac

usage() { sed -n '4s/^# *//p' "$0"; exit 2; }

while [ $# -gt 0 ]; do
  case "$1" in
    --group) group=$2; shift 2 ;;
    --only) only=${2//,/ }; shift 2 ;;
    --list) list=1; shift ;;
    -*) usage ;;
    *) break ;;
  esac
done
[ $# -gt 0 ] || usage
case "$group" in ""|[0-9]*/[0-9]*) ;; *) echo "--group wants <i>/<n>" >&2; exit 2 ;; esac

mkdir -p "$work/src" "$work/log"

# The projects of the table as they are selected: a line per project
selected() {
  local line name idx=0
  while IFS=$'\t' read -r name _ || [ -n "$name" ]; do
    case "$name" in ''|'#'*) continue ;; esac
    if [ -z "$only" ] || [[ " $only " == *" $name "* ]]; then
      if [ -z "$group" ] || [ $((idx % ${group#*/})) -eq "${group%/*}" ]; then
        echo "$name"
      fi
      idx=$((idx + 1))
    fi
  done < "$table"
}

row() { grep -m1 "^$1"$'\t' "$table"; }

# The reason a build of a project for a target is expected to fail on this
# host, or nothing. A target with an asterisk in the table matches any run
# of characters
expected_failure() { # expected_failure <name> <target>
  [ -f "$known" ] || return 0
  awk -F'\t' -v name="$1" -v target="$2" -v os="$host_os" '
    function pattern(glob, re) { re = glob; gsub(/\./, "\\.", re); gsub(/\*/, ".*", re); return "^" re "$" }
    $1 ~ /^#/ || $1 == "" { next }
    $1 == name && (target ~ pattern($2)) && ($3 == os || $3 == "*") { print $4; exit }
  ' "$known"
}

# The executables of a release directory for a target: those of the table,
# or every one found there
artifacts() {
  local rel=$1 listed=$2 exe=$3 f b
  if [ -n "$listed" ]; then
    for b in $listed; do echo "$b"; done
    return
  fi
  for f in "$rel"/*; do
    [ -f "$f" ] || continue
    b=${f##*/}
    if [ -n "$exe" ]; then
      case "$b" in *"$exe") echo "${b%"$exe"}" ;; esac
    else
      # An executable has no extension there
      case "$b" in *.*) ;; *) is_program "$f" && echo "$b" ;; esac
    fi
  done
}

# Whether a file is a program. On Windows there is no executable bit, and
# the shell of Git withholds the bit it emulates from a program of another
# system, so the first bytes tell: an executable starts with the number of
# its format, ELF or Mach-O
is_program() {
  [ -x "$1" ] && return 0
  case "$(head -c 4 "$1" 2>/dev/null | od -An -tx1 | tr -d ' \n')" in
    7f454c46 | cffaedfe | feedfacf | cefaedfe | feedface) return 0 ;;
  esac
  return 1
}

# The DLLs an executable imports, read from its import directory
pe_imports() {
  "$python" -I - "$1" <<'PY'
import struct, sys

data = open(sys.argv[1], 'rb').read()
u16 = lambda at: struct.unpack_from('<H', data, at)[0]
u32 = lambda at: struct.unpack_from('<I', data, at)[0]
pe = u32(0x3c)
sections = u16(pe + 6)
optional = pe + 24
magic = u16(optional)
# The data directory follows the fixed part of the optional header
directory = {0x10b: 96, 0x20b: 112}.get(magic)
if directory is None:
    sys.exit(0)
first = optional + u16(pe + 20)


def offset(rva):
    for index in range(sections):
        header = first + 40 * index
        size, base, raw_size, raw = struct.unpack_from('<IIII', data, header + 8)
        if base <= rva < base + max(size, raw_size):
            return raw + rva - base
    return None


imports = u32(optional + directory + 8)
position = offset(imports) if imports else None
while position is not None:
    name = u32(position + 12)
    if not name:
        break
    start = offset(name)
    print(data[start:data.index(b'\0', start)].decode())
    position += 20
PY
}

run() { # run <name> <target>
  local name=$1 t=$2 repo ref dir args bins
  IFS=$'\t' read -r _ repo ref dir args bins <<< "$(row "$name")"
  local src=$work/src/$name cd=$work/src/$name/$dir log=$work/log/$name-$t.log
  # Clone when the source is not there yet or was taken from another ref
  if [ "$(cat "$work/src/$name.ref" 2>/dev/null)" != "$ref" ]; then
    rm -rf "$src"
    git -c advice.detachedHead=false clone -q --depth 1 --shallow-submodules --recurse-submodules \
      --branch "$ref" "$repo" "$src" 2>&1 | tail -n 3
    echo "$ref" > "$work/src/$name.ref"
  fi
  local rel=${CARGO_TARGET_DIR:-$cd/target}/$t/release
  rm -rf "${CARGO_TARGET_DIR:-$cd/target}"
  echo "== $name ($ref) -> $t"
  local start=$SECONDS rc
  (cd "$cd" && "$bin" build --release --toolchain "$toolchain" --target "$t" $args) > "$log" 2>&1
  rc=$?
  # The executables of the Windows targets end in .exe
  local exe=
  case "$t" in *windows*) exe=.exe ;; esac
  local info= b f dlls
  if [ "$bins" = - ]; then
    info="library; "
  else
    for b in $(artifacts "$rel" "$bins" "$exe"); do
      f=$rel/$b$exe
      if [ -f "$f" ]; then
        info+="$b $(du -h "$f" | cut -f1); "
        # A library of the toolchain keeps the executable from starting on a
        # machine without the toolchain
        if [ -n "$exe" ] && [ -n "$python" ]; then
          dlls=$(pe_imports "$f" | grep -E '^lib' | tr '\n' ' ')
          if [ -n "$dlls" ]; then
            info+="needs $dlls; "
            [ $rc -eq 0 ] && rc=4
          fi
        fi
      else
        info+="MISSING $b; "
        [ $rc -eq 0 ] && rc=3
      fi
    done
  fi
  if [ $rc -eq 0 ] && [ -z "$info" ]; then
    rc=3; info="no executable in ${rel#$work/}; "
  fi
  local verdict=FAIL reason
  [ $rc -eq 0 ] && verdict=ok
  reason=$(expected_failure "$name" "$t")
  if [ -n "$reason" ]; then
    verdict=xpass
    [ $rc -eq 0 ] || verdict=xfail
    rc=0
    info+="$reason; "
  fi
  printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$name" "$ref" "$t" "$verdict" \
    "$((SECONDS - start))" "$info" | tee -a "$work/results.tsv"
  case "$verdict" in ok | xpass) ;; *)
    grep -n -m 12 -E 'error(\[E[0-9]+\])?:|panicked|Could not|cannot find|not found|No such file|undefined reference' \
      "$log" | cut -c1-240 | sed 's/^/   /' ;;
  esac
  rm -rf "${CARGO_TARGET_DIR:-$cd/target}"
  [ $rc -eq 0 ] || return 1
}

failures=0
for t in "$@"; do
  while read -r name; do
    if [ -n "$list" ]; then echo "$name -> $t"; continue; fi
    run "$name" "$t" || failures=$((failures + 1))
  done < <(selected)
done
[ -n "$list" ] && exit 0

echo "$failures failed"
[ "$failures" -lt 125 ] || failures=125
exit "$failures"
