#!/usr/bin/env python3
"""Recurrence guard for .github/workflows/release.yml and opt-in desktop reopen workflow
(Python 3 stdlib only).

Verifies release and workflow invariants:
1. The crates.io publish job (`publish-crates` or `publish-crate`) does NOT
   declare `needs`, so binary/WASM build failures cannot block crates.io publish.
2. If an `aarch64-unknown-linux-gnu` matrix target is present, its `cross_apt`
   value includes both `gcc-aarch64-linux-gnu` and `libc6-dev-arm64-cross`.
3. The crates.io publish job contains the fail-closed token check marker
   `ERROR: CARGO_REGISTRY_TOKEN is required`.
4. When checking the repo default, verifies `scripts/publish_crates.sh` supports
   HTTP 429 `Please try again after` parsing capped by `CRATES_IO_MAX_RETRY_WAIT_SECS`.
5. When checking the repo default, verifies `.github/workflows/pages-reopen-macos.yml`
   remains opt-in (`workflow_dispatch` only, `self-hosted` runner, pinned 40-char SHAs,
   referencing an existing executable script).
"""

from __future__ import annotations

import argparse
import pathlib
import re
import sys

DEFAULT_WORKFLOW = ".github/workflows/release.yml"
DEFAULT_DESKTOP_REOPEN_WORKFLOW = ".github/workflows/pages-reopen-macos.yml"
DEFAULT_PUBLISH_SCRIPT = "scripts/publish_crates.sh"
PUBLISH_JOB_NAMES = ("publish-crates", "publish-crate")
ARM64_TARGET = "aarch64-unknown-linux-gnu"
REQUIRED_ARM64_PKGS = ("gcc-aarch64-linux-gnu", "libc6-dev-arm64-cross")
TOKEN_ERROR_MARKER = "ERROR: CARGO_REGISTRY_TOKEN is required"

_BLOCK_SCALAR_RE = re.compile(r":\s*[|>][+-]?\d*\s*(?:#.*)?$")
_KEY_VAL_RE = re.compile(r"^([A-Za-z0-9_-]+)\s*:(.*)$")
_USES_RE = re.compile(r"^\s*(?:-\s+)?uses\s*:\s*([^\s#]+)")
_PINNED_SHA_RE = re.compile(r"^[^@]+@[0-9a-f]{40}$")


def _indent_of(line: str) -> int:
    return len(line) - len(line.lstrip(" "))


def _is_blank_or_comment(line: str) -> bool:
    stripped = line.strip()
    return not stripped or stripped.startswith("#")


def _strip_yaml_scalar(raw: str) -> str:
    value = raw.strip()
    if not value:
        return ""
    if value[0] in ('"', "'"):
        quote = value[0]
        end = value.find(quote, 1)
        if end != -1:
            return value[1:end]
        return value.strip(quote)
    value = re.sub(r"\s+#.*$", "", value).strip()
    return value


def _parse_jobs(lines: list[str]) -> dict[str, tuple[int, list[tuple[int, str]]]]:
    """Return mapping of job_id -> (job_indent, [(line_no, raw_line), ...])."""
    jobs: dict[str, tuple[int, list[tuple[int, str]]]] = {}
    in_jobs = False
    job_indent: int | None = None
    current_job: str | None = None
    block_scalar_indent: int | None = None

    for idx, line in enumerate(lines, start=1):
        if not in_jobs:
            if re.match(r"^jobs\s*:(?:\s*#.*)?$", line):
                in_jobs = True
            continue

        if _is_blank_or_comment(line):
            if current_job is not None:
                jobs[current_job][1].append((idx, line))
            continue

        indent = _indent_of(line)

        if block_scalar_indent is not None:
            if indent > block_scalar_indent:
                if current_job is not None:
                    jobs[current_job][1].append((idx, line))
                continue
            block_scalar_indent = None

        if indent == 0:
            break

        if job_indent is None:
            job_indent = indent

        if indent == job_indent:
            m = _KEY_VAL_RE.match(line.strip())
            if m:
                current_job = m.group(1)
                jobs[current_job] = (job_indent, [])
                continue

        if current_job is not None:
            jobs[current_job][1].append((idx, line))
            if _BLOCK_SCALAR_RE.search(line):
                block_scalar_indent = indent

    return jobs


