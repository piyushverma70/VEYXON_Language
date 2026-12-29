#!/usr/bin/env bash
set -euo pipefail

RELEASE_VERSION="${1:-1.2.5}"
OUT_DIR="${2:-}"
SKIP_BUILD="${SKIP_BUILD:-0}"

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
if [[ -z "${OUT_DIR}" ]]; then
  OUT_DIR="${REPO_ROOT}/dist/release-${RELEASE_VERSION}"
fi
mkdir -p "${OUT_DIR}"
OUT_DIR="$(cd "${OUT_DIR}" && pwd)"

cd "${REPO_ROOT}"

# Host architecture: package names, DEB Architecture and the third-party
# notices target must match the machine that built the binaries, so the
# same script produces amd64 packages on x86_64 and arm64 on aarch64.
case "$(uname -m)" in
  x86_64) PKG_ARCH="x86_64"; DEB_ARCH="amd64"; RUST_TARGET="x86_64-unknown-linux-gnu" ;;
  aarch64|arm64) PKG_ARCH="aarch64"; DEB_ARCH="arm64"; RUST_TARGET="aarch64-unknown-linux-gnu" ;;
  *) echo "error: unsupported Linux architecture: $(uname -m)" >&2; exit 1 ;;
esac

if [[ "${SKIP_BUILD}" != "1" ]]; then
  cargo build --release --locked -p veyxon-rt-native -p veyxon-cli
fi

VEYXON_BIN="${REPO_ROOT}/target/release/veyxon"
RT_LIB="${REPO_ROOT}/target/release/libveyxon_rt_native.a"
if [[ ! -x "${VEYXON_BIN}" ]] || [[ ! -f "${RT_LIB}" ]]; then
  echo "error: missing release binary or libveyxon_rt_native.a in target/release" >&2
  exit 1
fi

VSIX_OUT="${OUT_DIR}/veyxon-extension-1.2.5.vsix"
python3 "${REPO_ROOT}/editors/veyxon-language-support/package-vsix.py" --out "${VSIX_OUT}"

STAGE="$(mktemp -d)"
trap 'rm -rf "${STAGE}"' EXIT

PKG_ROOT="${STAGE}/veyxon-${RELEASE_VERSION}-linux-${PKG_ARCH}"
mkdir -p "${PKG_ROOT}/bin" "${PKG_ROOT}/editors" "${PKG_ROOT}/docs"
cp "${VEYXON_BIN}" "${PKG_ROOT}/bin/veyxon"
chmod +x "${PKG_ROOT}/bin/veyxon"
cp "${RT_LIB}" "${PKG_ROOT}/bin/libveyxon_rt_native.a"
cp "${VSIX_OUT}" "${PKG_ROOT}/editors/veyxon-extension-1.2.5.vsix"
cp "${SCRIPT_DIR}/linux-install.sh" "${PKG_ROOT}/install.sh"
cp "${SCRIPT_DIR}/linux-uninstall.sh" "${PKG_ROOT}/uninstall.sh"
chmod +x "${PKG_ROOT}/install.sh" "${PKG_ROOT}/uninstall.sh"
cp -a "${REPO_ROOT}/examples" "${PKG_ROOT}/examples"

# Optional bundled tools: when VEYXON_BUNDLE_TOOLS_DIR points at a folder
# containing llvm/bin and/or mingw/bin, ship it as tools/ inside the install
# folder so new users need no separate LLVM install and no PATH editing.
# `veyxon doctor` and native builds look in <install>/tools first.
if [[ -n "${VEYXON_BUNDLE_TOOLS_DIR:-}" ]]; then
  if [[ ! -d "${VEYXON_BUNDLE_TOOLS_DIR}" ]]; then
    echo "error: VEYXON_BUNDLE_TOOLS_DIR does not exist: ${VEYXON_BUNDLE_TOOLS_DIR}" >&2
    exit 1
  fi
  cp -a "${VEYXON_BUNDLE_TOOLS_DIR}" "${PKG_ROOT}/tools"
  echo "Bundled tools from ${VEYXON_BUNDLE_TOOLS_DIR} into tools/"
