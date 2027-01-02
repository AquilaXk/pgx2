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

if ! python3 -c 'import subprocess, sys; subprocess.run(sys.argv[1:], check=True, timeout=15, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)' osascript -e 'tell application "Pages"' -e 'with timeout of 10 seconds' -e 'launch' -e 'close every document saving no' -e 'end timeout' -e 'end tell' >/dev/null 2>&1; then
  fail_or_diag_unavailable "macOS GUI AppleEvents automation for Pages.app (${PAGES_VER}) is unavailable in this headless/non-interactive session."
fi

cleanup_pages_dialogs() {
  python3 - <<'PY' 2>/dev/null || true
import subprocess
script = '''
tell application "System Events"
  if exists process "Pages" then
    tell process "Pages"
      set res to ""
      repeat 3 times
        if (count of (windows whose subrole is "AXDialog")) > 0 then
          set w to item 1 of (windows whose subrole is "AXDialog")
          set texts to {}
          try
            repeat with t in static texts of w
              set end of texts to value of t
            end repeat
          end try
          set res to res & (texts as text) & "; "
          try
            click button 1 of w
          end try
          delay 0.2
        end if
      end repeat
      return res
    end tell
  end if
end tell
'''
r = subprocess.run(["osascript", "-e", script], capture_output=True, text=True, timeout=8)
if r.stdout.strip():
    print(r.stdout.strip())
PY
}

PASS_COUNT=0
FAIL_COUNT=0

echo "Stage 3: Interactive /Applications/Pages.app AppleEvents reopen check"
for f in "${CASES[@]}"; do
  base="$(basename "$f")"
  if out="$(python3 - "$f" <<'PY' 2>&1
import subprocess, sys
target = sys.argv[1]
script = '''
on run argv
  set targetPath to item 1 of argv
  set targetAlias to POSIX file targetPath
  tell application "Pages"
    with timeout of 15 seconds
      launch
      delay 0.3
      set docRef to open targetAlias
      delay 0.6
      set docName to name of docRef
      set bodyLen to 0
      try
        set bodyLen to length of (body text of docRef as text)
      on error
        set bodyLen to -1
      end try
      close docRef saving no
      close every document saving no
      return docName & "|body_chars=" & bodyLen
    end timeout
  end tell
end run
'''
try:
    proc = subprocess.run(
        ["osascript", "-", target],
        input=script,
        capture_output=True,
        text=True,
        timeout=25,
    )
except subprocess.TimeoutExpired:
    print("TIMEOUT: Pages.app AppleEvents open exceeded 25s", file=sys.stderr)
    sys.exit(1)
if proc.returncode != 0:
    msg = (proc.stderr or proc.stdout).strip()
    print(msg, file=sys.stderr)
    sys.exit(proc.returncode)
print(proc.stdout.strip())
PY
  )"; then
    echo "  PASS  ${base} -> ${out}"
    PASS_COUNT=$((PASS_COUNT + 1))
  else
    dlg="$(cleanup_pages_dialogs)"
    if [[ -n "${dlg}" ]]; then
      echo "  FAIL  ${base} -> ${out} [dialog: ${dlg}]"
    else
      echo "  FAIL  ${base} -> ${out}"
    fi
    FAIL_COUNT=$((FAIL_COUNT + 1))
  fi
done

python3 -c 'import subprocess, sys; subprocess.run(sys.argv[1:], timeout=10, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)' osascript -e 'tell application "Pages"' -e 'with timeout of 8 seconds' -e 'close every document saving no' -e 'end timeout' -e 'end tell' >/dev/null 2>&1 || true

echo ""
echo "Summary: passed=${PASS_COUNT} failed=${FAIL_COUNT} (Pages.app ${PAGES_VER})"
if [[ "${FAIL_COUNT}" -gt 0 ]]; then
  exit 1
fi