def _check_publish_job(
    jobs: dict[str, tuple[int, list[tuple[int, str]]]],
) -> list[str]:
    errors: list[str] = []
    publish_name = next((name for name in PUBLISH_JOB_NAMES if name in jobs), None)
    if publish_name is None:
        errors.append(
            f"missing crates.io publish job (expected one of {', '.join(PUBLISH_JOB_NAMES)})"
        )
        return errors

    job_indent, body = jobs[publish_name]
    prop_indent: int | None = None
    block_scalar_indent: int | None = None
    marker_found = False

    for line_no, line in body:
        stripped = line.strip()
        if not stripped:
            continue

        indent = _indent_of(line)

        if block_scalar_indent is not None:
            if indent > block_scalar_indent:
                if not stripped.startswith("#") and TOKEN_ERROR_MARKER in line:
                    marker_found = True
                continue
            block_scalar_indent = None

        if stripped.startswith("#"):
            continue

        if TOKEN_ERROR_MARKER in line:
            marker_found = True

        if prop_indent is None and indent > job_indent:
            prop_indent = indent

        if prop_indent is not None and indent == prop_indent:
            m = _KEY_VAL_RE.match(stripped)
            if m and m.group(1) == "needs":
                val = _strip_yaml_scalar(m.group(2)) or "<block>"
                errors.append(
                    f"job '{publish_name}' declares forbidden 'needs: {val}' at line {line_no}"
                )

        if _BLOCK_SCALAR_RE.search(line):
            block_scalar_indent = indent

    if not marker_found:
        errors.append(
            f"job '{publish_name}' is missing fail-closed token check marker: "
            f"{TOKEN_ERROR_MARKER!r}"
        )

    return errors


def _parse_flow_mapping(text: str) -> dict[str, str]:
    inner = text.strip()
    if inner.startswith("{") and inner.endswith("}"):
        inner = inner[1:-1]
    result: dict[str, str] = {}
    for part in inner.split(","):
        if ":" not in part:
            continue
        k, v = part.split(":", 1)
        result[k.strip()] = _strip_yaml_scalar(v)
    return result


def _extract_matrix_include_entries(
    lines: list[str],
) -> list[tuple[int, dict[str, str]]]:
    """Extract (start_line_no, field_dict) for every `matrix.include` list item."""
    entries: list[tuple[int, dict[str, str]]] = []
    block_scalar_indent: int | None = None
    include_indent: int | None = None
    item_indent: int | None = None
    current_start: int | None = None
    current_fields: dict[str, str] | None = None

    def flush() -> None:
        nonlocal current_start, current_fields
        if current_start is not None and current_fields is not None:
            entries.append((current_start, current_fields))
        current_start = None
        current_fields = None

    for idx, line in enumerate(lines, start=1):
        if _is_blank_or_comment(line):
            continue

        indent = _indent_of(line)

        if block_scalar_indent is not None:
            if indent > block_scalar_indent:
                continue
            block_scalar_indent = None

        stripped = line.strip()

        if include_indent is not None:
            if indent <= include_indent and not (
                indent == include_indent and stripped.startswith("- ")
            ):
                flush()
                include_indent = None
                item_indent = None
            else:
                if item_indent is None and stripped.startswith("- "):
                    item_indent = indent
                if item_indent is not None and indent == item_indent and stripped.startswith("- "):
                    flush()
                    current_start = idx
                    current_fields = {}
                    rest = stripped[2:].strip()
                    if rest.startswith("{") and rest.endswith("}"):
                        current_fields.update(_parse_flow_mapping(rest))
                    else:
                        m = _KEY_VAL_RE.match(rest)
                        if m:
                            current_fields[m.group(1)] = _strip_yaml_scalar(m.group(2))
                elif current_fields is not None and item_indent is not None and indent > item_indent:
                    m = _KEY_VAL_RE.match(stripped)
                    if m:
                        current_fields[m.group(1)] = _strip_yaml_scalar(m.group(2))

        if include_indent is None and re.match(r"^include\s*:(?:\s*#.*)?$", stripped):
            include_indent = indent
            item_indent = None

        if _BLOCK_SCALAR_RE.search(line):
            block_scalar_indent = indent

    flush()
    return entries


def _check_arm64_cross_apt(lines: list[str]) -> list[str]:
    errors: list[str] = []
    entries = _extract_matrix_include_entries(lines)
    for line_no, fields in entries:
        if fields.get("target") != ARM64_TARGET:
            continue
        cross_apt = fields.get("cross_apt", "")
        pkgs = set(cross_apt.split())
        missing = [pkg for pkg in REQUIRED_ARM64_PKGS if pkg not in pkgs]
        if missing:
            errors.append(
                f"matrix entry for '{ARM64_TARGET}' at line {line_no} is missing "
                f"required cross_apt package(s): {', '.join(missing)} "
                f"(found cross_apt={cross_apt!r})"
            )
    return errors


