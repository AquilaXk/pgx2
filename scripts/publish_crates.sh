#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"

MODE="dry-run"
POLL_TIMEOUT_SECS="${PGX2_PUBLISH_POLL_TIMEOUT_SECS:-180}"
POLL_INTERVAL_SECS="${PGX2_PUBLISH_POLL_INTERVAL_SECS:-5}"
MAX_RETRY_WAIT_SECS="${CRATES_IO_MAX_RETRY_WAIT_SECS:-900}"
MAX_RETRIES="${CRATES_IO_MAX_RETRIES:-6}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --list)
      MODE="list"
      shift
      ;;
    --dry-run)
      MODE="dry-run"
      shift
      ;;
    --execute)
      MODE="execute"
      shift
      ;;
    -h|--help)
      cat <<'USAGE'
Usage: scripts/publish_crates.sh [--list | --dry-run | --execute]

Computes a deterministic Kahn topological publish order across all publishable
library crates in the pgx2 workspace (failing closed on dependency cycles or
dependencies on publish = false crates).

Modes:
  --list      Print the topological publish order and exit.
  --dry-run   Default. Verify workspace publish dry-run and cargo package file lists.
  --execute   Publish crates to crates.io in topological order (CI release only;
              requires CARGO_REGISTRY_TOKEN; idempotently skips already-published
              versions via sparse index + cargo info, retries HTTP 429 responses
              by parsing `Please try again after <RFC 2822>` capped at
              CRATES_IO_MAX_RETRY_WAIT_SECS [default 900s], and waits up to 180s
              for crates.io index visibility).
USAGE
      exit 0
      ;;
    *)
      echo "ERROR: Unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

cd "${REPO_ROOT}"

PLAN_ROWS=()
while IFS= read -r row; do
  [[ -n "${row}" ]] && PLAN_ROWS+=("${row}")
done < <(
  python3 - <<'PY'
import heapq, json, subprocess, sys

meta = json.loads(
    subprocess.check_output(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"],
        text=True,
    )
)
pkgs = {p["name"]: p for p in meta.get("packages", [])}
publishable = {}
non_publishable = set()

for name, p in pkgs.items():
    pub = p.get("publish")
    if pub is None or len(pub) > 0:
        if not any("lib" in t.get("kind", []) for t in p.get("targets", [])):
            sys.exit(f"ERROR: publishable crate '{name}' does not have a lib target")
        publishable[name] = p
    else:
        non_publishable.add(name)

if not publishable:
    sys.exit("ERROR: no publishable crates found in workspace")

deps_of = {name: set() for name in publishable}
dependents_of = {name: set() for name in publishable}
in_degree = {name: 0 for name in publishable}

for name, p in publishable.items():
    for dep in p.get("dependencies", []):
        dep_name = dep["name"]
        dep_kind = dep.get("kind")
        if dep_kind not in (None, "build"):
            continue
        if dep_name in non_publishable:
            sys.exit(
                f"ERROR: publishable crate '{name}' depends on publish=false crate '{dep_name}'"
            )
        if dep_name in publishable and dep_name != name:
            if dep_name not in deps_of[name]:
                deps_of[name].add(dep_name)
                dependents_of[dep_name].add(name)
                in_degree[name] += 1

ready = [name for name, deg in in_degree.items() if deg == 0]
heapq.heapify(ready)
order = []

while ready:
    cur = heapq.heappop(ready)
    order.append(cur)
    for nxt in sorted(dependents_of[cur]):
        in_degree[nxt] -= 1
        if in_degree[nxt] == 0:
            heapq.heappush(ready, nxt)

if len(order) != len(publishable):
    remaining = sorted(set(publishable.keys()) - set(order))
    sys.exit(f"ERROR: dependency cycle detected among publishable crates: {remaining}")

for idx, name in enumerate(order, start=1):
    ver = publishable[name]["version"]
    dep_list = ",".join(sorted(deps_of[name])) or "-"
    has_dependents = "1" if dependents_of[name] else "0"
    print(f"{idx}\t{name}\t{ver}\t{has_dependents}\t{dep_list}")
PY
)

if [[ "${#PLAN_ROWS[@]}" -eq 0 ]]; then
  echo "ERROR: Empty topological publish plan" >&2
  exit 1
fi

