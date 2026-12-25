#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
CLI_BIN="${PGX2_CLI:-${REPO_ROOT}/target/release/pgx2-cli}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --cli)
      CLI_BIN="$2"
      shift 2
      ;;
    -h|--help)
      cat <<'USAGE'
Usage: scripts/verify_pages_reopen_macos.sh [--cli /path/to/pgx2-cli]

Local macOS host verification that tests whether pgx2-generated and
pgx2-roundtripped .pages archives reopen cleanly in /Applications/Pages.app
without error dialogs. Portable CI uses verify_iwa_structural_roundtrip in
pgx2-corpus instead.
USAGE
      exit 0
      ;;
    *)
      echo "ERROR: Unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "SKIP: macOS is required for Pages.app reopen verification."
  exit 0
fi

if [[ ! -d "/Applications/Pages.app" ]]; then
  echo "SKIP: /Applications/Pages.app is not installed on this host."
  exit 0
fi

if [[ ! -x "${CLI_BIN}" ]]; then
  echo "ERROR: pgx2-cli binary not executable: ${CLI_BIN}" >&2
  exit 1
fi

PAGES_VER="$(defaults read /Applications/Pages.app/Contents/Info CFBundleShortVersionString 2>/dev/null || echo unknown)"
TMP_DIR="$(mktemp -d /tmp/pgx2-pages-reopen.XXXXXX)"
trap 'rm -rf "${TMP_DIR}"' EXIT

echo "Pages.app version: ${PAGES_VER}"
echo "CLI binary: ${CLI_BIN}"
echo "Work dir: ${TMP_DIR}"

"${CLI_BIN}" init-sample -o "${TMP_DIR}/init_sample.pages" >/dev/null
"${CLI_BIN}" roundtrip "${REPO_ROOT}/fixtures/samples/sample-content.pages" "${TMP_DIR}/rt_sample_content.pages" >/dev/null
"${CLI_BIN}" roundtrip "${REPO_ROOT}/fixtures/samples/native_pages/native_korean_typography.pages" "${TMP_DIR}/rt_native_korean.pages" >/dev/null
"${CLI_BIN}" roundtrip "${REPO_ROOT}/fixtures/samples/native_pages/native_wp_korean_table_image.pages" "${TMP_DIR}/rt_native_table_img.pages" >/dev/null
"${CLI_BIN}" roundtrip "${REPO_ROOT}/fixtures/samples/kitchen-sink.pages" "${TMP_DIR}/rt_kitchen_sink.pages" >/dev/null

CASES=(
  "${TMP_DIR}/init_sample.pages"
  "${TMP_DIR}/rt_sample_content.pages"
  "${TMP_DIR}/rt_native_korean.pages"
  "${TMP_DIR}/rt_native_table_img.pages"
  "${TMP_DIR}/rt_kitchen_sink.pages"
)

PASS_COUNT=0
FAIL_COUNT=0

if ! osascript -e 'tell application "Pages" to launch' >/dev/null 2>&1; then
  echo "SKIP: macOS GUI AppleEvents automation for Pages.app (${PAGES_VER}) is unavailable in this headless/non-interactive session."
  echo "      Run this script from an interactive macOS desktop terminal with Automation permission, or rely on portable CI structural roundtrip validation (verify_iwa_structural_roundtrip)."
  exit 0
fi

for f in "${CASES[@]}"; do
  base="$(basename "$f")"
  if out="$(osascript - "$f" <<'APPLESCRIPT' 2>&1
on run argv
  set targetPath to item 1 of argv
  set targetAlias to POSIX file targetPath
  tell application "Pages"
    launch
    delay 0.5
    set docRef to open targetAlias
    delay 0.8
    set docName to name of docRef
    set bodyLen to 0
    try
      set bodyLen to length of (body text of docRef as text)
    on error
      set bodyLen to -1
    end try
    close docRef saving no
    return docName & "|body_chars=" & bodyLen
  end tell
end run
APPLESCRIPT
  )"; then
    echo "  PASS  ${base} -> ${out}"
    PASS_COUNT=$((PASS_COUNT + 1))
  else
    echo "  FAIL  ${base} -> ${out}"
    FAIL_COUNT=$((FAIL_COUNT + 1))
  fi
done

echo ""
echo "Summary: passed=${PASS_COUNT} failed=${FAIL_COUNT} (Pages.app ${PAGES_VER})"
if [[ "${FAIL_COUNT}" -gt 0 ]]; then
  exit 1
fi
