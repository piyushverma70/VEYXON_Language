#!/usr/bin/env python3
"""Generate consolidated SHA-256 checksums and locked Cargo SBOM metadata for release assets."""

import argparse
import hashlib
import json
import subprocess
from pathlib import Path


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        while chunk := f.read(65536):
            h.update(chunk)
    return h.hexdigest()


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--dist-dir", type=Path, required=True)
    parser.add_argument("--version", required=True)
    parser.add_argument("--skip-sbom", action="store_true")
    parser.add_argument("--no-sidecars", action="store_true")
    args = parser.parse_args()

    dist = args.dist_dir.resolve()
    root = Path(__file__).resolve().parents[2]

    if not args.skip_sbom:
        meta = json.loads(
            subprocess.run(
                ["cargo", "metadata", "--locked", "--format-version", "1"],
                cwd=root,
                check=True,
                text=True,
                capture_output=True,
            ).stdout
        )
        sbom = {
            "product": "VEYXON",
            "releaseVersion": args.version,
            "author": "Piyush Verma",
            "license": "LicenseRef-VEYXON-Custom",
            "scopeNote": (
                "Generated from the locked Cargo workspace metadata (Cargo.lock). "
                "Does not cover optional independently installed user toolchains "
                "(such as LLVM, MinGW/GCC, Android NDK, Wasmtime, or external IDEs)."
            ),
            "packages": [
                {
                    "name": p["name"],
                    "version": p["version"],
                    "license": p.get("license") or "UNDECLARED",
                    "repository": p.get("repository")
                    or (
                        "https://github.com/piyushverma70/VEYXON_Language"
                        if not p.get("source")
                        else ""
                    ),
                    "source": p.get("source") or "workspace",
                }
                for p in sorted(meta["packages"], key=lambda x: (x["name"], x["version"]))
            ],
        }
        sbom_path = dist / f"veyxon-{args.version}-sbom-cargo.json"
        sbom_path.write_text(json.dumps(sbom, indent=2) + "\n", encoding="utf-8")

    sums = []
    for artifact in sorted(dist.iterdir(), key=lambda p: p.name):
        if not artifact.is_file():
            continue
        if artifact.name.endswith(".sha256") or artifact.name.endswith("SHA256SUMS.txt"):
            continue
        # The Cargo SBOM is internal metadata, removed before publishing;
        # the manifest must list only shipped release assets.
        if "-sbom-" in artifact.name and artifact.name.endswith(".json"):
            continue
        digest = sha256_file(artifact)
        sums.append(f"{digest}  {artifact.name}")
        if not args.no_sidecars:
            (dist / f"{artifact.name}.sha256").write_text(
                f"{digest}  {artifact.name}\n", encoding="utf-8"
            )

    sums_path = dist / f"veyxon-{args.version}-SHA256SUMS.txt"
    sums_path.write_text("\n".join(sums) + "\n", encoding="utf-8")
    print(f"Wrote {sums_path} ({len(sums)} entries)")


if __name__ == "__main__":
    main()
