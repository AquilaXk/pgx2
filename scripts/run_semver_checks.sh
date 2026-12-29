#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
BASELINE_FILE="${REPO_ROOT}/docs/api/semver-baseline.txt"
FROZEN_V2_BASELINE_REV="fb34e4ecdd47a91cf48d9d2b46dc1018d74b3f66"

PRINT_PLAN=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --print-plan)
      PRINT_PLAN=1
      shift
      ;;
    -h|--help)
      cat <<'USAGE'
Usage: scripts/run_semver_checks.sh [--print-plan]

Runs cargo-semver-checks across all publishable library crates in the pgx2
workspace (enforcing 2.0.0 SemVer compatibility).

Options:
  --print-plan   Discover crates, detect crates.io status and git baseline,
                 and print the execution plan without running cargo-semver-checks.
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

PUBLISHABLE_CRATES=()
while IFS= read -r crate_name; do
  [[ -n "${crate_name}" ]] && PUBLISHABLE_CRATES+=("${crate_name}")
done < <(
  python3 - <<'PY'
import json, subprocess, sys

meta = json.loads(
    subprocess.check_output(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"],
        text=True,
    )
)
crates = []
for pkg in meta.get("packages", []):
    pub = pkg.get("publish")
    if pub is not None and len(pub) == 0:
        continue
    has_lib = any("lib" in t.get("kind", []) for t in pkg.get("targets", []))
    if not has_lib:
        sys.exit(f"ERROR: publishable crate '{pkg['name']}' has no library target")
    crates.append(pkg["name"])

crates.sort(key=lambda name: (0 if name == "pgx2" else 1, name))
for name in crates:
    print(name)
PY
)

if [[ "${#PUBLISHABLE_CRATES[@]}" -eq 0 ]]; then
  echo "ERROR: No publishable library crates discovered from cargo metadata" >&2
  exit 1
fi

is_published_on_crates_io() {
  local crate="$1"
  cargo info --registry crates-io "${crate}" >/dev/null 2>&1
}

resolve_workspace_version() {
  python3 - <<'PY'
import pathlib, re, sys

toml = pathlib.Path("Cargo.toml").read_text(encoding="utf-8")
m = re.search(r'(?ms)^\[workspace\.package\]\s.*?^version\s*=\s*"([0-9]+)\.([0-9]+)\.([0-9]+[^"]*)"', toml)
if not m:
    sys.exit("ERROR: could not parse [workspace.package] version from Cargo.toml")
print(f"{m.group(1)}.{m.group(2)}.{m.group(3)} {m.group(1)}")
PY
}

read -r WORKSPACE_VERSION WORKSPACE_MAJOR < <(resolve_workspace_version)