echo "Topological publish order (${#PLAN_ROWS[@]} publishable crates):"
for row in "${PLAN_ROWS[@]}"; do
  IFS=$'\t' read -r idx name ver _has_deps deps <<< "${row}"
  printf "  %2d. %-18s v%-8s deps=[%s]\n" "${idx}" "${name}" "${ver}" "${deps}"
done

if [[ "${MODE}" == "list" ]]; then
  exit 0
fi

if [[ "${MODE}" == "dry-run" ]]; then
  echo ""
  echo "Verifying cargo package file lists (--no-verify --list) for all ${#PLAN_ROWS[@]} crates..."
  for row in "${PLAN_ROWS[@]}"; do
    IFS=$'\t' read -r idx name ver _has_deps _deps <<< "${row}"
    pkg_list="$(cargo package --no-verify --list --locked -p "${name}")"
    file_count="$(printf '%s\n' "${pkg_list}" | grep -c . || true)"
    if [[ "${file_count}" -eq 0 ]]; then
      echo "ERROR: cargo package --list returned 0 files for ${name}" >&2
      exit 1
    fi
    if printf '%s\n' "${pkg_list}" | grep -Eq '(^|/)\.git/|(^|/)target/|(^|/)\.env$'; then
      echo "ERROR: forbidden path detected in cargo package list for ${name}" >&2
      exit 1
    fi
    printf "  [%2d/%2d] %-18s v%-8s packaged_files=%d\n" "${idx}" "${#PLAN_ROWS[@]}" "${name}" "${ver}" "${file_count}"
  done

  echo ""
  echo "Running cargo publish --workspace --dry-run --locked..."
  cargo publish --workspace --dry-run --locked
  echo "OK: dry-run publish and package list verification passed for all ${#PLAN_ROWS[@]} crates."
  exit 0
fi

# MODE == execute
if [[ -z "${CARGO_REGISTRY_TOKEN:-}" ]]; then
  echo "ERROR: CARGO_REGISTRY_TOKEN must be set for --execute mode" >&2
  exit 1
fi

crate_version_visible_in_sparse_index() {
  local crate="$1"
  local ver="$2"
  python3 - "${crate}" "${ver}" <<'PY'
import json, sys, urllib.error, urllib.request

name = sys.argv[1].lower()
ver = sys.argv[2]
n = len(name)
if n == 1:
    rel = f"1/{name}"
elif n == 2:
    rel = f"2/{name}"
elif n == 3:
    rel = f"3/{name[0]}/{name}"
else:
    rel = f"{name[:2]}/{name[2:4]}/{name}"

url = f"https://index.crates.io/{rel}"
req = urllib.request.Request(url, headers={"User-Agent": "pgx2-publish-script"})
try:
    with urllib.request.urlopen(req, timeout=15) as resp:
        for raw_line in resp.read().decode("utf-8", errors="replace").splitlines():
            raw_line = raw_line.strip()
            if not raw_line:
                continue
            try:
                entry = json.loads(raw_line)
            except json.JSONDecodeError:
                continue
            if entry.get("vers") == ver:
                sys.exit(0)
except (urllib.error.URLError, TimeoutError, OSError):
    pass
sys.exit(1)
PY
}

crate_version_visible_on_crates_io() {
  local crate="$1"
  local ver="$2"
  if crate_version_visible_in_sparse_index "${crate}" "${ver}"; then
    return 0
  fi
  cargo info --registry crates-io "${crate}@${ver}" >/dev/null 2>&1
}

wait_for_crates_io_index() {
  local crate="$1"
  local ver="$2"
  local elapsed=0
  while (( elapsed < POLL_TIMEOUT_SECS )); do
    if crate_version_visible_on_crates_io "${crate}" "${ver}"; then
      echo "  [visible] ${crate}@${ver} appeared in crates.io index after ${elapsed}s"
      return 0
    fi
    sleep "${POLL_INTERVAL_SECS}"
    elapsed=$(( elapsed + POLL_INTERVAL_SECS ))
  done
  echo "ERROR: Timed out after ${POLL_TIMEOUT_SECS}s waiting for ${crate}@${ver} on crates.io" >&2
  return 1
}

