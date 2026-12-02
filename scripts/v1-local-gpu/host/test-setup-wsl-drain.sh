#!/usr/bin/env bash
# Functions and variables below are reached through extracted setup code.
# shellcheck disable=SC2034,SC2329
set -euo pipefail

# Exercise the setup functions with fake unit, Engine and process state.
setup=$(dirname -- "$0")/setup-wsl.sh
fixture=$(mktemp -d)
trap 'rm -r -- "$fixture"' EXIT
export fixture
awk '/^account_sessions\(\)/ {emit=1} /^have_account=false/ {emit=0} emit' "$setup" > "$fixture/drain"
sed -n '/^check_lease()/,/^}/p; /^take_maintenance_gate()/,/^}/p' "$setup" > "$fixture/gate"
sed -n '/^rollback()/,/^}/p' "$setup" > "$fixture/rollback"

case_run() (
  scenario=$1
  log=$fixture/events
  : > "$log"
  uid=1234 user=kio-test
  ssh_unit=kio-v1-local-sshd.service docker_unit=kio-v1-local-docker.service
  ssh_service=/etc/systemd/system/$ssh_unit docker_service=/etc/systemd/user/$docker_unit
  manager_unit=user@$uid.service
  manager_group=/user.slice/user-$uid.slice/$manager_unit
  manager_pid=100 manager_restart=false
  ssh_active=true docker_active=true
  terminate_kio_test=false
  ssh_changed=false docker_changed=false manager_changed=false
  die() { printf '%s\n' "$*" >&2; exit 1; }
  trusted_path() { :; }
  sleep() { :; }
  loginctl() {
    case $1 in
      list-sessions)
        if [[ ! -e $fixture/drained && $scenario == session* ]]; then echo "9 $uid kio-test"; fi
        ;;
      terminate-user)
        echo terminate >> "$log"
        [[ $scenario != session-stuck ]] || return 1
        touch "$fixture/drained"
        ;;
      *) return 1 ;;
    esac
  }
  ps() {
    case $scenario in
      ruid) echo "$uid 0 202 1 unknown" ;;
      euid) echo "0 $uid 202 1 unknown" ;;
      list-error) return 1 ;;
      recheck) [[ ! -e $fixture/drained ]] || echo "0 $uid 202 1 unknown" ;;
    esac
    if [[ ! -e $fixture/drained ]]; then echo "$uid $uid 100 1 systemd"; fi
  }
  pkill() { echo "$*" >> "$log"; }
  unit_ctl() {
    local service=$1 group=$2 pid=$3 action=$4 unit=$5
    shift 5
    case "$action $*" in
      'show -p ActiveState --value')
        if [[ $scenario == state-changed && $unit == "$docker_unit" ]]; then echo inactive; else echo active; fi
        ;;
      'show -p LoadState --value') echo loaded ;;
      'show -p FragmentPath --value') echo "$service" ;;
      'show -p DropInPaths --value')
        if [[ $scenario == override && $unit == "$docker_unit" ]]; then echo fake-override; fi
        ;;
      'show -p NeedDaemonReload --value') echo no ;;
      'show -p MainPID --value') echo "$pid" ;;
      'show -p ControlGroup --value') echo "$group" ;;
      'show -p KillMode --value') echo control-group ;;
      'stop ') echo "stop $unit" >> "$log"; [[ $scenario != stop-error || $unit != "$docker_unit" ]] || return 1 ;;
      *) return 1 ;;
    esac
  }
  systemctl() { unit_ctl "$ssh_service" "/system.slice/$ssh_unit" 101 "$@"; }
  userctl() { unit_ctl "$docker_service" "$manager_group/app.slice/$docker_unit" 102 "$@"; }
  realpath() { printf '%s\n' "${@: -1}"; }
  docker=(fixture-docker)
  as_user() {
    [[ $* == 'timeout 10 fixture-docker ps --all --filter status=running --filter status=paused --filter status=restarting --quiet' ]] || return 99
    case $scenario in
      engine-error) return 1 ;;
      containers) echo running-or-paused ;;
    esac
  }
  rm -f -- "$fixture/drained"
  # shellcheck source=/dev/null
  source "$fixture/drain"
  process_group() {
    case $1 in
      100) echo "$manager_group/init.scope" ;;
      101) echo "/system.slice/$ssh_unit" ;;
      102) if [[ $scenario == wrong-cgroup ]]; then echo /wrong.scope; else echo "$manager_group/app.slice/$docker_unit"; fi ;;
      202) echo /unknown.scope ;;
      *) return 1 ;;
    esac
  }
  case $scenario in
    clean-explicit|session-explicit|session-stuck|recheck) terminate_kio_test=true ;;
  esac
  if [[ $scenario == recheck ]]; then
    ps() { echo "0 $uid 202 1 unknown"; }
  fi
  if [[ $scenario == manager-child ]]; then
    manager_restart=true
    manager_other_activity() { printf 'manager cgroup app.slice/other.service\n'; }
  fi
  if stop_dedicated_units && drain_account; then result=ok; else result=refused; fi
  case $scenario in
    clean|clean-explicit) [[ $result == ok && $ssh_changed == true && $docker_changed == true && $manager_changed == false ]] || exit 1 ;;
    session-explicit) [[ $result == ok && $manager_changed == true ]] || exit 1; grep -q '^terminate$' "$log" || exit 1 ;;
    recheck) [[ $result == refused && $manager_changed == true ]] || exit 1; grep -q '^-KILL' "$log" || exit 1 ;;
    stop-error) [[ $result == refused && $ssh_changed == true && $docker_changed == true && $manager_changed == false ]] || exit 1 ;;
    *) [[ $result == refused ]] || exit 1 ;;
  esac
  case $scenario in
    session-explicit|session-stuck|recheck) ;;
    *) ! grep -Eq '^(terminate|-TERM|-KILL)' "$log" || exit 1 ;;
  esac
  case $scenario in
    override|state-changed|wrong-cgroup|engine-error|containers) ! grep -q "stop $docker_unit" "$log" || exit 1 ;;
    *) ;;
  esac
)