else
  # Auto-stage the LLVM tools from PATH so new users need no separate LLVM
  # install. The C linker (gcc) still comes from the system on Linux.
  # Missing tools only warn; local packaging must not fail.
  BUNDLED_ANY=0
  for tool in llvm-as opt llc; do
    TOOL_PATH="$(command -v "${tool}" || true)"
    if [[ -n "${TOOL_PATH}" ]]; then
      mkdir -p "${PKG_ROOT}/tools/llvm/bin"
      cp -L "${TOOL_PATH}" "${PKG_ROOT}/tools/llvm/bin/${tool}"
      chmod +x "${PKG_ROOT}/tools/llvm/bin/${tool}"
      BUNDLED_ANY=1
    else
      echo "warning: ${tool} not found on PATH; not bundled" >&2
    fi
  done
  if [[ "${BUNDLED_ANY}" == "1" ]]; then
    echo "Bundled LLVM tools into tools/llvm/bin"
  fi
fi
# Bundled LLVM binaries link against libLLVM.so.* which is NOT part of a
# clean user system (Kali audit 2026-12-29: llvm-as failed to load
# libLLVM.so.18.1, breaking `veyxon build` out of the box). Copy the LLVM
# shared libraries next to the tools and wrap each tool so it finds them
# via LD_LIBRARY_PATH, then prove the bundle is self-contained: every
# bundled tool must run --version and show no unresolved libraries.
if [[ -d "${PKG_ROOT}/tools/llvm/bin" ]]; then
  LLVM_LIB_DIR="${PKG_ROOT}/tools/llvm/lib"
  # A pre-bundled tools dir may contain symlinks into the system LLVM
  # install (cp -a preserves them); copying through such a link makes
  # cp fail with "are the same file" and would ship a dangling symlink.
  # Replace a symlinked lib dir with a real one, and copy each library
  # as a real file, skipping only true same-file (hardlink) copies.
  if [[ -L "${LLVM_LIB_DIR}" ]]; then rm "${LLVM_LIB_DIR}"; fi
  mkdir -p "${LLVM_LIB_DIR}"
  copy_llvm_lib() {
    local src="$1" dst="${LLVM_LIB_DIR}/$(basename "$1")"
    if [[ -L "${dst}" ]]; then rm "${dst}";
    elif [[ -e "${dst}" && "${src}" -ef "${dst}" ]]; then return 0; fi
    cp -Lf "${src}" "${dst}"
  }
  for tool_path in "${PKG_ROOT}/tools/llvm/bin/"*; do
    [[ -f "${tool_path}" && -x "${tool_path}" ]] || continue
    # Skip wrappers from a pre-bundled tools dir.
    head -c 2 "${tool_path}" | grep -q '#!' && continue
    while read -r lib_path; do
      [[ -n "${lib_path}" && -f "${lib_path}" ]] || continue
      copy_llvm_lib "${lib_path}"
    done < <(ldd "${tool_path}" 2>/dev/null | awk '$1 ~ /^(libc|libm|libdl|libpthread|librt|libstdc\+\+|libgcc_s)\.so/ {next} $2 == "=>" && $3 ~ /^\// {print $3}')
  done
  # Belt and braces: ldd parsing alone proved fragile in CI (libLLVM not
  # copied, guard failed). Also copy from the standard LLVM library
  # locations, including ../lib relative to each resolved system tool.
  # Exact sonames the bundled tools need (from ldd), so we never copy
  # unrelated LLVM versions that happen to exist on the build machine.
  NEEDED_SONAMES=""
  for tool_path in "${PKG_ROOT}/tools/llvm/bin/"*; do
    [[ -f "${tool_path}" && -x "${tool_path}" ]] || continue
    head -c 2 "${tool_path}" | grep -q '#!' && continue
    NEEDED_SONAMES="${NEEDED_SONAMES} $(ldd "${tool_path}" 2>/dev/null | awk '$1 ~ /^(libc|libm|libdl|libpthread|librt|libstdc\+\+|libgcc_s)\.so/ {next} $2 == "=>" {print $1}')"
  done
  # Fallback soname pattern source: any libLLVM beside the system tools.
  for tool in llvm-as opt llc; do
    TOOL_REAL="$(readlink -f "$(command -v "${tool}" 2>/dev/null)" 2>/dev/null || true)"
    for lib_dir in \
      ${TOOL_REAL:+"$(dirname "${TOOL_REAL}")/../lib"} \
      /usr/lib/llvm-*/lib "/lib/${PKG_ARCH}-linux-gnu" "/usr/lib/${PKG_ARCH}-linux-gnu"; do
      [[ -d "${lib_dir}" ]] || continue
      for soname in ${NEEDED_SONAMES}; do
        lib_path="${lib_dir}/${soname}"
        [[ -f "${lib_path}" ]] || continue
        copy_llvm_lib "${lib_path}"
      done
      # If ldd yielded nothing (fragile parsing), take libLLVM from the
      # tool's own ../lib only — that is the matching version by layout.
      if [[ -z "${NEEDED_SONAMES// /}" && -n "${TOOL_REAL}" && "${lib_dir}" == "$(dirname "${TOOL_REAL}")/../lib" ]]; then
        for lib_path in "${lib_dir}"/libLLVM*.so* "${lib_dir}"/libclang*.so*; do
          [[ -f "${lib_path}" ]] || continue
          copy_llvm_lib "${lib_path}"
        done
      fi
    done
  done
  # Guard checks the real bundle location: tools without libLLVM beside
  # them are broken on a clean user system, so fail packaging here.
  # Soname differs by packaging: Ubuntu libLLVM.so.18.1, Debian/apt.llvm
  # libLLVM-18.so.1 (22.04 baseline build) — accept both.
  if ! ls "${LLVM_LIB_DIR}"/libLLVM*.so* >/dev/null 2>&1; then
    echo "error: missing bundled LLVM library in ${LLVM_LIB_DIR} (expected libLLVM*.so*)" >&2
    ls -la "${PKG_ROOT}/tools/llvm/bin" "${LLVM_LIB_DIR}" >&2 || true
    exit 1
  fi
  if [[ -d "${LLVM_LIB_DIR}" ]]; then
    for tool_path in "${PKG_ROOT}/tools/llvm/bin/"*; do
      [[ -f "${tool_path}" && -x "${tool_path}" ]] || continue
      head -c 2 "${tool_path}" | grep -q '#!' && continue
      tool_name="$(basename "${tool_path}")"
      mv "${tool_path}" "${tool_path}.real"
      cat > "${tool_path}" <<WRAP
