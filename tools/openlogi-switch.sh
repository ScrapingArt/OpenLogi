#!/usr/bin/env bash
# Switch OpenLogi scroll engines, back up installed macOS bundles, install
# replacement bundles with designated-requirement ad-hoc signing, or roll back.

set -euo pipefail

APPS_DIR="${HOME}/Applications"
BACKUP_DIR="${HOME}/.config/openlogi/backups"
CONFIG_PATH="${HOME}/.config/openlogi/config.toml"
DRY_RUN=0
FORCE=0

DESIGNATED_REQ='designated => identifier "org.openlogi.agent"'

die() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}

log() {
  printf '%s\n' "$*"
}

need_value() {
  [ "$#" -ge 2 ] || die "$1 requires a value"
  [ -n "$2" ] || die "$1 requires a non-empty value"
}

usage() {
  cat <<EOF
Usage:
  $0 [OPTIONS] engine status|upstream|options-plus
  $0 [OPTIONS] backup-installed [SNAPSHOT_DIR]
  $0 [OPTIONS] install <BUNDLE_DIR>
  $0 [OPTIONS] rollback [SNAPSHOT_DIR]

Options:
  --apps-dir DIR     Target Applications directory (default: ~/Applications)
  --backup-dir DIR   Backup snapshots directory (default: ~/.config/openlogi/backups)
  --config PATH      Config file path (default: ~/.config/openlogi/config.toml)
  --dry-run          Print planned operations without modifying files or processes
  --force            Allow overwriting an existing backup snapshot
  --help, -h         Show this help
EOF
}

POSITIONAL=()
while [ "$#" -gt 0 ]; do
  case "$1" in
    --apps-dir)
      need_value "$@"
      APPS_DIR=$2
      shift 2
      ;;
    --apps-dir=*)
      APPS_DIR=${1#--apps-dir=}
      [ -n "$APPS_DIR" ] || die "--apps-dir requires a non-empty value"
      shift
      ;;
    --backup-dir)
      need_value "$@"
      BACKUP_DIR=$2
      shift 2
      ;;
    --backup-dir=*)
      BACKUP_DIR=${1#--backup-dir=}
      [ -n "$BACKUP_DIR" ] || die "--backup-dir requires a non-empty value"
      shift
      ;;
    --config)
      need_value "$@"
      CONFIG_PATH=$2
      shift 2
      ;;
    --config=*)
      CONFIG_PATH=${1#--config=}
      [ -n "$CONFIG_PATH" ] || die "--config requires a non-empty value"
      shift
      ;;
    --dry-run)
      DRY_RUN=1
      shift
      ;;
    --force)
      FORCE=1
      shift
      ;;
    --help | -h)
      usage
      exit 0
      ;;
    --)
      shift
      while [ "$#" -gt 0 ]; do
        POSITIONAL+=("$1")
        shift
      done
      ;;
    -*)
      die "unknown option: $1"
      ;;
    *)
      POSITIONAL+=("$1")
      shift
      ;;
  esac
done

[ "${#POSITIONAL[@]}" -ge 1 ] || {
  usage >&2
  exit 1
}

read_scroll_engine_mode() {
  python3 - "$CONFIG_PATH" <<'PY'
import sys
import tomllib

path = sys.argv[1]
with open(path, "rb") as fh:
    data = tomllib.load(fh)

app_settings = data.get("app_settings")
if isinstance(app_settings, dict):
    mode = app_settings.get("scroll_engine_mode")
    if isinstance(mode, str) and mode:
        print(mode)
        raise SystemExit(0)

print("upstream_momentum")
PY
}