validate_semver_baseline_governance() {
  if [[ ! -f "${BASELINE_FILE}" ]]; then
    echo "ERROR: Baseline file not found: ${BASELINE_FILE}" >&2
    exit 1
  fi

  local rev=""
  while IFS= read -r line; do
    line="${line%%#*}"
    line="$(echo "${line}" | tr -d '[:space:]')"
    if [[ -n "${line}" ]]; then
      rev="${line}"
      break
    fi
  done < "${BASELINE_FILE}"

  if [[ -z "${rev}" ]]; then
    echo "ERROR: Baseline file ${BASELINE_FILE} does not contain a commit SHA" >&2
    exit 1
  fi
  if ! git rev-parse --verify --quiet "${rev}^{commit}" >/dev/null; then
    echo "ERROR: Baseline rev '${rev}' from ${BASELINE_FILE} is not a valid commit in this git history (ensure fetch-depth: 0)" >&2
    exit 1
  fi

  local changelog="${REPO_ROOT}/CHANGELOG.md"
  if [[ ! -f "${changelog}" ]]; then
    echo "ERROR: CHANGELOG.md not found; required for SemVer baseline governance." >&2
    exit 1
  fi

  if [[ "${WORKSPACE_MAJOR}" -eq 2 ]]; then
    if [[ "${rev}" != "${FROZEN_V2_BASELINE_REV}" ]]; then
      echo "ERROR: 2.0.0 API Freeze Violation: workspace version is ${WORKSPACE_VERSION} (major=2), so advancing docs/api/semver-baseline.txt from frozen 2.0.0 baseline (${FROZEN_V2_BASELINE_REV}) to '${rev}' is FORBIDDEN. Breaking changes require bumping workspace version to 3.0.0 with a '### Breaking Changes' section in CHANGELOG.md." >&2
      exit 1
    fi
    if [[ -n "${GITHUB_BASE_REF:-}" ]] && git rev-parse --verify --quiet "origin/${GITHUB_BASE_REF}^{commit}" >/dev/null; then
      if ! git diff --quiet "origin/${GITHUB_BASE_REF}" -- docs/api/semver-baseline.txt; then
        echo "ERROR: 2.0.0 API Freeze Violation: docs/api/semver-baseline.txt cannot be modified while workspace major version is 2 (${WORKSPACE_VERSION})." >&2
        exit 1
      fi
    fi
  else
    if ! grep -Eq '^###[[:space:]]+Breaking Changes' "${changelog}"; then
      echo "ERROR: SemVer governance violation: major version ${WORKSPACE_VERSION} baseline change requires a '### Breaking Changes' section in CHANGELOG.md." >&2
      exit 1
    fi
  fi

  local short_rev="${rev:0:7}"
  if ! grep -Fq "${short_rev}" "${changelog}"; then
    echo "ERROR: SemVer governance violation: docs/api/semver-baseline.txt (${rev}) has no matching baseline/version/breaking-change record (${short_rev}) in CHANGELOG.md (no silent baseline resets)." >&2
    exit 1
  fi
  if [[ -n "${GITHUB_BASE_REF:-}" ]] && git rev-parse --verify --quiet "origin/${GITHUB_BASE_REF}^{commit}" >/dev/null; then
    if ! git diff --quiet "origin/${GITHUB_BASE_REF}" -- docs/api/semver-baseline.txt; then
      if git diff --quiet "origin/${GITHUB_BASE_REF}" -- CHANGELOG.md; then
        echo "ERROR: SemVer governance violation: docs/api/semver-baseline.txt changed relative to origin/${GITHUB_BASE_REF} without updating CHANGELOG.md." >&2
        exit 1
      fi
    fi
  fi

  echo "${rev}"
}

resolve_unpublished_baseline() {
  local governed_rev=""
  governed_rev="$(validate_semver_baseline_governance)"

  local base_ref="${BASE_REF:-${GITHUB_BASE_REF:-}}"
  if [[ "${GITHUB_EVENT_NAME:-}" == "pull_request" && -n "${base_ref}" ]]; then
    if git rev-parse --verify --quiet "origin/${base_ref}^{commit}" >/dev/null; then
      local pr_base_sha head_sha
      pr_base_sha="$(git rev-parse --verify "origin/${base_ref}^{commit}")"
      head_sha="$(git rev-parse --verify "HEAD^{commit}")"
      if [[ "${pr_base_sha}" != "${head_sha}" ]]; then
        echo "pr-base origin/${base_ref}"
        return 0
      fi
    fi
  fi

  local latest_tag=""
  while IFS= read -r tag; do
    if [[ -n "${tag}" ]]; then
      latest_tag="${tag}"
      break
    fi
  done < <(git tag --list "v${WORKSPACE_MAJOR}.*" --sort=-v:refname)

  if [[ -n "${latest_tag}" ]]; then
    local tag_sha head_sha
    tag_sha="$(git rev-parse --verify "${latest_tag}^{commit}")"
    head_sha="$(git rev-parse --verify "HEAD^{commit}")"
    if [[ "${tag_sha}" != "${head_sha}" ]]; then
      echo "git-tag ${latest_tag}"
      return 0
    fi
  fi

  echo "semver-baseline.txt ${governed_rev}"
}

PUBLISHED_CRATES=()
UNPUBLISHED_CRATES=()
for crate in "${PUBLISHABLE_CRATES[@]}"; do
  if is_published_on_crates_io "${crate}"; then
    PUBLISHED_CRATES+=("${crate}")
  else
    UNPUBLISHED_CRATES+=("${crate}")
  fi
