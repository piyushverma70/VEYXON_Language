#!/usr/bin/env python3
"""Collect and validate exact-version license material for a target runtime graph."""

import argparse
import json
import re
import shutil
import subprocess
import sys
from pathlib import Path

LICENSE_NAME = re.compile(r"^(license|licence|copying|notice)([-_.].*)?$", re.I)
ATTRIBUTION_NAME = re.compile(r"^(copyright|authors?|credits?)([-_.].*)?$", re.I)
PACKAGE_LINE = re.compile(r"^([^\s]+) v([^\s]+)")


def run(*args):
    return subprocess.run(args, check=True, text=True, capture_output=True).stdout


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--target", required=True, help="Rust target triple")
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--runtime-package", default="veyxon-rt-native")
    args = parser.parse_args()

    if args.output.exists() and any(args.output.iterdir()):
        raise SystemExit(f"Output directory must be empty: {args.output}")
    run(sys.executable, "scripts/verify-third-party-notices.py")
    metadata = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1"))
    tree = run(
        "cargo", "tree", "--locked", "-p", args.runtime_package, "--target", args.target,
        "--edges", "normal", "--prefix", "none", "--format", "{p}",
    )
    versions = {}
    for line in tree.splitlines():
        match = PACKAGE_LINE.match(line)
        if match:
            versions[(match.group(1), match.group(2))] = True

    workspace_ids = set(metadata["workspace_members"])
    packages = {
        (package["name"], package["version"]): package
        for package in metadata["packages"]
        if package["id"] not in workspace_ids
        and (package["name"], package["version"]) in versions
    }
    output = args.output
    output.mkdir(parents=True, exist_ok=True)
    rows = []
    missing = []
    for (name, version), package in sorted(packages.items()):
        source_dir = Path(package["manifest_path"]).parent
        candidates = {
            path.resolve()
            for path in source_dir.rglob("*")
            if path.is_file()
            and not any(part in {".git", "target"} for part in path.relative_to(source_dir).parts)
            and (LICENSE_NAME.match(path.name) or ATTRIBUTION_NAME.match(path.name))
        }
        license_file = None
        if package.get("license_file"):
            declared_license = Path(package["license_file"])
            license_file = (
                declared_license.resolve()
                if declared_license.is_absolute()
                else (source_dir / declared_license).resolve()
            )
            if not license_file.is_file():
                missing.append(
                    f"{name}@{version} (declared license-file missing: {package['license_file']})"
                )
                continue
        if license_file:
            candidates.add(license_file)
        candidates = sorted(
            path for path in candidates
            if path.is_file()
            and (source_dir.resolve() in path.parents or path == license_file)
        )
        if not license_file and not any(LICENSE_NAME.match(path.name) for path in candidates):
            missing.append(f"{name}@{version} ({package.get('license') or 'no SPDX expression'})")
            continue
        folder = output / f"{name}-{version}"
        folder.mkdir(exist_ok=True)
        destinations = {}
        for source in candidates:
            relative = (
                source.relative_to(source_dir.resolve())
                if source_dir.resolve() in source.parents
                else Path("_declared") / source.name
            )
            if relative in destinations:
                raise SystemExit(f"License material path collision in {name}@{version}: {relative}")
            destinations[relative] = source
        included_files = []
        for relative, source in sorted(destinations.items()):
            destination = folder / relative
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(source, destination)
            included_files.append((folder / relative).relative_to(output).as_posix())
        rows.append(
            f"{name}\t{version}\t{package.get('license') or 'UNDECLARED'}\t"
            f"{';'.join(included_files)}"
        )

    if missing:
        raise SystemExit("Missing package license/notice material:\n  " + "\n  ".join(missing))
    manifest = output / "MANIFEST.tsv"
    manifest.write_text(
        "package\tversion\tSPDX-expression\tincluded-files\n"
        + "\n".join(rows) + "\n",
        encoding="utf-8",
    )
    if len(rows) != len(packages):
        raise SystemExit(f"Coverage mismatch: {len(rows)} materials for {len(packages)} packages")
    for row in rows:
        for relative in row.split("\t")[3].split(";"):
            if not (output / relative).is_file():
                raise SystemExit(f"Manifest points to missing material: {relative}")
    print(f"Validated {len(rows)} target dependencies for {args.target}: {output}")


if __name__ == "__main__":
    main()