write_scroll_engine_mode() {
  local mode=$1
  local tmp_file
  tmp_file=$(mktemp "${CONFIG_PATH}.tmp.XXXXXXXXXX")
  if ! python3 - "$CONFIG_PATH" "$mode" "$tmp_file" <<'PY'; then
import re
import sys
import tomllib

src_path, mode, dst_path = sys.argv[1], sys.argv[2], sys.argv[3]
with open(src_path, "r", encoding="utf-8") as fh:
    original = fh.read()

lines = original.splitlines(keepends=True)
section_re = re.compile(r"^\s*(?:\[\[([^\[\]]+)\]\]|\[([^\[\]]+)\])\s*(?:#.*)?$")
key_re = re.compile(r"^(\s*)scroll_engine_mode\s*=.*?(\s*(?:#.*)?)$")

app_start = None
app_end = len(lines)
first_table = None

for idx, line in enumerate(lines):
    m = section_re.match(line.rstrip("\r\n"))
    if not m:
        continue
    is_array_table = m.group(1) is not None
    name = (m.group(1) or m.group(2)).strip()
    if first_table is None:
        first_table = idx
    if app_start is None and not is_array_table and name == "app_settings":
        app_start = idx
    elif app_start is not None:
        app_end = idx
        break

new_assignment = f'scroll_engine_mode = "{mode}"\n'

if app_start is not None:
    replaced = False
    for idx in range(app_start + 1, app_end):
        km = key_re.match(lines[idx].rstrip("\r\n"))
        if km:
            comment = km.group(2)
            lines[idx] = f'{km.group(1)}scroll_engine_mode = "{mode}"{comment}\n'
            replaced = True
            break
    if not replaced:
        insert_at = app_end
        while insert_at > app_start + 1 and lines[insert_at - 1].strip() == "":
            insert_at -= 1
        if not lines[insert_at - 1].endswith("\n"):
            lines[insert_at - 1] += "\n"
        lines.insert(insert_at, new_assignment)
else:
    block = ["[app_settings]\n", new_assignment]
    if first_table is not None:
        insert_at = first_table
        if insert_at > 0 and lines[insert_at - 1].strip() != "":
            block.insert(0, "\n")
        block.append("\n")
        lines[insert_at:insert_at] = block
    else:
        if lines and not lines[-1].endswith("\n"):
            lines[-1] += "\n"
        if lines and lines[-1].strip() != "":
            block.insert(0, "\n")
        lines.extend(block)

updated = "".join(lines)
parsed = tomllib.loads(updated)
if parsed.get("app_settings", {}).get("scroll_engine_mode") != mode:
    raise RuntimeError("failed to verify updated scroll_engine_mode")

with open(dst_path, "w", encoding="utf-8") as fh:
    fh.write(updated)
PY
    rm -f "$tmp_file"
    die "failed to update scroll_engine_mode in $CONFIG_PATH"
  fi
  mv "$tmp_file" "$CONFIG_PATH"
}

timestamped_config_backup() {
  local stamp candidate n
  stamp=$(date +%Y%m%d-%H%M%S)
  candidate="${CONFIG_PATH}.bak.${stamp}"
  n=1
  while [ -e "$candidate" ]; do
    candidate="${CONFIG_PATH}.bak.${stamp}.${n}"
    n=$((n + 1))
  done
  cp -p "$CONFIG_PATH" "$candidate"
  log "Backed up config to $candidate"
}

reload_running_agent() {
  if [ "$DRY_RUN" -eq 1 ]; then
    log "[dry-run] would run: openlogi api reload"
    return 0
  fi
  local cli=""
  if command -v openlogi >/dev/null 2>&1; then
    cli="openlogi"
  elif [ -x "${APPS_DIR}/OpenLogi.app/Contents/MacOS/openlogi" ]; then
    cli="${APPS_DIR}/OpenLogi.app/Contents/MacOS/openlogi"
  fi
  if [ -n "$cli" ]; then
    "$cli" api reload >/dev/null 2>&1 ||
      printf 'warning: openlogi api reload failed (agent may not be running)\n' >&2
  fi
}

cmd_engine() {
  [ "${#POSITIONAL[@]}" -eq 2 ] || die "usage: engine status|upstream|options-plus"
  local sub=${POSITIONAL[1]}
  [ -f "$CONFIG_PATH" ] || die "config file not found: $CONFIG_PATH"

  local target_mode
  case "$sub" in
    status)
      read_scroll_engine_mode
      return 0
      ;;
    upstream)
      target_mode="upstream_momentum"
      ;;
    options-plus)
      target_mode="options_plus"
      ;;
    *)
      die "unknown engine subcommand: $sub (expected status|upstream|options-plus)"
      ;;
  esac

  if [ "$DRY_RUN" -eq 1 ]; then
    log "[dry-run] would back up $CONFIG_PATH and set scroll_engine_mode = \"$target_mode\""
    reload_running_agent
    return 0
  fi

  timestamped_config_backup
  write_scroll_engine_mode "$target_mode"
  log "Set scroll_engine_mode = \"$target_mode\" in $CONFIG_PATH"
  reload_running_agent
}