done

validate_semver_baseline_governance >/dev/null

BASELINE_SOURCE=""
BASELINE_REV=""
if [[ "${#UNPUBLISHED_CRATES[@]}" -gt 0 ]]; then
  read -r BASELINE_SOURCE BASELINE_REV < <(resolve_unpublished_baseline)
  BASELINE_FULL="$(git rev-parse --verify "${BASELINE_REV}^{commit}")"
  HEAD_FULL="$(git rev-parse --verify "HEAD^{commit}")"
  if [[ "${BASELINE_FULL}" == "${HEAD_FULL}" ]]; then
    echo "ERROR: SemVer bypass rejected: baseline commit (${BASELINE_FULL}) equals HEAD (${HEAD_FULL}). Baseline must point to a strictly prior commit." >&2
    exit 1
  fi
  if ! git merge-base --is-ancestor "${BASELINE_FULL}" "${HEAD_FULL}"; then
    echo "ERROR: SemVer governance violation: baseline commit (${BASELINE_FULL}) is not an ancestor of HEAD (${HEAD_FULL})." >&2
    exit 1
  fi
fi

echo "pgx2 SemVer check plan:"
echo "  workspace_version: ${WORKSPACE_VERSION} (2.0.x API freeze active: $([[ "${WORKSPACE_MAJOR}" -eq 2 ]] && echo yes || echo no))"
echo "  publishable_crates (${#PUBLISHABLE_CRATES[@]}): ${PUBLISHABLE_CRATES[*]}"
echo "  published_on_crates_io (${#PUBLISHED_CRATES[@]}): ${PUBLISHED_CRATES[*]:-<none>}"
echo "  unpublished_on_crates_io (${#UNPUBLISHED_CRATES[@]}): ${UNPUBLISHED_CRATES[*]:-<none>}"
if [[ "${#UNPUBLISHED_CRATES[@]}" -gt 0 ]]; then
  echo "  unpublished_baseline: ${BASELINE_REV} (source: ${BASELINE_SOURCE})"
fi

PUBLISHED_CMD=()
if [[ "${#PUBLISHED_CRATES[@]}" -gt 0 ]]; then
  PUBLISHED_CMD=(cargo semver-checks check-release)
  for crate in "${PUBLISHED_CRATES[@]}"; do
    PUBLISHED_CMD+=(-p "${crate}")
  done
  echo "  command[published]: ${PUBLISHED_CMD[*]}"
fi

UNPUBLISHED_CMD=()
if [[ "${#UNPUBLISHED_CRATES[@]}" -gt 0 ]]; then
  UNPUBLISHED_CMD=(
    cargo semver-checks check-release
    --baseline-rev "${BASELINE_REV}"
    --release-type minor
  )
  for crate in "${UNPUBLISHED_CRATES[@]}"; do
    UNPUBLISHED_CMD+=(-p "${crate}")
  done
  echo "  command[unpublished]: ${UNPUBLISHED_CMD[*]}"
fi

if [[ "${PRINT_PLAN}" -eq 1 ]]; then
  exit 0
fi

if ! cargo semver-checks --version >/dev/null 2>&1; then
  echo "ERROR: cargo-semver-checks is not installed. Install with: cargo install cargo-semver-checks@0.52.0" >&2
  exit 1
fi

if [[ "${#PUBLISHED_CMD[@]}" -gt 0 ]]; then
  echo "Running SemVer checks against crates.io for ${#PUBLISHED_CRATES[@]} published crate(s)..."
  "${PUBLISHED_CMD[@]}"
fi

if [[ "${#UNPUBLISHED_CMD[@]}" -gt 0 ]]; then
  echo "Running 2.0.0 strict SemVer checks against ${BASELINE_REV} (${BASELINE_SOURCE}) for ${#UNPUBLISHED_CRATES[@]} unpublished crate(s)..."
  "${UNPUBLISHED_CMD[@]}"
fi

echo "OK: cargo-semver-checks passed for all ${#PUBLISHABLE_CRATES[@]} publishable crates."
