#!/usr/bin/env python3
"""Check THIRD_PARTY_NOTICES.md against locked Cargo metadata."""

import json
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
ROW = re.compile(r"^\| ([^|]+) \| ([^|]+) \| ([^|]+) \| ([^|]+) \|$")
LEGACY = {"MIT/Apache-2.0": "MIT OR Apache-2.0"}


def main():
    metadata = json.loads(
        subprocess.run(
            ["cargo", "metadata", "--locked", "--format-version", "1"],
            cwd=ROOT, check=True, text=True, capture_output=True,
        ).stdout
    )
    workspace = set(metadata["workspace_members"])
    direct = set()
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    for member in workspace:
        direct.update(
            dep["pkg"] for dep in nodes[member]["deps"] if dep["pkg"] not in workspace
        )

    expected = {}
    for package in metadata["packages"]:
        relation = (
            "workspace" if package["id"] in workspace
            else "direct" if package["id"] in direct
            else "transitive"
        )
        license_expression = LEGACY.get(package.get("license"), package.get("license") or "UNDECLARED")
        expected[(package["name"], package["version"])] = (
            license_expression, relation
        )

    actual = {}
    for line in (ROOT / "THIRD_PARTY_NOTICES.md").read_text(encoding="utf-8").splitlines():
        match = ROW.match(line)
        if not match or match[1].strip() == "Package":
            continue
        key = (match[1].strip(), match[2].strip())
        if key in actual:
            raise SystemExit(f"Duplicate inventory row: {key[0]}@{key[1]}")
        actual[key] = (match[3].strip(), match[4].strip())

    missing = sorted(set(expected) - set(actual))
    extra = sorted(set(actual) - set(expected))
    mismatched = sorted(
        (key, expected[key], actual[key])
        for key in set(expected) & set(actual)
        if expected[key] != actual[key]
    )
    if missing or extra or mismatched:
        for name, version in missing:
            print(f"MISSING {name}@{version}")
        for name, version in extra:
            print(f"EXTRA {name}@{version}")
        for (name, version), want, got in mismatched:
            print(f"MISMATCH {name}@{version}: expected {want}, found {got}")
        raise SystemExit(1)
    print(
        f"Inventory verified: {len(expected)} packages, "
        f"{len(workspace)} workspace crates, {len(direct)} direct external dependencies"
    )


if __name__ == "__main__":
    main()