#!/bin/sh
# VEYXON bundled LLVM tool wrapper: use bundled libLLVM, not system LLVM.
DIR="\$(CDPATH= cd -- "\$(dirname -- "\$0")" && pwd)"
LD_LIBRARY_PATH="\$DIR/../lib\${LD_LIBRARY_PATH:+:\$LD_LIBRARY_PATH}" exec "\$DIR/${tool_name}.real" "\$@"
WRAP
      chmod +x "${tool_path}" "${tool_path}.real"
    done
    echo "Bundled LLVM shared libraries into tools/llvm/lib"
  fi
  # Closure guard: every non-base library the tools need must be IN the
  # bundle. ldd alone is not proof — the build machine may resolve a lib
  # from its own system (Kali re-test 2026-12-29: libxml2.so.2 resolved
  # in CI but absent on Kali, which ships libxml2.so.16).
  for tool_path in "${PKG_ROOT}/tools/llvm/bin/"*; do
    [[ -f "${tool_path}" && -x "${tool_path}" ]] || continue
    head -c 2 "${tool_path}" | grep -q '#!' && continue
    while read -r soname; do
      [[ -n "${soname}" ]] || continue
      if [[ ! -e "${LLVM_LIB_DIR}/${soname}" ]]; then
        echo "error: bundled tool $(basename "${tool_path}") needs ${soname} but it is not in ${LLVM_LIB_DIR}" >&2
        ls -la "${LLVM_LIB_DIR}" >&2 || true
        exit 1
      fi
    done < <(ldd "${tool_path}" 2>/dev/null | awk '$1 ~ /^(libc|libm|libdl|libpthread|librt|libstdc\+\+|libgcc_s)\.so/ {next} $2 == "=>" {print $1}')
  done
  # Regression guard: bundled tools must actually load and run.
  for tool_path in "${PKG_ROOT}/tools/llvm/bin/"*; do
    [[ -f "${tool_path}" && -x "${tool_path}" ]] || continue
    [[ "${tool_path}" == *.real ]] && continue
    if ! tool_out="$("${tool_path}" --version 2>&1)"; then
      echo "error: bundled tool fails to run: ${tool_path}: ${tool_out}" >&2
      ls -la "${PKG_ROOT}/tools/llvm/bin" "${LLVM_LIB_DIR}" >&2 || true
      exit 1
    fi
    echo "bundled tool ok: $(basename "${tool_path}")"
    real_path="${tool_path}"; [[ -f "${tool_path}.real" ]] && real_path="${tool_path}.real"
    if LD_LIBRARY_PATH="${LLVM_LIB_DIR}" ldd "${real_path}" 2>/dev/null | grep -q 'not found'; then
      echo "error: bundled tool has unresolved shared libraries: ${real_path}" >&2
      LD_LIBRARY_PATH="${LLVM_LIB_DIR}" ldd "${real_path}" >&2 || true
      exit 1
    fi
  done
