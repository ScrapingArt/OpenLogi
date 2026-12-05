#!/usr/bin/env bash
# Isolated temp-dir tests for tools/openlogi-switch.sh.
# Uses PATH shims for codesign, open, and openlogi and never touches
# ~/Applications or ~/.config/openlogi.

set -euo pipefail

SCRIPT_DIR=$(CDPATH='' cd "$(dirname "$0")" && pwd -P)
SWITCH=${SCRIPT_DIR}/openlogi-switch.sh
ORIGINAL_PATH=$PATH

WORK_DIR=$(mktemp -d "${TMPDIR:-/tmp}/openlogi-switch-test.XXXXXXXXXX")
MOCK_BIN=${WORK_DIR}/bin
APPS_DIR=${WORK_DIR}/Applications
BACKUP_DIR=${WORK_DIR}/backups
CONFIG_DIR=${WORK_DIR}/config
CONFIG_PATH=${CONFIG_DIR}/config.toml
BUNDLE_DIR=${WORK_DIR}/new-bundles
MOCK_LOG=${WORK_DIR}/commands.log

PIDS_TO_CLEAN=()

cleanup() {
  local pid
  for pid in "${PIDS_TO_CLEAN[@]}"; do
    kill "$pid" >/dev/null 2>&1 || true
    wait "$pid" >/dev/null 2>&1 || true
  done
  rm -rf "$WORK_DIR"
}
trap cleanup 0
trap 'exit 1' HUP INT TERM

fail() {
  printf 'FAIL: %s\n' "$*" >&2
  exit 1
}

assert_eq() {
  local actual=$1
  local expected=$2
  local label=$3
  if [ "$actual" != "$expected" ]; then
    fail "$label: expected '$expected', got '$actual'"
  fi
}

assert_contains() {
  local haystack=$1
  local needle=$2
  local label=$3
  if [[ "$haystack" != *"$needle"* ]]; then
    fail "$label: expected to contain '$needle', got:\n$haystack"
  fi
}

mkdir -p "$MOCK_BIN" "$APPS_DIR" "$BACKUP_DIR" "$CONFIG_DIR" "$BUNDLE_DIR"
: >"$MOCK_LOG"

cat >"${MOCK_BIN}/codesign" <<'EOF'
#!/usr/bin/env bash
printf 'codesign %s\n' "$*" >>"$MOCK_LOG"
EOF

cat >"${MOCK_BIN}/open" <<'EOF'
#!/usr/bin/env bash
printf 'open %s\n' "$*" >>"$MOCK_LOG"
EOF

cat >"${MOCK_BIN}/openlogi" <<'EOF'
#!/usr/bin/env bash
printf 'openlogi %s\n' "$*" >>"$MOCK_LOG"
if [ "${MOCK_RELOAD_FAIL:-0}" -eq 1 ]; then
  exit 1
fi
EOF

chmod +x "${MOCK_BIN}/codesign" "${MOCK_BIN}/open" "${MOCK_BIN}/openlogi"
export MOCK_LOG
export PATH="${MOCK_BIN}:${ORIGINAL_PATH}"

make_bundle() {
  local root=$1
  local name=$2
  local marker=$3
  mkdir -p "${root}/${name}/Contents/MacOS"
  printf '%s\n' "$marker" >"${root}/${name}/Contents/marker.txt"
}

run_switch() {
  "$SWITCH" \
    --apps-dir "$APPS_DIR" \
    --backup-dir "$BACKUP_DIR" \
    --config "$CONFIG_PATH" \
    "$@"
}

# 1. engine status & switching on minimal config omitting [app_settings]
cat >"$CONFIG_PATH" <<'EOF'
schema_version = 12

[devices."unit:11223344"]
smooth_wheel = true
EOF

status=$(run_switch engine status)
assert_eq "$status" "upstream_momentum" "engine status without [app_settings]"