def _check_pinned_action_shas(path: pathlib.Path, lines: list[str]) -> list[str]:
    errors: list[str] = []
    for idx, line in enumerate(lines, start=1):
        if _is_blank_or_comment(line):
            continue
        m = _USES_RE.match(line)
        if not m:
            continue
        ref = m.group(1).strip().strip('"').strip("'")
        if ref.startswith("./") or ref.startswith("docker://"):
            continue
        if not _PINNED_SHA_RE.match(ref):
            errors.append(
                f"{path}:{idx}: GitHub Action reference is not pinned to a 40-char SHA: {ref!r}"
            )
    return errors


def check_workflow(path: pathlib.Path) -> list[str]:
    if not path.is_file():
        return [f"workflow file not found: {path}"]
    text = path.read_text(encoding="utf-8")
    lines = text.splitlines()
    jobs = _parse_jobs(lines)
    errors: list[str] = []
    errors.extend(_check_publish_job(jobs))
    errors.extend(_check_arm64_cross_apt(lines))
    errors.extend(_check_pinned_action_shas(path, lines))
    return errors


def check_desktop_reopen_workflow(repo_root: pathlib.Path) -> list[str]:
    wf_path = repo_root / DEFAULT_DESKTOP_REOPEN_WORKFLOW
    if not wf_path.is_file():
        return [f"desktop reopen workflow not found: {wf_path}"]
    text = wf_path.read_text(encoding="utf-8")
    lines = text.splitlines()
    errors: list[str] = []
    errors.extend(_check_pinned_action_shas(wf_path, lines))

    if "workflow_dispatch:" not in text:
        errors.append(f"{wf_path}: must declare workflow_dispatch trigger")
    for forbidden_trigger in ("push:", "pull_request:", "schedule:"):
        if re.search(rf"^\s+{re.escape(forbidden_trigger)}", text, flags=re.M):
            errors.append(
                f"{wf_path}: opt-in self-hosted desktop workflow must not enable {forbidden_trigger}"
            )
    if "self-hosted" not in text:
        errors.append(f"{wf_path}: must target a self-hosted macOS runner")
    script_rel = "scripts/verify_pages_reopen_macos.sh"
    if script_rel not in text:
        errors.append(f"{wf_path}: must invoke ./{script_rel}")
    elif not (repo_root / script_rel).is_file():
        errors.append(f"{wf_path}: referenced script missing: {script_rel}")
    return errors


def check_publish_script(repo_root: pathlib.Path) -> list[str]:
    script_path = repo_root / DEFAULT_PUBLISH_SCRIPT
    if not script_path.is_file():
        return [f"publish script not found: {script_path}"]
    text = script_path.read_text(encoding="utf-8")
    errors: list[str] = []
    for marker in (
        "CRATES_IO_MAX_RETRY_WAIT_SECS",
        "Please try again after",
        "index.crates.io",
        "cargo info --registry crates-io",
    ):
        if marker not in text:
            errors.append(f"{script_path}: missing required resilience marker {marker!r}")
    return errors


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Verify release and opt-in desktop workflow invariants (stdlib-only guard)."
    )
    parser.add_argument(
        "workflow",
        nargs="?",
        default=None,
        help=f"Path to release workflow YAML (default: {DEFAULT_WORKFLOW})",
    )
    args = parser.parse_args(argv)

    repo_root = pathlib.Path(__file__).resolve().parent.parent
    check_repo_extras = args.workflow is None

    if args.workflow is not None:
        workflow_path = pathlib.Path(args.workflow)
    else:
        cwd_candidate = pathlib.Path(DEFAULT_WORKFLOW)
        if cwd_candidate.is_file():
            workflow_path = cwd_candidate
            repo_root = pathlib.Path.cwd()
        else:
            workflow_path = repo_root / DEFAULT_WORKFLOW

    errors = check_workflow(workflow_path)
    if check_repo_extras:
        errors.extend(check_publish_script(repo_root))
        errors.extend(check_desktop_reopen_workflow(repo_root))

    if errors:
        for err in errors:
            print(f"FAIL: {err}", file=sys.stderr)
        return 1

    print(f"OK: release workflow checks passed ({workflow_path})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
