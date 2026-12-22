#!/usr/bin/env python3
"""Cross-platform VSIX packager for editors/veyxon-language-support (combined VEYXON extension)."""

import argparse
import base64
import binascii
import json
import zipfile
from pathlib import Path

CONTENT_TYPES_XML = """<?xml version="1.0" encoding="utf-8"?>
<Types xmlns="http://schemas.microsoft.com/package/2006/content-types">
  <Default Extension=".json" ContentType="application/json"/>
  <Default Extension=".js" ContentType="application/javascript"/>
  <Default Extension=".svg" ContentType="image/svg+xml"/>
  <Default Extension=".png" ContentType="image/png"/>
  <Default Extension=".md" ContentType="text/markdown"/>
  <Default Extension=".vsixmanifest" ContentType="text/xml"/>
  <Override PartName="/extension/LICENSE-MIT" ContentType="text/plain"/>
  <Override PartName="/extension/LICENSE-APACHE" ContentType="text/plain"/>
</Types>
"""


def read_icon_png(icon_path: Path) -> bytes:
    """Return the real PNG bytes for the extension icon.

    The icon may be stored in the repository either as a real binary PNG or
    as base64 text (some upload paths cannot carry binary files). Accept
    both, but fail packaging if the result is not a PNG, so editors never
    silently fall back to the default icon again.
    """
    raw = icon_path.read_bytes()
    if raw.startswith(b"\x89PNG\r\n\x1a\n"):
        return raw
    try:
        decoded = base64.b64decode(raw.strip(), validate=True)
    except (binascii.Error, ValueError) as exc:
        raise SystemExit(f"Extension icon is neither a PNG nor base64 PNG text: {icon_path}") from exc
    if not decoded.startswith(b"\x89PNG\r\n\x1a\n"):
        raise SystemExit(f"Extension icon does not decode to a PNG: {icon_path}")
    return decoded


def build_vsix(ext_dir: Path, out_file: Path | None = None) -> Path:
    pkg = json.loads((ext_dir / "package.json").read_text(encoding="utf-8"))
    repo_root = ext_dir.parent.parent
    if out_file is None:
        out_file = ext_dir / f"{pkg['name']}-{pkg['version']}.vsix"
    out_file.parent.mkdir(parents=True, exist_ok=True)

    entry_js = ext_dir / "src" / "extension.js"
    if not entry_js.is_file():
        raise SystemExit(f"Missing extension entry point: {entry_js}")

    categories = ",".join(pkg.get("categories", ["Programming Languages", "Themes"]))
    manifest_xml = f"""<?xml version="1.0" encoding="utf-8"?>
<PackageManifest Version="2.0.0" xmlns="http://schemas.microsoft.com/developer/vsx-schema/2011">
  <Metadata>
    <Identity Language="en-US" Id="{pkg['name']}" Version="{pkg['version']}" Publisher="{pkg['publisher']}"/>
    <DisplayName>{pkg['displayName']}</DisplayName>
    <Description xml:space="preserve">{pkg['description']}</Description>
    <Categories>{categories}</Categories>
  </Metadata>
  <Installation>
    <InstallationTarget Id="Microsoft.VisualStudio.Code"/>
  </Installation>
  <Dependencies/>
  <Assets>
    <Asset Type="Microsoft.VisualStudio.Code.Manifest" Path="extension/package.json" Addressable="true"/>
  </Assets>
</PackageManifest>
"""

    files_to_copy = [
        (ext_dir / "package.json", "extension/package.json"),
        (ext_dir / "language-configuration.json", "extension/language-configuration.json"),
        (ext_dir / "README.md", "extension/README.md"),
        (ext_dir / "icon.png", "extension/icon.png"),
        (repo_root / "ASSET_PROVENANCE.md", "extension/ASSET_PROVENANCE.md"),
        (repo_root / "LICENSE-MIT", "extension/LICENSE-MIT"),
        (repo_root / "LICENSE-APACHE", "extension/LICENSE-APACHE"),
    ]
    for sub in ("src", "syntaxes", "snippets", "icons", "themes"):
        sub_dir = ext_dir / sub
        if not sub_dir.is_dir():
            raise SystemExit(f"Missing combined extension asset directory: {sub_dir}")
        for src_file in sorted(sub_dir.rglob("*")):
            if src_file.is_file():
                rel = src_file.relative_to(ext_dir).as_posix()
                files_to_copy.append((src_file, f"extension/{rel}"))

    with zipfile.ZipFile(out_file, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        zf.writestr("[Content_Types].xml", CONTENT_TYPES_XML)
        zf.writestr("extension.vsixmanifest", manifest_xml)
        for src_path, arc_name in files_to_copy:
            if arc_name == "extension/icon.png":
                zf.writestr(arc_name, read_icon_png(src_path))
            else:
                zf.write(src_path, arc_name)

    print(f"Packaged: {out_file} ({out_file.stat().st_size} bytes)")
    return out_file


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, default=None)
    args = parser.parse_args()
    ext_dir = Path(__file__).resolve().parent
    build_vsix(ext_dir, args.out)


if __name__ == "__main__":
    main()
