#!/usr/bin/env bash
if [[ -n "${KEYDO_LOG_PATH:-}" ]]; then
  exec 2> >(
    awk -v bin="${0##*/}" \
      '{ printf("%s %s %s\n", strftime("%Y-%m-%dT%H:%M:%SZ", systime()), bin, $0) }' \
      >> "${KEYDO_LOG_PATH}"
  )
fi

if [[ -z "${KEYDO_SERVER_ID:-}" ]]; then
  echo "KEYDO_SERVER_ID is required" >&2
  exit 1
fi

if [[ -z "${KEYDO_WINDOW_ID:-}" ]]; then
  echo "KEYDO_WINDOW_ID is required" >&2
  exit 1
fi

if ! command -v yazi >/dev/null 2>&1; then
  echo "yazi is required" >&2
  exit 1
fi

if ! command -v keydo_cli >/dev/null 2>&1; then
  echo "keydo_cli is required" >&2
  exit 1
fi

paths=$(yazi --chooser-file=/dev/stdout)

if [[ -z "${paths}" ]]; then
  echo "keydo_file_explorer: no selection returned from yazi" >&2
  exit 0
fi

selected_path="$(printf '%s\n' "${paths}" | head -n 1)"
if [[ -z "${selected_path}" ]]; then
  echo "keydo_file_explorer: selection first line is empty" >&2
  exit 0
fi

escape_for_shlex() {
  local input="$1"
  input=${input//"'"/"'\"'\"'"}
  printf "'%s'" "${input}"
}

command_line="keydo_core_actions.open_file $(escape_for_shlex "${selected_path}")"
keydo_cli action \
  --server "${KEYDO_SERVER_ID}" \
  --window "${KEYDO_WINDOW_ID}" \
  --command "${command_line}"