fi
# glibc ceiling guard: Debian 12 ships glibc 2.36, so every shipped ELF
# (veyxon binary, bundled LLVM tools and their libraries) must require at
# most GLIBC_2.35 (Ubuntu 22.04 build baseline). Building on Ubuntu 24.04
# silently produced GLIBC_2.38 binaries that cannot start on Debian 12
# (distro matrix 2026-12-29); fail packaging instead of shipping that.
MAX_GLIBC="${VEYXON_MAX_GLIBC:-2.35}"
if command -v objdump >/dev/null 2>&1; then
  for elf in "${PKG_ROOT}/bin/veyxon" "${PKG_ROOT}/tools/llvm/bin/"*.real "${PKG_ROOT}/tools/llvm/lib/"*.so*; do
    [[ -f "${elf}" ]] || continue
    highest="$(objdump -T "${elf}" 2>/dev/null | grep -o 'GLIBC_[0-9][0-9.]*' | sed 's/GLIBC_//' | sort -Vu | tail -1 || true)"
    [[ -n "${highest}" ]] || continue
    if [[ "$(printf '%s\n%s\n' "${MAX_GLIBC}" "${highest}" | sort -V | tail -1)" != "${MAX_GLIBC}" ]]; then
      echo "error: ${elf} requires GLIBC_${highest} > ${MAX_GLIBC} ceiling (Debian 12 has 2.36); build on Ubuntu 22.04 baseline" >&2
      exit 1
    fi
  done
  echo "glibc ceiling ok: all shipped ELFs require <= GLIBC_${MAX_GLIBC}"
else
  echo "warning: objdump not found; glibc ceiling guard skipped" >&2
fi
if [[ -d "${PKG_ROOT}/tools" ]]; then
  cat > "${PKG_ROOT}/tools/TOOLS_LICENSE.txt" <<'EOF'
Bundled compiler tools (when present in this folder) are third-party
software under their own licenses:
- LLVM tools (llvm-as, opt, llc): Apache License 2.0 WITH LLVM-exception.
- MinGW-w64 (Windows packages): runtime libraries are public domain /
  MIT-style; GCC components are GPL with the GCC Runtime Library Exception.
VEYXON itself is source-available under the VEYXON Custom Licence; see
LICENSE and LICENSING_HISTORY.md in the install folder.
EOF
fi

for doc in README.md USER_GUIDE.md INSTALL.md RELEASE_NOTES.md CHANGELOG.md LANGUAGE_SPECIFICATION.md ARCHITECTURE.md NETWORK_RUNTIME_DESIGN.md; do
  if [[ -f "${REPO_ROOT}/${doc}" ]]; then
    cp "${REPO_ROOT}/${doc}" "${PKG_ROOT}/docs/${doc}"
  fi
done
for rootdoc in LICENSE LICENSING_HISTORY.md THIRD_PARTY_NOTICES.md ASSET_PROVENANCE.md README.md INSTALL.md RELEASE_NOTES.md; do
  if [[ -f "${REPO_ROOT}/${rootdoc}" ]]; then
    cp "${REPO_ROOT}/${rootdoc}" "${PKG_ROOT}/${rootdoc}"
  fi
done

python3 "${REPO_ROOT}/scripts/package-third-party-notices.py" \
  --target "${RUST_TARGET}" \
  --output "${PKG_ROOT}/third-party-notices"

