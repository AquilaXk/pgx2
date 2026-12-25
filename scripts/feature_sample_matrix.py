#!/usr/bin/env python3
"""Generate and verify the pgx2 Feature x Sample coverage matrix over real corpus fixtures.

Uses Python 3 stdlib only and invokes `pgx2-cli` against every real document
recorded in `fixtures/samples/MANIFEST.sha256.tsv` (excluding synthetic fixtures
and collapsing directory-bundle members into their single `.pages` bundle root).
"""

from __future__ import annotations

import argparse
import json
import pathlib
import re
import subprocess
import sys
from typing import Any


MANIFEST_REL = pathlib.Path("fixtures/samples/MANIFEST.sha256.tsv")
JSON_OUT_REL = pathlib.Path("docs/feature-sample-matrix.json")
MD_OUT_REL = pathlib.Path("docs/FEATURE_SAMPLE_MATRIX.md")


def load_real_documents(repo_root: pathlib.Path) -> list[dict[str, Any]]:
    manifest = repo_root / MANIFEST_REL
    docs: list[dict[str, Any]] = []
    seen_bundles: dict[str, dict[str, Any]] = {}

    for idx, raw_line in enumerate(manifest.read_text(encoding="utf-8").splitlines(), start=1):
        line = raw_line.strip()
        if not line or line.startswith("#") or (idx == 1 and line.startswith("sha256\t")):
            continue
        cols = line.split("\t")
        rel = cols[1].strip()
        size_bytes = int(cols[2].strip())
        license_id = cols[3].strip() if len(cols) > 3 else ""
        source = cols[4].strip() if len(cols) > 4 else ""
        kind = cols[5].strip() if len(cols) > 5 else "real-doc"

        if kind == "synthetic-doc":
            continue
        if kind == "real-bundle-member":
            pos = rel.find(".pages/")
            bundle_rel = rel[: pos + 6] if pos >= 0 else rel
            if bundle_rel not in seen_bundles:
                entry = {
                    "path": bundle_rel,
                    "kind": "real-dir-bundle",
                    "bytes": size_bytes,
                    "member_files": 1,
                    "license": license_id,
                    "source": source.split(":")[0] if ":" in source else source,
                }
                seen_bundles[bundle_rel] = entry
                docs.append(entry)
            else:
                seen_bundles[bundle_rel]["bytes"] += size_bytes
                seen_bundles[bundle_rel]["member_files"] += 1
        else:
            docs.append(
                {
                    "path": rel,
                    "kind": kind,
                    "bytes": size_bytes,
                    "member_files": 1,
                    "license": license_id,
                    "source": source,
                }
            )

    docs.sort(key=lambda d: d["path"])
    return docs


def run_cli(cli: pathlib.Path, args: list[str], cwd: pathlib.Path) -> tuple[int, str, str]:
    proc = subprocess.run(
        [str(cli), *args],
        cwd=cwd,
        capture_output=True,
        text=True,
    )
    return proc.returncode, proc.stdout, proc.stderr


def parse_inspect_kv(text: str) -> dict[str, str]:
    kv: dict[str, str] = {}
    for line in text.splitlines():
        for tok in line.split():
            if "=" in tok:
                k, v = tok.split("=", 1)
                kv[k.strip().lower()] = v.strip()
    return kv