run_switch engine options-plus >/dev/null
status=$(run_switch engine status)
assert_eq "$status" "options_plus" "engine status after switching to options-plus"

config_text=$(cat "$CONFIG_PATH")
assert_contains "$config_text" 'schema_version = 12' "preserves schema_version"
assert_contains "$config_text" 'scroll_engine_mode = "options_plus"' "inserts scroll_engine_mode"
assert_contains "$config_text" '[devices."unit:11223344"]' "preserves existing device table"
assert_contains "$config_text" 'smooth_wheel = true' "preserves device setting"

# Timestamped backup was created beside config
backup_count=$(find "$CONFIG_DIR" -maxdepth 1 -name 'config.toml.bak.*' | wc -l | tr -d ' ')
[ "$backup_count" -ge 1 ] || fail "expected timestamped config backup"

# Live reload was attempted and non-fatal when openlogi fails
assert_contains "$(cat "$MOCK_LOG")" "openlogi api reload" "engine switch triggers openlogi api reload"
MOCK_RELOAD_FAIL=1 run_switch engine upstream >/dev/null
status=$(run_switch engine status)
assert_eq "$status" "upstream_momentum" "engine switch back to upstream succeeds even if reload fails"

# 2. engine status when [app_settings] exists without scroll_engine_mode
cat >"$CONFIG_PATH" <<'EOF'
schema_version = 12

[app_settings]
smooth_scroll = true

[app_settings.momentum_scrolling]
enabled = true

[devices."unit:11223344"]
smooth_wheel = true
EOF

status=$(run_switch engine status)
assert_eq "$status" "upstream_momentum" "engine status when [app_settings] omits scroll_engine_mode"
run_switch engine options-plus >/dev/null
status=$(run_switch engine status)
assert_eq "$status" "options_plus" "engine options-plus inserts into existing [app_settings]"

python3 - "$CONFIG_PATH" <<'PY'
import sys, tomllib
with open(sys.argv[1], "rb") as fh:
    data = tomllib.load(fh)
assert data["app_settings"]["smooth_scroll"] is True
assert data["app_settings"]["scroll_engine_mode"] == "options_plus"
assert data["app_settings"]["momentum_scrolling"]["enabled"] is True
assert data["devices"]["unit:11223344"]["smooth_wheel"] is True
PY

# 3. --dry-run safety for engine
before_dry=$(cat "$CONFIG_PATH")
: >"$MOCK_LOG"
dry_out=$(run_switch --dry-run engine upstream)
assert_contains "$dry_out" "[dry-run]" "dry-run engine prints action"
assert_eq "$(cat "$CONFIG_PATH")" "$before_dry" "dry-run engine does not modify config"
assert_eq "$(cat "$MOCK_LOG")" "" "dry-run engine does not call openlogi"

# 4. backup-installed non-clobbering & --force
make_bundle "$APPS_DIR" "OpenLogi-Agent.app" "v0.8.18-agent"
make_bundle "$APPS_DIR" "OpenLogi.app" "v0.8.18-gui"

run_switch backup-installed >/dev/null
assert_eq "$(cat "${BACKUP_DIR}/installed/OpenLogi-Agent.app/Contents/marker.txt")" "v0.8.18-agent" "backup agent"
assert_eq "$(cat "${BACKUP_DIR}/installed/OpenLogi.app/Contents/marker.txt")" "v0.8.18-gui" "backup gui"
assert_eq "$(cat "${BACKUP_DIR}/installed/config.toml")" "$(cat "$CONFIG_PATH")" "backup config"

printf 'v0.8.18-modified\n' >"${APPS_DIR}/OpenLogi-Agent.app/Contents/marker.txt"
if run_switch backup-installed >/dev/null 2>&1; then
  fail "backup-installed should refuse to clobber existing snapshot without --force"
fi
assert_eq "$(cat "${BACKUP_DIR}/installed/OpenLogi-Agent.app/Contents/marker.txt")" "v0.8.18-agent" "non-clobber keeps original backup"