TAR_PATH="${OUT_DIR}/veyxon-${RELEASE_VERSION}-linux-${PKG_ARCH}.tar.gz"
tar -C "${STAGE}" -czf "${TAR_PATH}" "veyxon-${RELEASE_VERSION}-linux-${PKG_ARCH}"
echo "Created: ${TAR_PATH} ($(stat -c%s "${TAR_PATH}") bytes)"

if command -v dpkg-deb >/dev/null 2>&1; then
  DEB_STAGE="${STAGE}/deb"
  mkdir -p \
    "${DEB_STAGE}/DEBIAN" \
    "${DEB_STAGE}/usr/bin" \
    "${DEB_STAGE}/usr/lib/veyxon" \
    "${DEB_STAGE}/usr/share/doc/veyxon" \
    "${DEB_STAGE}/usr/share/veyxon/examples" \
    "${DEB_STAGE}/usr/share/veyxon/editors"
  cp "${VEYXON_BIN}" "${DEB_STAGE}/usr/lib/veyxon/veyxon"
  chmod 0755 "${DEB_STAGE}/usr/lib/veyxon/veyxon"
  cp "${RT_LIB}" "${DEB_STAGE}/usr/lib/veyxon/libveyxon_rt_native.a"
  chmod 0644 "${DEB_STAGE}/usr/lib/veyxon/libveyxon_rt_native.a"
  ln -s ../lib/veyxon/veyxon "${DEB_STAGE}/usr/bin/veyxon"

  cp -a "${PKG_ROOT}/examples/." "${DEB_STAGE}/usr/share/veyxon/examples/"
  cp "${VSIX_OUT}" "${DEB_STAGE}/usr/share/veyxon/editors/veyxon-extension-1.2.5.vsix"
  cp -a "${PKG_ROOT}/docs/." "${DEB_STAGE}/usr/share/doc/veyxon/"
  cp "${REPO_ROOT}/LICENSE" "${REPO_ROOT}/LICENSING_HISTORY.md" "${REPO_ROOT}/THIRD_PARTY_NOTICES.md" "${REPO_ROOT}/ASSET_PROVENANCE.md" "${DEB_STAGE}/usr/share/doc/veyxon/"
  cp -a "${PKG_ROOT}/third-party-notices" "${DEB_STAGE}/usr/share/doc/veyxon/third-party-notices"
  if [[ -d "${PKG_ROOT}/tools" ]]; then
    mkdir -p "${DEB_STAGE}/usr/lib/veyxon/tools"
    cp -a "${PKG_ROOT}/tools/." "${DEB_STAGE}/usr/lib/veyxon/tools/"
  fi

  # Debian policy requires tilde (~) for prerelease versions so 1.0.0~rc.2 < 1.0.0.
  DEB_VER="${RELEASE_VERSION/-rc./~rc.}"
  INSTALLED_KB="$(du -sk "${DEB_STAGE}" | cut -f1)"
  cat > "${DEB_STAGE}/DEBIAN/control" <<EOF
Package: veyxon
Version: ${DEB_VER}
Section: devel
Priority: optional
Architecture: ${DEB_ARCH}
Installed-Size: ${INSTALLED_KB}
Maintainer: Piyush Verma <piyushverma5534@gmail.com>
Homepage: https://github.com/piyushverma70/VEYXON_Language
Depends: libc6, libstdc++6
Description: VEYXON Programming Language CLI, VM, Compiler, LSP & Package Manager
 VEYXON - Created by Piyush Verma.
 Includes the interpreter, register bytecode VM, typed IR, LLVM native
 compiler, WebAssembly/WASI compiler, CPU tensor engine, manifest-level
 network sandbox, package manager (veyxon pkg), LSP server (veyxon lsp),
 combined VS Code/Antigravity extension VSIX, examples, and documentation.
 Native compilation ('veyxon build') additionally requires llvm and gcc/clang.
EOF

  DEB_PATH="${OUT_DIR}/veyxon_${RELEASE_VERSION}_${DEB_ARCH}.deb"
  dpkg-deb --build --root-owner-group "${DEB_STAGE}" "${DEB_PATH}"
  echo "Created: ${DEB_PATH} ($(stat -c%s "${DEB_PATH}") bytes)"
fi
