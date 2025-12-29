#!/usr/bin/env bash
if [[ -n "${KEYDO_LOG_PATH:-}" ]]; then
  exec 2> >(
    awk -v bin="${0##*/}" \
      '{ printf("%s %s %s\n", strftime("%Y-%m-%dT%H:%M:%SZ", systime()), bin, $0) }' \
      >> "${KEYDO_LOG_PATH}"
  )
fi

if ! command -v yazi >/dev/null 2>&1; then
  echo "yazi is required" >&2
  exit 1
fi

yazi