run_switch --force backup-installed >/dev/null
assert_eq "$(cat "${BACKUP_DIR}/installed/OpenLogi-Agent.app/Contents/marker.txt")" "v0.8.18-modified" "--force overwrites backup"

# Restore baseline backup for install/rollback checks
printf 'v0.8.18-agent\n' >"${APPS_DIR}/OpenLogi-Agent.app/Contents/marker.txt"
run_switch --force backup-installed >/dev/null

# 5. install auto-backup + scoped process stop + codesign designated requirement + bundle copy
rm -rf "${BACKUP_DIR:?}/installed"
make_bundle "$BUNDLE_DIR" "OpenLogi-Agent.app" "v0.9.0-agent"
make_bundle "$BUNDLE_DIR" "OpenLogi.app" "v0.9.0-gui"

# Launch one process scoped inside $APPS_DIR and one outside $APPS_DIR
bash -c "exec -a '${APPS_DIR}/OpenLogi-Agent.app/Contents/MacOS/openlogi-agent' sleep 30" &
scoped_pid=$!
PIDS_TO_CLEAN+=("$scoped_pid")

bash -c "exec -a '${WORK_DIR}/unrelated-OpenLogi-Agent.app/Contents/MacOS/openlogi-agent' sleep 30" &
unrelated_pid=$!
PIDS_TO_CLEAN+=("$unrelated_pid")
sleep 0.2

: >"$MOCK_LOG"
run_switch install "$BUNDLE_DIR" >/dev/null

# Auto-backup captured previous v0.8.18 bundles
assert_eq "$(cat "${BACKUP_DIR}/installed/OpenLogi-Agent.app/Contents/marker.txt")" "v0.8.18-agent" "install creates pre-install backup"
assert_eq "$(cat "${APPS_DIR}/OpenLogi-Agent.app/Contents/marker.txt")" "v0.9.0-agent" "install copies new agent bundle"
assert_eq "$(cat "${APPS_DIR}/OpenLogi.app/Contents/marker.txt")" "v0.9.0-gui" "install copies new gui bundle"

# Scoped process was stopped, unrelated process stayed alive
if kill -0 "$scoped_pid" >/dev/null 2>&1; then
  fail "install should have stopped $APPS_DIR-scoped process"
fi
if ! kill -0 "$unrelated_pid" >/dev/null 2>&1; then
  fail "install must NOT stop processes outside $APPS_DIR"
fi

log_text=$(cat "$MOCK_LOG")
assert_contains "$log_text" 'codesign --force --sign - -r=designated => identifier "org.openlogi.agent"' "install signs with designated requirement"
assert_contains "$log_text" "open -g ${APPS_DIR}/OpenLogi-Agent.app" "install launches agent with open -g"

# 6. --dry-run install/rollback make no modifications
: >"$MOCK_LOG"
run_switch --dry-run rollback >/dev/null
assert_eq "$(cat "${APPS_DIR}/OpenLogi-Agent.app/Contents/marker.txt")" "v0.9.0-agent" "dry-run rollback leaves bundles untouched"
assert_eq "$(cat "$MOCK_LOG")" "" "dry-run rollback does not sign or launch"

# 7. rollback stops scoped overlay/agent processes, restores bundles + config, re-signs, relaunches
bash -c "exec -a '${APPS_DIR}/OpenLogi.app/Contents/Library/LoginItems/OpenLogi Overlay.app/Contents/MacOS/openlogi-overlay' sleep 30" &
overlay_pid=$!
PIDS_TO_CLEAN+=("$overlay_pid")
sleep 0.2

printf 'mutated = true\n' >>"$CONFIG_PATH"
: >"$MOCK_LOG"
run_switch rollback >/dev/null

if kill -0 "$overlay_pid" >/dev/null 2>&1; then
  fail "rollback should stop $APPS_DIR-scoped openlogi-overlay process"