parse_retry_wait_secs() {
  local log_file="$1"
  local attempt="$2"
  python3 - "${log_file}" "${attempt}" <<'PY'
import datetime, email.utils, math, pathlib, re, sys

text = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8", errors="replace")
attempt = int(sys.argv[2])

if re.search(r"already exists on crates\.io index|crate version .* is already uploaded", text, flags=re.I):
    print("ALREADY_PUBLISHED")
    sys.exit(0)

is_429 = bool(
    re.search(r"\b429\b|Too Many Requests|Please try again after", text, flags=re.I)
)
if not is_429:
    print("FATAL")
    sys.exit(0)

m = re.search(
    r"Please try again after\s+([A-Za-z]{3},\s+\d{1,2}\s+[A-Za-z]{3}\s+\d{4}\s+\d{2}:\d{2}:\d{2}\s+(?:GMT|UTC|[+-]\d{4}))",
    text,
    flags=re.I,
)
if m:
    try:
        target = email.utils.parsedate_to_datetime(m.group(1))
        if target.tzinfo is None:
            target = target.replace(tzinfo=datetime.timezone.utc)
        now = datetime.datetime.now(datetime.timezone.utc)
        delta = math.ceil((target - now).total_seconds()) + 5
        wait_secs = max(5, delta)
        print(f"RETRY:{wait_secs}")
        sys.exit(0)
    except (TypeError, ValueError):
        pass

fallback_secs = min(300, 30 * (2 ** max(0, attempt - 1)))
print(f"RETRY:{fallback_secs}")
PY
}

publish_crate_with_retry() {
  local crate="$1"
  local ver="$2"
  local tmp_log
  tmp_log="$(mktemp)"
  trap 'rm -f "${tmp_log}"' RETURN

  local attempt=1
  while (( attempt <= MAX_RETRIES )); do
    set +e
    cargo publish -p "${crate}" --locked 2>&1 | tee "${tmp_log}"
    local rc="${PIPESTATUS[0]}"
    set -e

    if [[ "${rc}" -eq 0 ]]; then
      return 0
    fi

    local decision
    decision="$(parse_retry_wait_secs "${tmp_log}" "${attempt}")"
    if [[ "${decision}" == "ALREADY_PUBLISHED" ]]; then
      echo "  [idempotent] ${crate}@${ver} is already uploaded on crates.io"
      return 0
    fi
    if [[ "${decision}" == RETRY:* ]]; then
      local wait_secs="${decision#RETRY:}"
      if (( wait_secs > MAX_RETRY_WAIT_SECS )); then
        echo "ERROR: crates.io HTTP 429 retry wait (${wait_secs}s) exceeds CRATES_IO_MAX_RETRY_WAIT_SECS (${MAX_RETRY_WAIT_SECS}s) for ${crate}@${ver}" >&2
        return 1
      fi
      if (( attempt == MAX_RETRIES )); then
        echo "ERROR: Exhausted ${MAX_RETRIES} retries on crates.io HTTP 429 for ${crate}@${ver}" >&2
        return 1
      fi
      echo "  [rate-limit 429] Waiting ${wait_secs}s before retry $((attempt + 1))/${MAX_RETRIES} for ${crate}@${ver}..."
      sleep "${wait_secs}"
      attempt=$(( attempt + 1 ))
      continue
    fi

    echo "ERROR: cargo publish failed (exit ${rc}) for ${crate}@${ver}" >&2
    return "${rc}"
  done
  return 1
}

echo ""
echo "Executing topological crates.io publish for ${#PLAN_ROWS[@]} crates (max 429 wait=${MAX_RETRY_WAIT_SECS}s)..."
for row in "${PLAN_ROWS[@]}"; do
  IFS=$'\t' read -r idx name ver has_dependents _deps <<< "${row}"
  if crate_version_visible_on_crates_io "${name}" "${ver}"; then
    echo "  [${idx}/${#PLAN_ROWS[@]}] SKIP ${name}@${ver} (already published on crates.io)"
    continue
  fi

  echo "  [${idx}/${#PLAN_ROWS[@]}] PUBLISH ${name}@${ver}..."
  publish_crate_with_retry "${name}" "${ver}"

  if [[ "${has_dependents}" == "1" ]]; then
    echo "  [${idx}/${#PLAN_ROWS[@]}] Waiting for ${name}@${ver} in crates.io index (up to ${POLL_TIMEOUT_SECS}s)..."
    wait_for_crates_io_index "${name}" "${ver}"
  fi
done

echo "OK: all ${#PLAN_ROWS[@]} crates verified/published on crates.io."
