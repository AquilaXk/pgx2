#!/usr/bin/env python3
"""Deterministic Public API snapshot generator and CI drift guard for pgx2.

Uses Python 3 stdlib only. Runs `cargo rustdoc` JSON output across all
publishable workspace library crates and emits a canonical, diff-friendly
snapshot at `docs/api/public-api.snapshot.txt`.
"""

from __future__ import annotations

import argparse
import difflib
import json
import os
import pathlib
import subprocess
import sys
from typing import Any


DEFAULT_SNAPSHOT_REL = pathlib.Path("docs/api/public-api.snapshot.txt")
FACADE_CRATE = "pgx2"


def run_cargo_metadata(repo_root: pathlib.Path) -> dict[str, Any]:
    out = subprocess.check_output(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"],
        cwd=repo_root,
        text=True,
    )
    return json.loads(out)


def is_publishable(pkg: dict[str, Any]) -> bool:
    pub = pkg.get("publish")
    return pub is None or len(pub) > 0


def find_lib_target_name(pkg: dict[str, Any]) -> str | None:
    for target in pkg.get("targets", []):
        kinds = target.get("kind", [])
        if "lib" in kinds:
            return str(target["name"]).replace("-", "_")
    return None


def discover_crates(
    meta: dict[str, Any],
) -> tuple[str, list[tuple[str, str]], list[str]]:
    workspace_version = ""
    publishable: list[tuple[str, str]] = []
    non_publishable: list[str] = []

    for pkg in meta.get("packages", []):
        name = str(pkg["name"])
        if name == FACADE_CRATE:
            workspace_version = str(pkg["version"])
        if is_publishable(pkg):
            lib_name = find_lib_target_name(pkg)
            if lib_name is None:
                raise RuntimeError(
                    f"Publishable crate '{name}' does not expose a library target"
                )
            publishable.append((name, lib_name))
        else:
            non_publishable.append(name)

    if not workspace_version and meta.get("packages"):
        workspace_version = str(meta["packages"][0]["version"])

    publishable.sort(key=lambda item: (0 if item[0] == FACADE_CRATE else 1, item[0]))
    non_publishable.sort()
    return workspace_version, publishable, non_publishable