for scenario in clean clean-explicit session ruid euid list-error override state-changed wrong-cgroup engine-error containers \
  stop-error session-explicit session-stuck recheck manager-child; do
  printf 'Checking %s\n' "$scenario"
  case_run "$scenario"
done
gate_run() (
  local scenario=$1
  maintenance=$fixture/maintenance.lock
  state=$fixture
  : > "$maintenance"
  rm -f -- "$state/lease.json"
  die() { printf '%s\n' "$*" >&2; exit 1; }
  trusted_path() { :; }
  stat() {
    if [[ $scenario == replaced && $1 == -Lc ]]; then echo 1:2; else echo 1:1; fi
  }
  flock() {
    [[ $* == '-n -x 9' ]] || return 2
    case $scenario in
      busy) return 1 ;;
      leased) touch "$state/lease.json" ;;
    esac
  }
  # shellcheck source=/dev/null
  source "$fixture/gate"
  take_maintenance_gate
)
gate_run idle
for scenario in busy leased replaced; do
  if gate_run "$scenario"; then
    printf 'Unexpected maintenance gate success: %s\n' "$scenario" >&2
    exit 1
  fi
done

# Invoke the real rollback in a new shell, as its ERR handler ignores subshells.
for docker_started in false true; do
  : > "$fixture/events"
  if bash -s -- "$fixture" "$docker_started" <<'ROLLBACK'
backup=$1
docker_started=$2
log=$backup/events
docker_unit=kio-v1-local-docker.service
ssh_unit=kio-v1-local-sshd.service
manager_unit=user@1234.service
printf 'active\n' > "$backup/ssh-active"
docker_active=true docker_changed=true docker_enable_changed=false smoke_added=false
ssh_changed=true ssh_started=false ssh_enable_changed=false
manager_before=true manager_changed=false manager_started=false manager_policy_changed=false
linger_changed=false cdi_changed=false manager_policy_created_dir=false
saved_keys= password_changed=false legacy_changed=false shell_changed=false created=false
toolkit=$backup/no-toolkit
changed=()
systemctl() { printf 'systemctl %s\n' "$*" >> "$log"; }
userctl() { printf 'userctl %s\n' "$*" >> "$log"; }
# shellcheck source=/dev/null
source "$backup/rollback"
rollback
ROLLBACK
  then
    echo 'Rollback unexpectedly reported success.' >&2
    exit 1
  fi
  grep -qx 'systemctl start kio-v1-local-sshd.service' "$fixture/events"
  grep -qx 'userctl start kio-v1-local-docker.service' "$fixture/events"
  ! grep -q 'user@1234.service' "$fixture/events" || exit 1
  if "$docker_started"; then
    grep -qx 'userctl stop kio-v1-local-docker.service' "$fixture/events"
  else
    ! grep -q 'userctl stop' "$fixture/events" || exit 1
  fi
done
printf '%s\n' 'WSL drain fixtures passed'
