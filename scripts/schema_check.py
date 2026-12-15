#!/usr/bin/env python3
"""Validate Teburu JSON Schemas and generate/check TypeScript declarations.

Subcommands:
  check       Validate schema files, checked-in examples, and TS codegen sync.
  write-ts    Regenerate packages/teburu-wasm/schema.generated.d.ts.

Standard library only; no network access.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parent.parent
SCHEMA_DIR = ROOT / "docs/schema"
TS_OUTPUT = ROOT / "packages/teburu-wasm/schema.generated.d.ts"
SCHEMA_FILES = [
    "binding-manifest.schema.json",
    "input-request.schema.json",
    "bundle-export-import.schema.json",
]
EXAMPLES = [
    ("binding-manifest.schema.json", ROOT / "crates/teburu-wasm/tests/fixtures/quote-manifest.json"),
    ("input-request.schema.json", ROOT / "docs/schema/examples/input-request.json"),
    ("bundle-export-import.schema.json", ROOT / "fuzz/seeds/bundle_json/quote.bundle.json"),
]


def load_json(path: Path) -> Any:
    return json.loads(path.read_text(encoding="utf-8"))


def resolve_ref(ref: str, base_file: Path) -> tuple[Any, Path]:
    file_part, _, fragment = ref.partition("#")
    target_file = base_file if not file_part else (base_file.parent / file_part).resolve()
    document = load_json(target_file)
    node = document
    if fragment:
        for raw in fragment.lstrip("/").split("/"):
            part = raw.replace("~1", "/").replace("~0", "~")
            node = node[part]
    return node, target_file


def type_matches(instance: Any, expected: str) -> bool:
    if expected == "null":
        return instance is None
    if expected == "boolean":
        return isinstance(instance, bool)
    if expected == "integer":
        return isinstance(instance, int) and not isinstance(instance, bool)
    if expected == "number":
        return isinstance(instance, (int, float)) and not isinstance(instance, bool)
    if expected == "string":
        return isinstance(instance, str)
    if expected == "array":
        return isinstance(instance, list)
    if expected == "object":
        return isinstance(instance, dict)
    return False


def validate(instance: Any, schema: Any, base_file: Path, path: str = "$") -> list[str]:
    errors: list[str] = []
    if "$ref" in schema:
        target, target_file = resolve_ref(schema["$ref"], base_file)
        return validate(instance, target, target_file, path)
    if "oneOf" in schema:
        matches = 0
        for branch in schema["oneOf"]:
            if not validate(instance, branch, base_file, path):
                matches += 1
        if matches != 1:
            errors.append(f"{path}: expected exactly one oneOf branch to match, got {matches}")
        return errors
    expected_type = schema.get("type")
    if expected_type is not None:
        types = expected_type if isinstance(expected_type, list) else [expected_type]
        if not any(type_matches(instance, item) for item in types):
            return [f"{path}: expected type {expected_type}, got {type(instance).__name__}"]
    if "const" in schema and instance != schema["const"]:
        errors.append(f"{path}: expected const {schema['const']!r}, got {instance!r}")
    if "enum" in schema and instance not in schema["enum"]:
        errors.append(f"{path}: expected one of {schema['enum']!r}, got {instance!r}")
    if isinstance(instance, dict):
        for key in schema.get("required", []):
            if key not in instance:
                errors.append(f"{path}: missing required property {key!r}")
        properties = schema.get("properties", {})
        additional = schema.get("additionalProperties", True)
        for key, value in instance.items():
            child = f"{path}.{key}"
            if key in properties:
                errors.extend(validate(value, properties[key], base_file, child))
            elif additional is False:
                errors.append(f"{child}: additional property is not allowed")
            elif isinstance(additional, dict):
                errors.extend(validate(value, additional, base_file, child))
    if isinstance(instance, list) and "items" in schema:
        for index, value in enumerate(instance):
            errors.extend(validate(value, schema["items"], base_file, f"{path}[{index}]"))
    if isinstance(instance, (int, float)) and not isinstance(instance, bool):
        if "minimum" in schema and instance < schema["minimum"]:
            errors.append(f"{path}: value below minimum {schema['minimum']}")
        if "maximum" in schema and instance > schema["maximum"]:
            errors.append(f"{path}: value above maximum {schema['maximum']}")
    if isinstance(instance, str) and "pattern" in schema:
        if re.search(schema["pattern"], instance) is None:
            errors.append(f"{path}: does not match pattern {schema['pattern']!r}")
    return errors


def check_refs(schema: Any, base_file: Path, path: str = "$") -> list[str]:
    errors: list[str] = []
    if isinstance(schema, dict):
        if "$ref" in schema:
            try:
                resolve_ref(schema["$ref"], base_file)
            except (KeyError, OSError, json.JSONDecodeError) as error:
                errors.append(f"{base_file.name} {path}: unresolved $ref {schema['$ref']!r}: {error}")
        for key, value in schema.items():
            if key != "$ref":
                errors.extend(check_refs(value, base_file, f"{path}.{key}"))
    elif isinstance(schema, list):
        for index, value in enumerate(schema):
            errors.extend(check_refs(value, base_file, f"{path}[{index}]"))
    return errors


def literal_type(value: Any) -> str:
    if isinstance(value, str):
        return "'" + value.replace("\\", "\\\\").replace("'", "\\'") + "'"
    if isinstance(value, bool):
        return "true" if value else "false"
    if value is None:
        return "null"
    return str(value)


def ref_type(ref: str, base_file: Path) -> str:
    file_part, _, fragment = ref.partition("#")
    if fragment.startswith("/$defs/"):
        return fragment.rsplit("/", 1)[1]
    target_file = base_file if not file_part else (base_file.parent / file_part).resolve()
    target = load_json(target_file)
    return target.get("title") or target_file.name


def ts_type(schema: Any, base_file: Path) -> str:
    if "$ref" in schema:
        return ref_type(schema["$ref"], base_file)
    if "oneOf" in schema:
        return " | ".join(ts_type(branch, base_file) for branch in schema["oneOf"])
    if "const" in schema:
        return literal_type(schema["const"])
    if "enum" in schema:
        return " | ".join(literal_type(item) for item in schema["enum"])
    expected = schema.get("type")
    if isinstance(expected, list):
        return " | ".join(ts_type({**schema, "type": item}, base_file) for item in expected)
    if expected == "string":
        return "string"
    if expected in ("number", "integer"):
        return "number"
    if expected == "boolean":
        return "boolean"
    if expected == "null":
        return "null"
    if expected == "array":
        return f"({ts_type(schema['items'], base_file)})[]"
    if expected == "object":
        properties = schema.get("properties")
        if not properties:
            additional = schema.get("additionalProperties", True)
            if isinstance(additional, dict):
                return f"Record<string, {ts_type(additional, base_file)}>"
            return "Record<string, unknown>"
        lines = ["{"]
        required = set(schema.get("required", []))
        for name, child in properties.items():
            marker = "" if name in required else "?"
            lines.append(f"  {name}{marker}: {ts_type(child, base_file)};")
        lines.append("}")
        return "\n".join(lines)
    return "unknown"


def interface_members(schema: Any, base_file: Path) -> list[str]:
    properties = schema.get("properties", {})
    required = set(schema.get("required", []))
    lines = []
    for name, child in properties.items():
        marker = "" if name in required else "?"
        lines.append(f"  {name}{marker}: {ts_type(child, base_file)};")
    additional = schema.get("additionalProperties", True)
    if additional is True and properties:
        lines.append("  [key: string]: unknown;")
    elif isinstance(additional, dict):
        lines.append(f"  [key: string]: {ts_type(additional, base_file)};")
    return lines


def render_ts() -> str:
    defs: dict[str, tuple[Any, Path]] = {}
    roots: list[tuple[str, Any, Path]] = []
    for name in SCHEMA_FILES:
        path = SCHEMA_DIR / name
        schema = load_json(path)
        title = schema.get("title")
        if title and "$ref" not in schema:
            roots.append((title, schema, path))
        for def_name, def_schema in schema.get("$defs", {}).items():
            if def_name in defs:
                raise SystemExit(f"schema_check: duplicate $defs name {def_name}")
            defs[def_name] = (def_schema, path)
    lines = [
        "// Generated by scripts/schema_check.py from docs/schema/*.schema.json.",
        "// Do not edit by hand; run `python3 scripts/schema_check.py write-ts`.",
        "",
    ]
    entries = roots + [(name, schema, path) for name, (schema, path) in defs.items()]
    for name, schema, path in entries:
        if schema.get("type") == "object" and "properties" in schema and "oneOf" not in schema:
            lines.append(f"export interface {name} {{")
            lines.extend(interface_members(schema, path))
            lines.append("}")
        else:
            rendered = ts_type(schema, path)
            if "\n" in rendered:
                lines.append(f"export type {name} = {rendered};")
            else:
                lines.append(f"export type {name} = {rendered};")
        lines.append("")
    return "\n".join(lines).rstrip() + "\n"


def check() -> int:
    errors: list[str] = []
    schemas: dict[str, Any] = {}
    for name in SCHEMA_FILES:
        path = SCHEMA_DIR / name
        try:
            schema = load_json(path)
        except (OSError, json.JSONDecodeError) as error:
            errors.append(f"{path.relative_to(ROOT)}: cannot parse: {error}")
            continue
        if schema.get("$schema") != "https://json-schema.org/draft/2020-12/schema":
            errors.append(f"{name}: $schema must be draft 2020-12")
        if not isinstance(schema.get("$id"), str) or not schema["$id"].startswith("https://"):
            errors.append(f"{name}: $id must be an https URL")
        if not isinstance(schema.get("title"), str):
            errors.append(f"{name}: title is required")
        errors.extend(check_refs(schema, path))
        schemas[name] = schema
    for schema_name, example_path in EXAMPLES:
        if schema_name not in schemas:
            continue
        try:
            example = load_json(example_path)
        except (OSError, json.JSONDecodeError) as error:
            errors.append(f"{example_path.relative_to(ROOT)}: cannot parse: {error}")
            continue
        for error in validate(example, schemas[schema_name], SCHEMA_DIR / schema_name):
            errors.append(f"{example_path.relative_to(ROOT)}: {error}")
    try:
        expected_ts = render_ts()
    except (OSError, json.JSONDecodeError, KeyError) as error:
        errors.append(f"TypeScript codegen failed: {error}")
    else:
        if not TS_OUTPUT.is_file():
            errors.append(f"{TS_OUTPUT.relative_to(ROOT)} is missing; run write-ts")
        elif TS_OUTPUT.read_text(encoding="utf-8") != expected_ts:
            errors.append(
                f"{TS_OUTPUT.relative_to(ROOT)} is stale; run `python3 scripts/schema_check.py write-ts`"
            )
    if errors:
        for error in errors:
            print(f"schema_check: error: {error}", file=sys.stderr)
        return 1
    print("schema_check: OK (3 JSON Schemas, 3 examples, TypeScript codegen in sync)")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("command", choices=["check", "write-ts"], nargs="?", default="check")
    args = parser.parse_args()
    if args.command == "write-ts":
        TS_OUTPUT.write_text(render_ts(), encoding="utf-8")
        print(f"wrote {TS_OUTPUT.relative_to(ROOT)}")
        return 0
    return check()


if __name__ == "__main__":
    raise SystemExit(main())