resolve_apps_prefixes() {
  local clean=${APPS_DIR%/}
  printf '%s\n' "$clean"
  if [ -d "$clean" ]; then
    local phys
    phys=$(CDPATH='' cd "$clean" && pwd -P)
    if [ "$phys" != "$clean" ]; then
      printf '%s\n' "$phys"
    fi
  fi
}

stop_apps_dir_processes() {
  if [ "$DRY_RUN" -eq 1 ]; then
    log "[dry-run] would stop processes running from $APPS_DIR"
    return 0
  fi

  local prefixes=()
  local line
  while IFS= read -r line; do
    prefixes+=("$line")
  done < <(resolve_apps_prefixes)

  local pids=()
  local pid cmd prefix
  while IFS= read -r line; do
    pid=${line%% *}
    cmd=${line#* }
    [ -n "$pid" ] || continue
    [ "$pid" != "$$" ] || continue
    for prefix in "${prefixes[@]}"; do
      case "$cmd" in
        "${prefix}/OpenLogi-Agent.app/"* | "${prefix}/OpenLogi.app/"*)
          pids+=("$pid")
          break
          ;;
      esac
    done
  done < <(ps -axo pid=,command= | sed 's/^[[:space:]]*//')

  if [ "${#pids[@]}" -eq 0 ]; then
    return 0
  fi

  for pid in "${pids[@]}"; do
    kill -TERM "$pid" >/dev/null 2>&1 || true
  done

  local attempt=0
  while [ "$attempt" -lt 20 ]; do
    local any_alive=0
    for pid in "${pids[@]}"; do
      if kill -0 "$pid" >/dev/null 2>&1; then
        any_alive=1
        break
      fi
    done
    [ "$any_alive" -eq 0 ] && return 0
    sleep 0.1
    attempt=$((attempt + 1))
  done

  for pid in "${pids[@]}"; do
    kill -KILL "$pid" >/dev/null 2>&1 || true
  done
}

snapshot_has_content() {
  local dir=$1
  [ -d "${dir}/OpenLogi-Agent.app" ] || [ -d "${dir}/OpenLogi.app" ] || [ -f "${dir}/config.toml" ]
}

installed_has_content() {
  [ -d "${APPS_DIR}/OpenLogi-Agent.app" ] || [ -d "${APPS_DIR}/OpenLogi.app" ] || [ -f "$CONFIG_PATH" ]
}

create_snapshot() {
  local snapshot_dir=$1
  local allow_overwrite=$2

  if [ -e "$snapshot_dir" ] && [ "$allow_overwrite" -eq 0 ]; then
    die "snapshot already exists at $snapshot_dir (pass --force to overwrite)"
  fi

  if ! installed_has_content; then
    die "nothing found to back up in $APPS_DIR or $CONFIG_PATH"
  fi

  if [ "$DRY_RUN" -eq 1 ]; then
    log "[dry-run] would snapshot installed bundles and config to $snapshot_dir"
    return 0
  fi

  local parent
  parent=$(dirname "$snapshot_dir")
  mkdir -p "$parent"
  local staging
  staging=$(mktemp -d "${parent}/.snapshot-staging.XXXXXXXXXX")
  local copied=0

  local bundle
  for bundle in OpenLogi-Agent.app OpenLogi.app; do
    if [ -d "${APPS_DIR}/${bundle}" ]; then
      ditto "${APPS_DIR}/${bundle}" "${staging}/${bundle}"
      copied=1
    fi
  done
  if [ -f "$CONFIG_PATH" ]; then
    ditto "$CONFIG_PATH" "${staging}/config.toml"
    copied=1
  fi

  if [ "$copied" -eq 0 ]; then
    rm -rf "$staging"
    die "nothing found to back up in $APPS_DIR or $CONFIG_PATH"
  fi

  if [ -e "$snapshot_dir" ]; then
    rm -rf "$snapshot_dir"
  fi
  mv "$staging" "$snapshot_dir"
  log "Backed up installed artifacts to $snapshot_dir"
}

sign_agent_bundle() {
  local agent_app="${APPS_DIR}/OpenLogi-Agent.app"
  [ -d "$agent_app" ] || return 0
  if [ "$DRY_RUN" -eq 1 ]; then
    log "[dry-run] would run: codesign --force --sign - -r='${DESIGNATED_REQ}' ${agent_app}"
    return 0
  fi
  codesign --force --sign - "-r=${DESIGNATED_REQ}" "$agent_app"
}

