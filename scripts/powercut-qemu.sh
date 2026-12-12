#!/usr/bin/env bash
set -Eeuo pipefail

repo_root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"
source "$repo_root/scripts/qemu-arch.sh"

timeout_seconds="${MICROSYSTEM_QEMU_TIMEOUT:-45}"
input_delay="${MICROSYSTEM_COMMAND_DELAY:-0}"
startup_delay="${MICROSYSTEM_POWERCUT_START_DELAY:-0}"
image="${MICROSYSTEM_DISK_PATH:-$repo_root/build/microsystem.img}"
if ! [[ "$timeout_seconds" =~ ^[0-9]+$ ]]; then
  echo "powercut-qemu: MICROSYSTEM_QEMU_TIMEOUT must be an integer" >&2
  exit 2
fi

if ! command -v "$MICROSYSTEM_QEMU_BINARY" >/dev/null 2>&1; then
	echo "powercut-qemu: $MICROSYSTEM_QEMU_BINARY is required" >&2
	exit 2
fi
kernel="$repo_root/target/$MICROSYSTEM_TARGET/release/microsystem-kernel"
if [[ ! -f "$kernel" ]]; then
	echo "powercut-qemu: built kernel ELF is missing" >&2
	exit 2
fi
if [[ ! -f "$image" ]]; then
  echo "powercut-qemu: $image is missing" >&2
  exit 2
fi

token="powercut-$(date +%s)-$$-${RANDOM:-0}"
first_log="${MICROSYSTEM_POWERCUT_FIRST_LOG:-$repo_root/target/${token}-first.log}"
second_log="${MICROSYSTEM_POWERCUT_SECOND_LOG:-$repo_root/target/${token}-second.log}"
mkdir -p "$(dirname -- "$first_log")" "$(dirname -- "$second_log")"

qemu_command=(
	"$MICROSYSTEM_QEMU_BINARY"
	"${MICROSYSTEM_QEMU_PLATFORM_ARGS[@]}"
	-accel tcg,thread=multi
	-smp 2
	-m 256M
	-nographic
	"${MICROSYSTEM_QEMU_BOOT_ARGS[@]}"
	-drive "if=none,file=$image,format=raw,cache=writeback,id=disk0"
	-device "virtio-blk-pci,drive=disk0,${MICROSYSTEM_VIRTIO_PCI_OPTIONS}addr=2"
	-netdev user,id=net0,restrict=on
	-device "virtio-net-pci,netdev=net0,${MICROSYSTEM_VIRTIO_PCI_OPTIONS}addr=6,mac=52:54:00:12:34:56"
  -object rng-random,filename=/dev/urandom,id=rng0
	-device "virtio-rng-pci,rng=rng0,${MICROSYSTEM_VIRTIO_PCI_OPTIONS}addr=7"
)

run_dir="$(mktemp -d "$repo_root/target/powercut.XXXXXXXX")"
guest_pid=""
cleanup() {
  if [[ -n "$guest_pid" ]] && kill -0 "$guest_pid" 2>/dev/null; then
    kill -KILL "$guest_pid" 2>/dev/null || true
    wait "$guest_pid" 2>/dev/null || true
  fi
  rm -f "$run_dir/input"
  rmdir "$run_dir"
}
trap cleanup EXIT
trap 'exit 1' INT TERM

await_output() {
  local marker="$1"
  while (( SECONDS < deadline )) && kill -0 "$guest_pid" 2>/dev/null; do
    if grep -Eq -- "$marker" "$log"; then return; fi
    sleep 0.05
  done
  # A clean guest may have exited between writing its marker and our poll.
  if grep -Eq -- "$marker" "$log"; then return; fi
  echo "powercut-qemu: missing guest output $marker" >&2
  tail -n 60 "$log" >&2
  exit 1
}

boot() {
  log="$1"
  deadline=$((SECONDS + timeout_seconds))
  mkfifo "$run_dir/input"
  exec 3<>"$run_dir/input"
  "${qemu_command[@]}" <&3 3>&- >"$log" 2>&1 &
  guest_pid=$!
  rm -f "$run_dir/input"
  await_output '\[ipc\] resident mfs endpoint=3 ready'
  await_output 'micro> '
  sleep "$startup_delay"
}

# Power loss is only meaningful after the exact write and sync acknowledgements.
boot "$first_log"
printf 'write /powercut %s\n' "$token" >&3
await_output '^write:[[:space:]]+ok[[:space:]]*$'
sleep "$input_delay"
printf 'sync\n' >&3
await_output '^sync:[[:space:]]+ok[[:space:]]*$'
kill -TERM "$guest_pid"
exec 3>&-
for ((attempt = 0; attempt < 20; attempt++)); do
  if ! kill -0 "$guest_pid" 2>/dev/null; then break; fi
  sleep 0.25
done
if kill -0 "$guest_pid" 2>/dev/null; then
  echo "powercut-qemu: guest ignored SIGTERM" >&2
  exit 1
fi
first_status=0
wait "$guest_pid" || first_status=$?
guest_pid=""

if grep -Eiq '\[panic\]|translation fault|allocator fault|guest did not reach shutdown' "$first_log"; then
  echo "powercut-qemu: first boot reported an unexpected failure" >&2
  tail -n 120 "$first_log" >&2 || true
  exit 1
fi
if ! grep -Eiq 'terminating on signal 15|SIGTERM' "$first_log"; then
  echo "powercut-qemu: first boot lacks host SIGTERM termination evidence" >&2
  tail -n 120 "$first_log" >&2 || true
  exit 1
fi
if grep -Fq '[system] shutdown' "$first_log"; then
  echo "powercut-qemu: first boot reached guest shutdown instead of power cut" >&2
  tail -n 120 "$first_log" >&2 || true
  exit 1
fi

# Second boot: read the exact line emitted by cat, then perform a normal guest
# shutdown.  Exact-line matching prevents the command echo from satisfying the
# persistence assertion.
boot "$second_log"
printf 'cat /powercut\n' >&3
await_output "^${token}[[:space:]]*$"
sleep "$input_delay"
printf 'shutdown\n' >&3
await_output '\[system\] shutdown'
exec 3>&-
while kill -0 "$guest_pid" 2>/dev/null; do
  if (( SECONDS >= deadline )); then
    echo "powercut-qemu: second boot timed out" >&2
    exit 1
  fi
  sleep 0.05
done
second_status=0
wait "$guest_pid" || second_status=$?
guest_pid=""
if (( second_status != MICROSYSTEM_QEMU_SUCCESS )); then
  echo "powercut-qemu: unexpected exit status $second_status" >&2
  exit 1
fi
if grep -Eiq '\[panic\]|translation fault|allocator fault|guest did not reach shutdown|terminating on signal 15' "$second_log"; then
  echo "powercut-qemu: second boot reported an unexpected failure" >&2
  tail -n 120 "$second_log" >&2 || true
  exit 1
fi
if ! grep -Eqi '\[user\][[:space:]]+mfs1[[:space:]]+mounted[[:space:]]+via[[:space:]]+EL0[[:space:]]+block[[:space:]]+IPC' "$second_log"; then
  echo "powercut-qemu: second boot did not mount MFS1" >&2
  tail -n 120 "$second_log" >&2 || true
  exit 1
fi
echo "powercut-qemu: PASS token=$token first-status=$first_status second-status=$second_status"
echo "powercut-qemu: first-log=$first_log second-log=$second_log"