def generate_rustdoc_json(
    repo_root: pathlib.Path, target_dir: pathlib.Path, pkg_name: str, lib_name: str
) -> dict[str, Any]:
    env = os.environ.copy()
    env["RUSTC_BOOTSTRAP"] = "1"
    cmd = [
        "cargo",
        "rustdoc",
        "--locked",
        "--lib",
        "-p",
        pkg_name,
        "--no-default-features",
        "--",
        "-Z",
        "unstable-options",
        "--output-format",
        "json",
    ]
    proc = subprocess.run(
        cmd,
        cwd=repo_root,
        env=env,
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        sys.stderr.write(f"ERROR: rustdoc JSON failed for crate '{pkg_name}':\n")
        if proc.stdout:
            sys.stderr.write(proc.stdout)
        if proc.stderr:
            sys.stderr.write(proc.stderr)
        raise SystemExit(proc.returncode)

    json_path = target_dir / "doc" / f"{lib_name}.json"
    if not json_path.is_file():
        raise RuntimeError(f"Expected rustdoc JSON not found: {json_path}")
    return json.loads(json_path.read_text(encoding="utf-8"))


def attr_matches_doc_hidden(attr: Any) -> bool:
    if isinstance(attr, str):
        norm = attr.replace(" ", "")
        return "doc(hidden)" in norm or norm == "doc_hidden"
    if isinstance(attr, dict):
        if "other" in attr and isinstance(attr["other"], str):
            return "doc(hidden)" in attr["other"].replace(" ", "")
        if "doc" in attr:
            val = attr["doc"]
            if val == "hidden":
                return True
            if isinstance(val, dict) and val.get("hidden") is True:
                return True
            if isinstance(val, list) and "hidden" in val:
                return True
        if "doc_hidden" in attr:
            return True
    return False


def attr_matches_non_exhaustive(attr: Any) -> bool:
    if isinstance(attr, str):
        norm = attr.replace(" ", "")
        return norm in ("non_exhaustive", "#[non_exhaustive]") or "non_exhaustive" in norm
    if isinstance(attr, dict):
        if "non_exhaustive" in attr:
            return True
        if "other" in attr and isinstance(attr["other"], str):
            return "non_exhaustive" in attr["other"].replace(" ", "")
    return False


def has_doc_hidden(item: dict[str, Any]) -> bool:
    return any(attr_matches_doc_hidden(a) for a in item.get("attrs", []))


def has_non_exhaustive(item: dict[str, Any]) -> bool:
    return any(attr_matches_non_exhaustive(a) for a in item.get("attrs", []))


def is_public_vis(item: dict[str, Any]) -> bool:
    vis = item.get("visibility")
    return vis == "public"


def inner_kind_and_data(item: dict[str, Any]) -> tuple[str, Any]:
    inner = item.get("inner", {})
    if not isinstance(inner, dict) or not inner:
        return ("unknown", None)
    kind = next(iter(inner.keys()))
    return (kind, inner[kind])


def fmt_abi(abi: Any) -> str:
    if abi is None or abi == "Rust":
        return ""
    if isinstance(abi, str):
        return f'extern "{abi}" '
    if isinstance(abi, dict) and abi:
        name = next(iter(abi.keys()))
        if name == "Rust":
            return ""
        detail = abi[name]
        if isinstance(detail, dict) and detail.get("unwind"):
            return f'extern "{name}-unwind" '
        return f'extern "{name}" '
    return ""


def fmt_generic_args(args: Any) -> str:
    if not args or not isinstance(args, dict):
        return ""
    if "angle_bracketed" in args:
        ab = args["angle_bracketed"]
        parts: list[str] = []
        for arg in ab.get("args", []):
            if isinstance(arg, dict):
                if "lifetime" in arg:
                    parts.append(str(arg["lifetime"]))
                elif "type" in arg:
                    parts.append(fmt_type(arg["type"]))
                elif "const" in arg:
                    c = arg["const"]
                    if isinstance(c, dict):
                        parts.append(str(c.get("expr") or c.get("value") or "_"))
                    else:
                        parts.append(str(c))
                elif "infer" in arg:
                    parts.append("_")
            elif arg == "infer":
                parts.append("_")
        constraints = ab.get("constraints", ab.get("bindings", []))
        for c in constraints:
            if not isinstance(c, dict):
                continue
            cname = str(c.get("name", ""))
            cargs = fmt_generic_args(c.get("args"))
            binding = c.get("binding", {})
            if isinstance(binding, dict):
                if "equality" in binding:
                    eq = binding["equality"]
                    if isinstance(eq, dict) and "type" in eq:
                        rhs = fmt_type(eq["type"])
                    elif isinstance(eq, dict) and "constant" in eq:
                        rhs = str(eq["constant"].get("expr", "_"))
                    else:
                        rhs = fmt_type(eq)
                    parts.append(f"{cname}{cargs} = {rhs}")
                elif "constraint" in binding:
                    bstr = " + ".join(fmt_generic_bound(b) for b in binding["constraint"])
                    parts.append(f"{cname}{cargs}: {bstr}")
        if parts:
            return "<" + ", ".join(parts) + ">"
        return ""
    if "parenthesized" in args:
        par = args["parenthesized"]
        ins = ", ".join(fmt_type(t) for t in par.get("inputs", []))
        out = par.get("output")
        if out is not None:
            return f"({ins}) -> {fmt_type(out)}"
        return f"({ins})"
    return ""


def fmt_path(path_obj: Any) -> str:
    if not isinstance(path_obj, dict):
        return str(path_obj)
    name = str(path_obj.get("path") or path_obj.get("name") or "")
    args = fmt_generic_args(path_obj.get("args"))
    return f"{name}{args}"


def fmt_generic_bound(bound: Any) -> str:
    if not isinstance(bound, dict):
        return str(bound)
    if "trait_bound" in bound:
        tb = bound["trait_bound"]
        prefix = ""
        mod = tb.get("modifier")
        if mod == "maybe":
            prefix = "?"
        elif mod == "maybe_const":
            prefix = "~const "
        hrtb = fmt_generic_param_defs(tb.get("generic_params", []))
        hrtb_str = f"for<{hrtb}> " if hrtb else ""
        return f"{hrtb_str}{prefix}{fmt_path(tb.get('trait', {}))}"
    if "outlives" in bound:
        return str(bound["outlives"])
    if "use" in bound:
        args = ", ".join(str(x) for x in bound["use"])
        return f"use<{args}>"
    return ""


def fmt_type(ty: Any) -> str:
    if ty is None:
        return "()"
    if isinstance(ty, str):
        return ty
    if not isinstance(ty, dict) or not ty:
        return "_"
    kind = next(iter(ty.keys()))
    val = ty[kind]

    if kind == "primitive":
        return str(val)
    if kind == "generic":
        return str(val)
    if kind == "infer":
        return "_"
    if kind == "resolved_path":
        return fmt_path(val)
    if kind == "borrowed_ref":
        lt = val.get("lifetime")
        mut = "mut " if val.get("is_mutable") else ""
        lt_str = f"{lt} " if lt else ""
        return f"&{lt_str}{mut}{fmt_type(val.get('type'))}"
    if kind == "raw_pointer":
        mut = "mut" if val.get("is_mutable") else "const"
        return f"*{mut} {fmt_type(val.get('type'))}"
    if kind == "slice":
        return f"[{fmt_type(val)}]"
    if kind == "array":
        return f"[{fmt_type(val.get('type'))}; {val.get('len', '_')}]"
    if kind == "tuple":
        if not val:
            return "()"
        elems = [fmt_type(t) for t in val]
        if len(elems) == 1:
            return f"({elems[0]},)"
        return "(" + ", ".join(elems) + ")"
    if kind == "impl_trait":
        bounds = [fmt_generic_bound(b) for b in val]
        return "impl " + " + ".join(b for b in bounds if b)
    if kind == "dyn_trait":
        parts: list[str] = []
        for tr in val.get("traits", []):
            hrtb = fmt_generic_param_defs(tr.get("generic_params", []))
            hrtb_str = f"for<{hrtb}> " if hrtb else ""
            parts.append(f"{hrtb_str}{fmt_path(tr.get('trait', {}))}")
        if val.get("lifetime"):
            parts.append(str(val["lifetime"]))
        return "dyn " + " + ".join(parts)
    if kind == "function_pointer":
        sig = val.get("sig") or val.get("decl") or {}
        header = val.get("header") or {}
        hrtb = fmt_generic_param_defs(val.get("generic_params", []))
        hrtb_str = f"for<{hrtb}> " if hrtb else ""
        unsafe_str = "unsafe " if header.get("is_unsafe") else ""
        abi_str = fmt_abi(header.get("abi"))
        inputs = []
        for item in sig.get("inputs", []):
            if isinstance(item, list) and len(item) == 2:
                inputs.append(fmt_type(item[1]))
            else:
                inputs.append(fmt_type(item))
        if sig.get("is_c_variadic"):
            inputs.append("...")
        out = sig.get("output")
        ret = f" -> {fmt_type(out)}" if out is not None else ""
        return f"{hrtb_str}{unsafe_str}{abi_str}fn({', '.join(inputs)}){ret}"
    if kind == "qualified_path":
        self_ty = fmt_type(val.get("self_type"))
        trait_obj = val.get("trait")
        name = str(val.get("name", ""))
        args = fmt_generic_args(val.get("args"))
        trait_str = fmt_path(trait_obj) if trait_obj else ""
        if trait_str:
            return f"<{self_ty} as {trait_str}>::{name}{args}"
        return f"{self_ty}::{name}{args}"
    if kind == "pat":
        return f"{fmt_type(val.get('type'))} is {val.get('__pat_unstable_do_not_use', '_')}"
    return "_"


def fmt_generic_param_defs(params: list[dict[str, Any]]) -> str:
    parts: list[str] = []
    for p in params:
        if not isinstance(p, dict):
            continue
        pname = str(p.get("name", ""))
        pkind = p.get("kind", {})
        if not isinstance(pkind, dict) or not pkind:
            continue
        k = next(iter(pkind.keys()))
        v = pkind[k]
        if k == "lifetime":
            outlives = v.get("outlives", []) if isinstance(v, dict) else []
            if outlives:
                parts.append(f"{pname}: {' + '.join(str(x) for x in outlives)}")
            else:
                parts.append(pname)
        elif k == "type":
            if isinstance(v, dict) and v.get("is_synthetic"):
                continue
            bounds = [fmt_generic_bound(b) for b in (v.get("bounds", []) if isinstance(v, dict) else [])]
            bounds = [b for b in bounds if b]
            s = pname
            if bounds:
                s += f": {' + '.join(bounds)}"
            if isinstance(v, dict) and v.get("default") is not None:
                s += f" = {fmt_type(v['default'])}"
            parts.append(s)
        elif k == "const":
            cty = fmt_type(v.get("type")) if isinstance(v, dict) else "_"
            s = f"const {pname}: {cty}"
            if isinstance(v, dict) and v.get("default") is not None:
                s += f" = {v['default']}"
            parts.append(s)
    return ", ".join(parts)


def fmt_generics(generics: dict[str, Any] | None) -> tuple[str, str]:
    if not isinstance(generics, dict):
        return ("", "")
    params_str = fmt_generic_param_defs(generics.get("params", []))
    gen_decl = f"<{params_str}>" if params_str else ""

    where_parts: list[str] = []
    for wp in generics.get("where_predicates", []):
        if not isinstance(wp, dict) or not wp:
            continue
        wk = next(iter(wp.keys()))
        wv = wp[wk]
        if wk == "bound_predicate":
            hrtb = fmt_generic_param_defs(wv.get("generic_params", []))
            hrtb_str = f"for<{hrtb}> " if hrtb else ""
            lhs = fmt_type(wv.get("type"))
            bounds = [fmt_generic_bound(b) for b in wv.get("bounds", [])]
            bounds = [b for b in bounds if b]
            if bounds:
                where_parts.append(f"{hrtb_str}{lhs}: {' + '.join(bounds)}")
        elif wk == "region_predicate":
            lhs = str(wv.get("lifetime", ""))
            bounds = [fmt_generic_bound(b) for b in wv.get("bounds", [])]
            bounds = [b for b in bounds if b]
            if bounds:
                where_parts.append(f"{lhs}: {' + '.join(bounds)}")
        elif wk == "eq_predicate":
            lhs = fmt_type(wv.get("lhs"))
            rhs_obj = wv.get("rhs", {})
            if isinstance(rhs_obj, dict) and "type" in rhs_obj:
                rhs = fmt_type(rhs_obj["type"])
            elif isinstance(rhs_obj, dict) and "constant" in rhs_obj:
                rhs = str(rhs_obj["constant"].get("expr", "_"))
            else:
                rhs = fmt_type(rhs_obj)
            where_parts.append(f"{lhs} == {rhs}")

    where_clause = f" where {', '.join(where_parts)}" if where_parts else ""
    return (gen_decl, where_clause)


def fmt_fn_param(pname: str, pty: Any, is_first: bool) -> str:
    if is_first and pname == "self":
        if isinstance(pty, dict):
            if pty.get("generic") == "Self":
                return "self"
            if "borrowed_ref" in pty:
                br = pty["borrowed_ref"]
                if isinstance(br, dict) and isinstance(br.get("type"), dict) and br["type"].get("generic") == "Self":
                    lt = br.get("lifetime")
                    mut = "mut " if br.get("is_mutable") else ""
                    lt_str = f"{lt} " if lt else ""
                    return f"&{lt_str}{mut}self"
        return f"self: {fmt_type(pty)}"
    tstr = fmt_type(pty)
    if pname:
        return f"{pname}: {tstr}"
    return tstr


def fmt_fn_signature(path: str, fn_inner: dict[str, Any]) -> str:
    header = fn_inner.get("header") or {}
    qualifiers: list[str] = []
    if header.get("is_const"):
        qualifiers.append("const")
    if header.get("is_async"):
        qualifiers.append("async")
    if header.get("is_unsafe"):
        qualifiers.append("unsafe")
    abi = fmt_abi(header.get("abi")).strip()
    if abi:
        qualifiers.append(abi)
    qprefix = (" ".join(qualifiers) + " ") if qualifiers else ""

    gen_decl, where_clause = fmt_generics(fn_inner.get("generics"))
    sig = fn_inner.get("sig") or fn_inner.get("decl") or {}
    inputs: list[str] = []
    for idx, pair in enumerate(sig.get("inputs", [])):
        if isinstance(pair, list) and len(pair) == 2:
            inputs.append(fmt_fn_param(str(pair[0]), pair[1], idx == 0))
        else:
            inputs.append(fmt_type(pair))
    if sig.get("is_c_variadic"):
        inputs.append("...")
    out = sig.get("output")
    ret = f" -> {fmt_type(out)}" if out is not None else ""
    return f"pub {qprefix}fn {path}{gen_decl}({', '.join(inputs)}){ret}{where_clause}"


def fmt_field_type(index: dict[str, Any], field_id: Any) -> tuple[str | None, str]:
    if field_id is None:
        return (None, "_")
    fitem = index.get(str(field_id))
    if not fitem or has_doc_hidden(fitem):
        return (None, "_")
    fk, fdata = inner_kind_and_data(fitem)
    if fk != "struct_field":
        return (None, "_")
    return (fitem.get("name"), fmt_type(fdata))


def extract_crate_api(doc: dict[str, Any]) -> tuple[list[str], int]:
    index: dict[str, Any] = doc.get("index", {})
    root_id = str(doc["root"])
    root_item = index[root_id]
    crate_name = str(root_item["name"])

    # Pass 1: collect all local item IDs reachable through public module declarations.
    pub_mod_item_ids: set[str] = set()
    visited_mods_pass1: set[str] = set()

    def scan_pub_mods(mod_id: str) -> None:
        if mod_id in visited_mods_pass1:
            return
        visited_mods_pass1.add(mod_id)
        mod_item = index.get(mod_id)
        if not mod_item or has_doc_hidden(mod_item):
            return
        mk, mdata = inner_kind_and_data(mod_item)
        if mk != "module" or mdata.get("is_stripped"):
            return
        for raw_cid in mdata.get("items", []):
            cid = str(raw_cid)
            child = index.get(cid)
            if not child or has_doc_hidden(child) or not is_public_vis(child):
                continue
            ck, _ = inner_kind_and_data(child)
            if ck in ("use", "import"):
                continue
            pub_mod_item_ids.add(cid)
            if ck == "module":
                scan_pub_mods(cid)

    scan_pub_mods(root_id)

    lines: list[str] = []
    emitted_items: set[str] = set()
    visited_mods: set[str] = set()
    root_export_count = 0

    def emit_inherent_impls(type_path: str, impl_ids: list[Any]) -> None:
        for raw_iid in impl_ids:
            impl_item = index.get(str(raw_iid))
            if not impl_item or has_doc_hidden(impl_item):
                continue
            ik, idata = inner_kind_and_data(impl_item)
            if ik != "impl" or not isinstance(idata, dict):
                continue
            # Inherent impls only: skip trait impls, synthetic impls, and blanket impls.
            if idata.get("trait") is not None:
                continue
            if idata.get("is_synthetic") or idata.get("blanket_impl") is not None:
                continue
            for raw_mid in idata.get("items", []):
                mitem = index.get(str(raw_mid))
                if not mitem or has_doc_hidden(mitem) or not is_public_vis(mitem):
                    continue
                mk, mdata = inner_kind_and_data(mitem)
                mname = str(mitem.get("name", ""))
                if mk == "function":
                    lines.append(fmt_fn_signature(f"{type_path}::{mname}", mdata))
                elif mk == "assoc_const":
                    lines.append(f"pub const {type_path}::{mname}: {fmt_type(mdata.get('type'))}")
                elif mk == "assoc_type":
                    tval = mdata.get("type")
                    rhs = f" = {fmt_type(tval)}" if tval is not None else ""
                    lines.append(f"pub type {type_path}::{mname}{rhs}")

    def emit_item(item_id: str, path: str, item: dict[str, Any]) -> None:
        if item_id in emitted_items:
            return
        emitted_items.add(item_id)

        kind, data = inner_kind_and_data(item)
        non_ex = " #[non_exhaustive]" if has_non_exhaustive(item) else ""

        if kind == "struct":
            gen_decl, where_clause = fmt_generics(data.get("generics"))
            skind = data.get("kind")
            if skind == "unit":
                lines.append(f"pub struct {path}{gen_decl}{where_clause}{non_ex}")
            elif isinstance(skind, dict) and "tuple" in skind:
                tfields: list[str] = []
                for fid in skind["tuple"]:
                    if fid is None:
                        tfields.append("_")
                    else:
                        fitem = index.get(str(fid))
                        if fitem and is_public_vis(fitem) and not has_doc_hidden(fitem):
                            _, fty = fmt_field_type(index, fid)
                            tfields.append(f"pub {fty}")
                        else:
                            tfields.append("_")
                lines.append(
                    f"pub struct {path}{gen_decl}({', '.join(tfields)}){where_clause}{non_ex}"
                )
            elif isinstance(skind, dict) and "plain" in skind:
                lines.append(f"pub struct {path}{gen_decl}{where_clause}{non_ex}")
                plain = skind["plain"]
                for fid in plain.get("fields", []):
                    fitem = index.get(str(fid))
                    if not fitem or not is_public_vis(fitem) or has_doc_hidden(fitem):
                        continue
                    fname, fty = fmt_field_type(index, fid)
                    if fname:
                        lines.append(f"pub field {path}::{fname}: {fty}")
                if plain.get("has_stripped_fields"):
                    lines.append(f"pub field {path}::.. (private fields)")
            else:
                lines.append(f"pub struct {path}{gen_decl}{where_clause}{non_ex}")
            emit_inherent_impls(path, data.get("impls", []))

        elif kind == "enum":
            gen_decl, where_clause = fmt_generics(data.get("generics"))
            lines.append(f"pub enum {path}{gen_decl}{where_clause}{non_ex}")
            for vid in data.get("variants", []):
                vitem = index.get(str(vid))
                if not vitem or has_doc_hidden(vitem):
                    continue
                vk, vdata = inner_kind_and_data(vitem)
                if vk != "variant":
                    continue
                vname = str(vitem.get("name", ""))
                v_non_ex = " #[non_exhaustive]" if has_non_exhaustive(vitem) else ""
                vkind = vdata.get("kind")
                if vkind == "plain":
                    lines.append(f"pub variant {path}::{vname}{v_non_ex}")
                elif isinstance(vkind, dict) and "tuple" in vkind:
                    vfields = [fmt_field_type(index, fid)[1] for fid in vkind["tuple"]]
                    lines.append(
                        f"pub variant {path}::{vname}({', '.join(vfields)}){v_non_ex}"
                    )
                elif isinstance(vkind, dict) and "struct" in vkind:
                    sfields: list[str] = []
                    for fid in vkind["struct"].get("fields", []):
                        fname, fty = fmt_field_type(index, fid)
                        if fname:
                            sfields.append(f"{fname}: {fty}")
                    if vkind["struct"].get("has_stripped_fields"):
                        sfields.append("..")
                    lines.append(
                        f"pub variant {path}::{vname} {{ {', '.join(sfields)} }}{v_non_ex}"
                    )
                else:
                    lines.append(f"pub variant {path}::{vname}{v_non_ex}")
            if data.get("has_stripped_variants"):
                lines.append(f"pub variant {path}::.. (private variants)")
            emit_inherent_impls(path, data.get("impls", []))

        elif kind == "union":
            gen_decl, where_clause = fmt_generics(data.get("generics"))
            lines.append(f"pub union {path}{gen_decl}{where_clause}{non_ex}")
            for fid in data.get("fields", []):
                fitem = index.get(str(fid))
                if not fitem or not is_public_vis(fitem) or has_doc_hidden(fitem):
                    continue
                fname, fty = fmt_field_type(index, fid)
                if fname:
                    lines.append(f"pub field {path}::{fname}: {fty}")
            if data.get("has_stripped_fields"):
                lines.append(f"pub field {path}::.. (private fields)")
            emit_inherent_impls(path, data.get("impls", []))

        elif kind == "trait":
            gen_decl, where_clause = fmt_generics(data.get("generics"))
            prefix = ""
            if data.get("is_unsafe"):
                prefix += "unsafe "
            if data.get("is_auto"):
                prefix += "auto "
            bounds = [fmt_generic_bound(b) for b in data.get("bounds", [])]
            bounds = [b for b in bounds if b]
            bstr = f": {' + '.join(bounds)}" if bounds else ""
            lines.append(f"pub {prefix}trait {path}{gen_decl}{bstr}{where_clause}")
            for tid in data.get("items", []):
                titem = index.get(str(tid))
                if not titem or has_doc_hidden(titem):
                    continue
                tk, tdata = inner_kind_and_data(titem)
                tname = str(titem.get("name", ""))
                if tk == "function":
                    lines.append(fmt_fn_signature(f"{path}::{tname}", tdata))
                elif tk == "assoc_type":
                    tgen, twhere = fmt_generics(tdata.get("generics"))
                    tbounds = [fmt_generic_bound(b) for b in tdata.get("bounds", [])]
                    tbounds = [b for b in tbounds if b]
                    tb = f": {' + '.join(tbounds)}" if tbounds else ""
                    tdefault = f" = {fmt_type(tdata['type'])}" if tdata.get("type") is not None else ""
                    lines.append(f"pub type {path}::{tname}{tgen}{tb}{tdefault}{twhere}")
                elif tk == "assoc_const":
                    lines.append(f"pub const {path}::{tname}: {fmt_type(tdata.get('type'))}")

        elif kind == "function":
            lines.append(fmt_fn_signature(path, data))

        elif kind == "type_alias":
            gen_decl, where_clause = fmt_generics(data.get("generics"))
            lines.append(
                f"pub type {path}{gen_decl}{where_clause} = {fmt_type(data.get('type'))}"
            )

        elif kind == "constant":
            lines.append(f"pub const {path}: {fmt_type(data.get('type'))}")

        elif kind == "static":
            mut = "mut " if data.get("is_mutable") else ""
            lines.append(f"pub static {mut}{path}: {fmt_type(data.get('type'))}")

        elif kind == "macro":
            lines.append(f"pub macro {path}!")

        elif kind == "proc_macro":
            pm_kind = data.get("kind", "bang")
            lines.append(f"pub proc_macro({pm_kind}) {path}")

    def walk_module_bfs() -> None:
        nonlocal root_export_count
        queue: list[tuple[str, str, bool]] = [(root_id, crate_name, True)]
        while queue:
            mod_id, mod_path, is_root = queue.pop(0)
            if mod_id in visited_mods:
                continue
            visited_mods.add(mod_id)
            mod_item = index.get(mod_id)
            if not mod_item or has_doc_hidden(mod_item):
                continue
            mk, mdata = inner_kind_and_data(mod_item)
            if mk != "module" or mdata.get("is_stripped"):
                continue

            direct_items: list[tuple[str, str, dict[str, Any]]] = []
            use_items: list[tuple[str, str, dict[str, Any]]] = []
            sub_mods: list[tuple[str, str, dict[str, Any]]] = []

            for raw_cid in mdata.get("items", []):
                cid = str(raw_cid)
                child = index.get(cid)
                if not child or has_doc_hidden(child) or not is_public_vis(child):
                    continue
                if is_root:
                    root_export_count += 1

                ck, cdata = inner_kind_and_data(child)
                if ck == "module":
                    if not cdata.get("is_stripped"):
                        sub_mods.append((str(child.get("name", "")), cid, child))
                elif ck in ("use", "import"):
                    uname = str(cdata.get("name", ""))
                    source = str(cdata.get("source", ""))
                    use_items.append((f"{uname}\0{source}", cid, child))
                else:
                    direct_items.append((str(child.get("name", "")), cid, child))

            for cname, cid, child in sorted(
                direct_items, key=lambda x: (x[0], inner_kind_and_data(x[2])[0])
            ):
                emit_item(cid, f"{mod_path}::{cname}", child)

            for _, cid, child in sorted(use_items, key=lambda x: x[0]):
                _, cdata = inner_kind_and_data(child)
                source = str(cdata.get("source", ""))
                uname = str(cdata.get("name", ""))
                is_glob = bool(cdata.get("is_glob", False))
                if is_glob:
                    lines.append(f"pub use {mod_path}::* = {source}::*")
                elif uname and source != uname:
                    lines.append(f"pub use {mod_path}::{uname} = {source}")
                else:
                    lines.append(f"pub use {mod_path}::{uname or source}")

                target_id = cdata.get("id")
                if target_id is not None:
                    tid = str(target_id)
                    target = index.get(tid)
                    if (
                        target is not None
                        and target.get("crate_id") == 0
                        and not has_doc_hidden(target)
                        and tid not in pub_mod_item_ids
                    ):
                        tk, _ = inner_kind_and_data(target)
                        export_name = uname or str(target.get("name", ""))
                        if tk == "module":
                            queue.append((tid, f"{mod_path}::{export_name}", False))
                        else:
                            emit_item(tid, f"{mod_path}::{export_name}", target)

            for cname, cid, _ in sorted(sub_mods, key=lambda x: x[0]):
                cpath = f"{mod_path}::{cname}"
                lines.append(f"pub mod {cpath}")
                queue.append((cid, cpath, False))

    walk_module_bfs()
    unique_sorted = sorted(set(lines))
    return (unique_sorted, root_export_count)


def build_snapshot(repo_root: pathlib.Path) -> str:
    meta = run_cargo_metadata(repo_root)
    target_dir = pathlib.Path(
        os.environ.get("CARGO_TARGET_DIR") or meta["target_directory"]
    )
    workspace_version, publishable, non_publishable = discover_crates(meta)

    sections: list[tuple[str, list[str]]] = []
    facade_root_exports = 0
    total_public_items = 0

    for pkg_name, lib_name in publishable:
        doc = generate_rustdoc_json(repo_root, target_dir, pkg_name, lib_name)
        crate_lines, root_exports = extract_crate_api(doc)
        if pkg_name == FACADE_CRATE:
            facade_root_exports = root_exports
        total_public_items += len(crate_lines)
        sections.append((pkg_name, crate_lines))

    out_lines: list[str] = [
        "# pgx2 Public API Snapshot",
        "# schema_version: 1",
        f"# workspace_version: {workspace_version}",
        f"# publishable_crates: {len(publishable)}",
        f"# non_publishable_crates: {len(non_publishable)} ({', '.join(non_publishable)})",
        f"# facade_root_exports: {facade_root_exports}",
        f"# total_public_items: {total_public_items}",
        "",
    ]

    for pkg_name, crate_lines in sections:
        out_lines.append(f"## crate: {pkg_name} ({len(crate_lines)} items)")
        out_lines.extend(crate_lines)
        out_lines.append("")

    return "\n".join(out_lines)


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Generate or verify the deterministic pgx2 public API snapshot."
    )
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument(
        "--check",
        action="store_true",
        help="Verify committed snapshot matches current public API (default).",
    )
    mode.add_argument(
        "--update",
        action="store_true",
        help="Regenerate and overwrite the snapshot file.",
    )
    parser.add_argument(
        "--output",
        type=pathlib.Path,
        default=None,
        help=f"Snapshot path (default: {DEFAULT_SNAPSHOT_REL}).",
    )
    args = parser.parse_args()

    repo_root = pathlib.Path(__file__).resolve().parent.parent
    snapshot_path = (
        args.output
        if args.output is not None
        else repo_root / DEFAULT_SNAPSHOT_REL
    )

    generated = build_snapshot(repo_root)

    if args.update:
        snapshot_path.parent.mkdir(parents=True, exist_ok=True)
        snapshot_path.write_text(generated, encoding="utf-8", newline="\n")
        header_lines = [line for line in generated.splitlines() if line.startswith("# ")]
        print(f"Updated {snapshot_path.relative_to(repo_root)}")
        for line in header_lines:
            print(f"  {line}")
        return 0

    if not snapshot_path.is_file():
        sys.stderr.write(
            f"ERROR: Public API snapshot missing: {snapshot_path}\n"
            "Run: python3 scripts/public_api_snapshot.py --update\n"
        )
        return 1

    committed = snapshot_path.read_text(encoding="utf-8")
    if committed == generated:
        header_lines = [line for line in generated.splitlines() if line.startswith("# ")]
        print(f"OK: Public API snapshot matches ({snapshot_path.relative_to(repo_root)})")
        for line in header_lines:
            print(f"  {line}")
        return 0

    diff_lines = list(
        difflib.unified_diff(
            committed.splitlines(keepends=True),
            generated.splitlines(keepends=True),
            fromfile=f"a/{DEFAULT_SNAPSHOT_REL.as_posix()}",
            tofile=f"b/{DEFAULT_SNAPSHOT_REL.as_posix()}",
            n=2,
        )
    )
    max_lines = 120
    sys.stderr.write("ERROR: Public API snapshot drift detected!\n")
    sys.stderr.writelines(diff_lines[:max_lines])
    if len(diff_lines) > max_lines:
        sys.stderr.write(
            f"... ({len(diff_lines) - max_lines} additional diff lines omitted)\n"
        )
    sys.stderr.write(
        "\nIf this public API change is intentional (and SemVer-compliant), run:\n"
        "  python3 scripts/public_api_snapshot.py --update\n"
    )
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