launch_agent_bundle() {
  local agent_app="${APPS_DIR}/OpenLogi-Agent.app"
  [ -d "$agent_app" ] || return 0
  if [ "$DRY_RUN" -eq 1 ]; then
    log "[dry-run] would run: open -g ${agent_app}"
    return 0
  fi
  open -g "$agent_app"
}

cmd_backup_installed() {
  [ "${#POSITIONAL[@]}" -le 2 ] || die "usage: backup-installed [SNAPSHOT_DIR]"
  local snapshot_dir="${BACKUP_DIR}/installed"
  if [ "${#POSITIONAL[@]}" -eq 2 ]; then
    snapshot_dir=${POSITIONAL[1]}
  fi
  create_snapshot "$snapshot_dir" "$FORCE"
}

cmd_install() {
  [ "${#POSITIONAL[@]}" -eq 2 ] || die "usage: install <BUNDLE_DIR>"
  local bundle_dir=${POSITIONAL[1]}
  [ -d "$bundle_dir" ] || die "bundle directory not found: $bundle_dir"
  if [ ! -d "${bundle_dir}/OpenLogi-Agent.app" ] && [ ! -d "${bundle_dir}/OpenLogi.app" ]; then
    die "no OpenLogi-Agent.app or OpenLogi.app found in $bundle_dir"
  fi

  local default_snapshot="${BACKUP_DIR}/installed"
  if [ ! -e "$default_snapshot" ] && installed_has_content; then
    create_snapshot "$default_snapshot" 0
  fi

  stop_apps_dir_processes

  if [ "$DRY_RUN" -eq 1 ]; then
    log "[dry-run] would install bundles from $bundle_dir into $APPS_DIR"
    sign_agent_bundle
    launch_agent_bundle
    return 0
  fi

  mkdir -p "$APPS_DIR"
  local bundle
  for bundle in OpenLogi.app OpenLogi-Agent.app; do
    if [ -d "${bundle_dir}/${bundle}" ]; then
      rm -rf "${APPS_DIR:?}/${bundle}"
      ditto "${bundle_dir}/${bundle}" "${APPS_DIR}/${bundle}"
      log "Installed ${APPS_DIR}/${bundle}"
    fi
  done

  sign_agent_bundle
  launch_agent_bundle
}

cmd_rollback() {
  [ "${#POSITIONAL[@]}" -le 2 ] || die "usage: rollback [SNAPSHOT_DIR]"
  local snapshot_dir="${BACKUP_DIR}/installed"
  if [ "${#POSITIONAL[@]}" -eq 2 ]; then
    snapshot_dir=${POSITIONAL[1]}
  fi

  [ -d "$snapshot_dir" ] || die "snapshot directory not found: $snapshot_dir"
  snapshot_has_content "$snapshot_dir" || die "snapshot directory contains no bundles or config: $snapshot_dir"

  stop_apps_dir_processes

  if [ "$DRY_RUN" -eq 1 ]; then
    log "[dry-run] would restore snapshot from $snapshot_dir to $APPS_DIR and $CONFIG_PATH"
    if [ -d "${snapshot_dir}/OpenLogi-Agent.app" ]; then
      log "[dry-run] would run: codesign --force --sign - -r='${DESIGNATED_REQ}' ${APPS_DIR}/OpenLogi-Agent.app"
      log "[dry-run] would run: open -g ${APPS_DIR}/OpenLogi-Agent.app"
    fi
    return 0
  fi

  mkdir -p "$APPS_DIR"
  local bundle
  for bundle in OpenLogi.app OpenLogi-Agent.app; do
    if [ -d "${snapshot_dir}/${bundle}" ]; then
      rm -rf "${APPS_DIR:?}/${bundle}"
      ditto "${snapshot_dir}/${bundle}" "${APPS_DIR}/${bundle}"
      log "Restored ${APPS_DIR}/${bundle}"
    fi
  done

  if [ -f "${snapshot_dir}/config.toml" ]; then
    mkdir -p "$(dirname "$CONFIG_PATH")"
    ditto "${snapshot_dir}/config.toml" "$CONFIG_PATH"
    log "Restored $CONFIG_PATH"
  fi

  sign_agent_bundle
  launch_agent_bundle
}

SUBCOMMAND=${POSITIONAL[0]}
case "$SUBCOMMAND" in
  engine)
    cmd_engine
    ;;
  backup-installed)
    cmd_backup_installed
    ;;
  install)
    cmd_install
    ;;
  rollback)
    cmd_rollback
    ;;
  *)
    die "unknown subcommand: $SUBCOMMAND"
    ;;
esac
