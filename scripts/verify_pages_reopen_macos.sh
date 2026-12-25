#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
CLI_BIN="${PGX2_CLI:-${REPO_ROOT}/target/release/pgx2-cli}"
DIAGNOSTIC_ONLY=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --cli)
      CLI_BIN="$2"
      shift 2
      ;;
    --diagnostic-only)
      DIAGNOSTIC_ONLY=1
      shift
      ;;
    -h|--help)
      cat <<'USAGE'
Usage: scripts/verify_pages_reopen_macos.sh [--cli /path/to/pgx2-cli] [--diagnostic-only]

Local macOS host verification that tests whether pgx2-generated and
pgx2-roundtripped .pages archives reopen cleanly in /Applications/Pages.app
without error dialogs, plus macOS QuickLook (`qlmanage -t`) preview validation
and strict archive structural validation (`pgx2-cli validate --strict`).

Fail-closed policy:
- By default, returns non-zero (exit 2) if macOS, /Applications/Pages.app, or
  interactive AppleEvents GUI automation is unavailable (NEVER reports fake
  SKIP=success in headless CI).
- Pass --diagnostic-only ONLY for informational non-gating diagnostics when GUI
  automation is unavailable; even in diagnostic mode, roundtrip/validate/qlmanage
  failures still fail closed with exit 1.
USAGE
      exit 0
      ;;
    *)
      echo "ERROR: Unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

fail_or_diag_unavailable() {
  local reason="$1"
  if [[ "${DIAGNOSTIC_ONLY}" -eq 1 ]]; then
    echo "DIAGNOSTIC_UNVERIFIED (NOT CI PASS): ${reason}" >&2
    exit 0
  fi
  echo "FAIL_CLOSED: ${reason}" >&2
  echo "  Pages.app reopen did NOT execute. Run from an interactive macOS desktop terminal with Automation permission, or pass --diagnostic-only for non-gating diagnostics." >&2
  exit 2
}

if [[ "$(uname -s)" != "Darwin" ]]; then
  fail_or_diag_unavailable "macOS is required for Pages.app reopen verification."
fi

if [[ ! -x "${CLI_BIN}" ]]; then
  echo "ERROR: pgx2-cli binary not executable: ${CLI_BIN}" >&2
  exit 1
fi

TMP_DIR="$(mktemp -d /tmp/pgx2-pages-reopen.XXXXXX)"
trap 'rm -rf "${TMP_DIR}"' EXIT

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

ROUNDTRIP_CASES=(
  "${TMP_DIR}/rt_sample_content.pages"
  "${TMP_DIR}/rt_native_korean.pages"
  "${TMP_DIR}/rt_native_table_img.pages"
  "${TMP_DIR}/rt_kitchen_sink.pages"
)

echo "Stage 1: Strict archive structural validation (pgx2-cli validate --strict)"
for f in "${CASES[@]}"; do
  base="$(basename "$f")"
  "${CLI_BIN}" validate "$f" --strict --json >/dev/null
  echo "  VALIDATE_OK  ${base}"
done

echo "Stage 2: macOS QuickLook preview generation (qlmanage -t) on round-tripped real .pages"
QL_DIR="${TMP_DIR}/ql_out"
mkdir -p "${QL_DIR}"
for f in "${ROUNDTRIP_CASES[@]}"; do
  base="$(basename "$f")"
  if ! python3 -c 'import subprocess, sys; subprocess.run(sys.argv[1:], check=True, timeout=20, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)' qlmanage -t -s 800 -o "${QL_DIR}" "$f"; then
    echo "  FAIL  qlmanage failed or timed out on ${base}" >&2
    exit 1
  fi
  if [[ ! -s "${QL_DIR}/${base}.png" ]]; then
    echo "  FAIL  qlmanage produced no thumbnail for ${base}" >&2
    exit 1
  fi
  echo "  QUICKLOOK_OK ${base} -> $(wc -c < "${QL_DIR}/${base}.png" | tr -d ' ') bytes"
done

if [[ ! -d "/Applications/Pages.app" ]]; then
  fail_or_diag_unavailable "/Applications/Pages.app is not installed on this host."
fi

PAGES_VER="$(defaults read /Applications/Pages.app/Contents/Info CFBundleShortVersionString 2>/dev/null || echo unknown)"
echo "Pages.app version: ${PAGES_VER}"

if ! osascript -e 'tell application "Pages" to launch' >/dev/null 2>&1; then
  fail_or_diag_unavailable "macOS GUI AppleEvents automation for Pages.app (${PAGES_VER}) is unavailable in this headless/non-interactive session."
fi

PASS_COUNT=0
FAIL_COUNT=0

echo "Stage 3: Interactive /Applications/Pages.app AppleEvents reopen check"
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