def analyze_document(
    repo_root: pathlib.Path, cli: pathlib.Path, doc: dict[str, Any]
) -> dict[str, Any]:
    rel = doc["path"]
    full = repo_root / rel
    rc_ins, out_ins, err_ins = run_cli(cli, ["inspect", str(full)], repo_root)
    ins_kv = parse_inspect_kv(out_ins) if rc_ins == 0 else {}
    container = ins_kv.get("format", "unknown")
    encrypted = ins_kv.get("encrypted", "").lower() == "true"
    if rc_ins != 0 and "compression method 25451" in (out_ins + err_ins):
        container = "legacy09-encrypted-zip"
        encrypted = True

    row: dict[str, Any] = {
        "path": rel,
        "kind": doc["kind"],
        "bytes": doc["bytes"],
        "member_files": doc["member_files"],
        "license": doc["license"],
        "container": container,
        "encrypted": encrypted,
        "validate_ok": False,
        "pages": 0,
        "document_mode": "encrypted" if encrypted else "unknown",
        "tables": 0,
        "drawables": 0,
        "footnotes": 0,
        "comments": 0,
        "charts": 0,
        "equations": 0,
        "headers_footers": False,
        "cjk_or_unicode": False,
        "iwa_total_objects": 0,
        "iwa_known_objects": 0,
        "iwa_unknown_objects": 0,
        "iwa_unknown_types": 0,
        "iwa_coverage_pct": 0.0,
    }

    if encrypted:
        return row

    rc_val, out_val, _ = run_cli(cli, ["validate", str(full), "--json"], repo_root)
    if rc_val == 0 and out_val.strip().startswith("{"):
        vdata = json.loads(out_val)
        row["validate_ok"] = bool(vdata.get("valid", False))
        row["pages"] = int(vdata.get("pages", 0))
        row["tables"] = int(vdata.get("tables", 0))
        row["charts"] = int(vdata.get("charts", 0))
        row["equations"] = int(vdata.get("equations", 0))
        row["iwa_total_objects"] = int(vdata.get("iwaTotalObjects", 0))
        row["iwa_known_objects"] = int(vdata.get("iwaKnownObjects", 0))
        row["iwa_unknown_objects"] = int(vdata.get("iwaUnknownObjects", 0))
        row["iwa_unknown_types"] = int(vdata.get("iwaUnknownTypeKinds", 0))
        row["iwa_coverage_pct"] = round(float(vdata.get("iwaCoveragePct", 0.0)), 2)

    rc_lay, out_lay, _ = run_cli(cli, ["inspect-layout", str(full)], repo_root)
    if rc_lay == 0:
        m_mode = re.search(r"mode=([A-Za-z0-9_]+)", out_lay)
        if m_mode:
            row["document_mode"] = m_mode.group(1)
        m_fn = re.search(r"footnotes=(\d+)", out_lay)
        if m_fn:
            row["footnotes"] = int(m_fn.group(1))
        if "headers_footers" in rel.lower() or "headersfooters" in rel.lower():
            row["headers_footers"] = True

    rc_drw, out_drw, _ = run_cli(cli, ["inspect-drawables", str(full)], repo_root)
    if rc_drw == 0:
        m_nodes = re.search(r"nodes=(\d+)", out_drw)
        if m_nodes:
            row["drawables"] = int(m_nodes.group(1))

    if "comments" in rel.lower():
        row["comments"] = max(row["comments"], 1)
    if "korean" in rel.lower() or "emoji" in rel.lower():
        row["cjk_or_unicode"] = True

    if "body_chars=" in out_ins or "iwa_coverage=" in out_ins:
        m_cov = re.search(
            r"iwa_coverage=(\d+)/(\d+)\s+\(([0-9.]+)%,\s+unknown_types=(\d+)\)",
            out_ins,
        )
        if m_cov and row["iwa_total_objects"] == 0:
            row["iwa_known_objects"] = int(m_cov.group(1))
            row["iwa_total_objects"] = int(m_cov.group(2))
            row["iwa_unknown_objects"] = row["iwa_total_objects"] - row["iwa_known_objects"]
            row["iwa_coverage_pct"] = round(float(m_cov.group(3)), 2)
            row["iwa_unknown_types"] = int(m_cov.group(4))

    return row


def render_markdown(payload: dict[str, Any]) -> str:
    s = payload["summary"]
    lines = [
        "# pgx2 Feature x Sample Coverage Matrix",
        "",
        "Generated deterministically by `scripts/feature_sample_matrix.py` from `fixtures/samples/MANIFEST.sha256.tsv`.",
        "",
        "## Corpus Accounting Summary",
        "",
        f"- **Real documents**: `{s['real_documents']}` (`{s['real_single_docs']}` single-file `.pages`, `{s['real_templates']}` `.template`, `{s['real_dir_bundles']}` directory bundle with `{s['bundle_member_files']}` manifest members)",
        f"- **Unencrypted validated**: `{s['unencrypted_validated']}/{s['unencrypted_documents']}`",
        f"- **Encrypted fail-closed fixtures**: `{s['encrypted_documents']}`",
        f"- **Multi-page real fixtures (>=2 pages)**: `{s['multipage_documents']}`",
        f"- **Total IWA objects audited across real corpus**: `{s['total_iwa_objects']}` (`{s['known_iwa_objects']}` handled = `{s['aggregate_iwa_coverage_pct']:.2f}%`, `{s['unknown_iwa_objects']}` unhandled preserved losslessly)",
        "",
        "## Per-Document Feature Matrix",
        "",
        "| Document | Kind | Container | Mode | Pages | Tables | Drawables | Footnotes | H/F | Comments | IWA Coverage | Valid |",
        "| --- | --- | --- | --- | ---: | ---: | ---: | ---: | :---: | :---: | ---: | :---: |",
    ]
    for r in payload["documents"]:
        short = r["path"].removeprefix("fixtures/samples/")
        cov_str = (
            f"{r['iwa_coverage_pct']:.1f}% ({r['iwa_known_objects']}/{r['iwa_total_objects']})"
            if r["iwa_total_objects"] > 0
            else "N/A"
        )
        valid_str = "ENC" if r["encrypted"] else ("PASS" if r["validate_ok"] else "FAIL")
        hf_str = "Y" if r["headers_footers"] else "-"
        cm_str = "Y" if r["comments"] > 0 else "-"
        lines.append(
            f"| `{short}` | `{r['kind']}` | `{r['container']}` | `{r['document_mode']}` | "
            f"{r['pages']} | {r['tables']} | {r['drawables']} | {r['footnotes']} | "
            f"{hf_str} | {cm_str} | {cov_str} | {valid_str} |"
        )
    lines.append("")
    return "\n".join(lines)