fi
assert_eq "$(cat "${APPS_DIR}/OpenLogi-Agent.app/Contents/marker.txt")" "v0.8.18-agent" "rollback restores agent bundle"
assert_eq "$(cat "${APPS_DIR}/OpenLogi.app/Contents/marker.txt")" "v0.8.18-gui" "rollback restores gui bundle"
assert_eq "$(cat "$CONFIG_PATH")" "$(cat "${BACKUP_DIR}/installed/config.toml")" "rollback restores config.toml"

rollback_log=$(cat "$MOCK_LOG")
assert_contains "$rollback_log" 'codesign --force --sign - -r=designated => identifier "org.openlogi.agent"' "rollback re-signs OpenLogi-Agent.app"
assert_contains "$rollback_log" "open -g ${APPS_DIR}/OpenLogi-Agent.app" "rollback relaunches agent"

# 8. [app_settings] followed directly by [[flow.peers]] array-of-tables header
cat >"$CONFIG_PATH" <<'EOF'
schema_version = 12

[app_settings]
smooth_scroll = true

[[flow.peers]]
name = "desk-linux"
public_key = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
EOF

run_switch engine options-plus >/dev/null
status=$(run_switch engine status)
assert_eq "$status" "options_plus" "engine status when [app_settings] precedes [[flow.peers]]"
python3 - "$CONFIG_PATH" <<'PY'
import sys, tomllib
with open(sys.argv[1], "rb") as fh:
    data = tomllib.load(fh)
assert data["app_settings"]["smooth_scroll"] is True
assert data["app_settings"]["scroll_engine_mode"] == "options_plus"
assert len(data["flow"]["peers"]) == 1
assert data["flow"]["peers"][0]["name"] == "desk-linux"
PY

# 9. [app_settings] at EOF without a trailing newline
printf 'schema_version = 12\n\n[app_settings]\nsmooth_scroll = true' >"$CONFIG_PATH"
run_switch engine options-plus >/dev/null
status=$(run_switch engine status)
assert_eq "$status" "options_plus" "engine status when [app_settings] final line lacks trailing newline"
python3 - "$CONFIG_PATH" <<'PY'
import sys, tomllib
with open(sys.argv[1], "rb") as fh:
    data = tomllib.load(fh)
assert data["app_settings"]["smooth_scroll"] is True
assert data["app_settings"]["scroll_engine_mode"] == "options_plus"
PY

printf 'schema_version = 12\n\n[app_settings]' >"$CONFIG_PATH"
run_switch engine options-plus >/dev/null
status=$(run_switch engine status)
assert_eq "$status" "options_plus" "engine status when empty [app_settings] header lacks trailing newline"

# 10. reload_running_agent falls back to APPS_DIR/OpenLogi.app/Contents/MacOS/openlogi
mkdir -p "${APPS_DIR}/OpenLogi.app/Contents/MacOS"
cat >"${APPS_DIR}/OpenLogi.app/Contents/MacOS/openlogi" <<'EOF'
#!/usr/bin/env bash
printf 'bundled-openlogi %s\n' "$*" >>"$MOCK_LOG"
EOF
chmod +x "${APPS_DIR}/OpenLogi.app/Contents/MacOS/openlogi"

no_cli_path=""
IFS=':' read -r -a path_parts <<<"$ORIGINAL_PATH"
for dir in "${path_parts[@]}"; do
  [ -n "$dir" ] || continue
  if [ -x "${dir}/openlogi" ]; then
    continue
  fi
  no_cli_path="${no_cli_path:+${no_cli_path}:}${dir}"
done

: >"$MOCK_LOG"
PATH="$no_cli_path" run_switch engine upstream >/dev/null
assert_contains "$(cat "$MOCK_LOG")" "bundled-openlogi api reload" "reload falls back to bundled OpenLogi.app CLI"

printf 'PASS: openlogi-switch.sh tests\n'