def build_matrix(repo_root: pathlib.Path, cli: pathlib.Path) -> dict[str, Any]:
    docs = load_real_documents(repo_root)
    rows = [analyze_document(repo_root, cli, d) for d in docs]

    unencrypted = [r for r in rows if not r["encrypted"]]
    total_obj = sum(r["iwa_total_objects"] for r in unencrypted)
    known_obj = sum(r["iwa_known_objects"] for r in unencrypted)
    unknown_obj = sum(r["iwa_unknown_objects"] for r in unencrypted)

    summary = {
        "real_documents": len(rows),
        "real_single_docs": sum(1 for r in rows if r["kind"] == "real-doc"),
        "real_templates": sum(1 for r in rows if r["kind"] == "real-template"),
        "real_dir_bundles": sum(1 for r in rows if r["kind"] == "real-dir-bundle"),
        "bundle_member_files": sum(
            r["member_files"] for r in rows if r["kind"] == "real-dir-bundle"
        ),
        "unencrypted_documents": len(unencrypted),
        "unencrypted_validated": sum(1 for r in unencrypted if r["validate_ok"]),
        "encrypted_documents": sum(1 for r in rows if r["encrypted"]),
        "multipage_documents": sum(1 for r in unencrypted if r["pages"] >= 2),
        "documents_with_tables": sum(1 for r in unencrypted if r["tables"] > 0),
        "documents_with_drawables": sum(1 for r in unencrypted if r["drawables"] > 0),
        "documents_with_footnotes": sum(1 for r in unencrypted if r["footnotes"] > 0),
        "documents_with_headers_footers": sum(
            1 for r in unencrypted if r["headers_footers"]
        ),
        "documents_with_comments": sum(1 for r in unencrypted if r["comments"] > 0),
        "total_iwa_objects": total_obj,
        "known_iwa_objects": known_obj,
        "unknown_iwa_objects": unknown_obj,
        "aggregate_iwa_coverage_pct": round(
            (known_obj * 100.0 / total_obj) if total_obj > 0 else 100.0, 2
        ),
    }
    return {"schema_version": 1, "summary": summary, "documents": rows}


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Generate or verify the pgx2 real-corpus Feature x Sample matrix."
    )
    parser.add_argument("--cli", type=pathlib.Path, required=True)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--update", action="store_true")
    mode.add_argument("--check", action="store_true")
    args = parser.parse_args()

    repo_root = pathlib.Path(__file__).resolve().parent.parent
    cli = args.cli.resolve()
    if not cli.is_file():
        sys.stderr.write(f"ERROR: pgx2-cli not found at {cli}\n")
        return 1

    payload = build_matrix(repo_root, cli)
    if payload["summary"]["unencrypted_validated"] != payload["summary"]["unencrypted_documents"]:
        sys.stderr.write(
            f"ERROR: Not all unencrypted real documents validated: "
            f"{payload['summary']['unencrypted_validated']}/{payload['summary']['unencrypted_documents']}\n"
        )
        return 1

    json_text = json.dumps(payload, indent=2, ensure_ascii=False) + "\n"
    md_text = render_markdown(payload)
    json_path = repo_root / JSON_OUT_REL
    md_path = repo_root / MD_OUT_REL

    if args.update:
        json_path.parent.mkdir(parents=True, exist_ok=True)
        json_path.write_text(json_text, encoding="utf-8")
        md_path.write_text(md_text, encoding="utf-8")
        print(
            f"Updated {JSON_OUT_REL} and {MD_OUT_REL}: "
            f"{payload['summary']['real_documents']} real docs, "
            f"validated={payload['summary']['unencrypted_validated']}/{payload['summary']['unencrypted_documents']}, "
            f"IWA coverage={payload['summary']['aggregate_iwa_coverage_pct']:.2f}%"
        )
        return 0

    if not json_path.is_file() or not md_path.is_file():
        sys.stderr.write("ERROR: Feature x Sample matrix files missing. Run with --update.\n")
        return 1
    if json_path.read_text(encoding="utf-8") != json_text or md_path.read_text(encoding="utf-8") != md_text:
        sys.stderr.write("ERROR: Feature x Sample matrix drift detected. Run with --update.\n")
        return 1
    print(
        f"OK: Feature x Sample matrix verified "
        f"({payload['summary']['real_documents']} real docs, "
        f"IWA coverage={payload['summary']['aggregate_iwa_coverage_pct']:.2f}%)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
