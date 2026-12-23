# VEYXON Android ARM64 Backend Design (`PROPOSED` — Milestone 8.9)

**Status:** `PROPOSED` (Milestone 8.9 Cross-Compilation Foundation)  
**Target ID:** `android-arm64`  
**LLVM / Rust Triple:** `aarch64-linux-android`  
**Android ABI:** `arm64-v8a`  
**Default Minimum API Level:** `21` (Android 5.0 Lollipop, configurable via `--android-api <N>` or `VEYXON_ANDROID_API`)

> Note: This document describes the Milestone 8.9 Android ARM64 native cross-compilation pathway (`veyxon build <file.ve> --target android-arm64`). APK packaging, Gradle project generation, JNI bindings, and Android UI/Kotlin integration belong to a later milestone.
>
> **Physical-device verification (2026-12-20, M9.4 closeout):** Standalone ELF executables built with NDK r30 for `aarch64-linux-android21` were executed on a connected physical Xiaomi POCO `24066PC95I` (Android 16 / API 36, `arm64-v8a`). See Section 3.1.

---

## 1. Verified Toolchain & Environment

- **Android NDK:** Official stable **Android NDK r30 LTS** (`30.0.16248370`), installed in a local Windows tool directory (or via `ANDROID_NDK_HOME`) and `/opt/android-ndk/android-ndk-r30` in Linux CI.
- **NDK Clang / Linker:** Android Clang 21.0.0 (`clang.exe --target=aarch64-linux-android21 -pie`), `ld.lld`, `llvm-ar`, `llvm-strip`, `llvm-readobj`.
- **Rust Target:** `aarch64-linux-android` installed with `rustup target add aarch64-linux-android`.
- **Host LLVM IR Tools:** Shared `llvm-as`, `opt`, and `llc` (`-mtriple=aarch64-linux-android -relocation-model=pic`).

---

## 2. Cross-Compilation Pipeline

1. **Frontend & Typed IR:** `veyxon-syntax` -> `veyxon-sema` -> `veyxon-ir` (shared with Windows, Linux, and WASM).
2. **LLVM IR & Object Emission:** `veyxon-backend-llvm` emits target-neutral opaque-pointer LLVM IR with `target triple = "aarch64-linux-android"`, compiles via `llvm-as` -> `opt` -> `llc -filetype=obj -mtriple=aarch64-linux-android -relocation-model=pic`.
3. **Native Runtime (`veyxon-rt-native`):** The existing `crates/veyxon-rt-native` `staticlib` compiles directly for `aarch64-linux-android` with zero Android-specific `cfg` forks (`std`, `catch_unwind`, `AtomicUsize` ARC+COW, `BTreeMap`, `time.now()`, checked arithmetic).
4. **Bionic Linking:** NDK `clang` links the object file and `libveyxon_rt_native.a` with `--target=aarch64-linux-android<api> -pie -lm -ldl -lc` (plus `-Wl,--gc-sections -s` in `--release`), producing a PIE ELF64 AArch64 executable using `/system/bin/linker64` and Bionic (`libc.so`, `libdl.so`, `libm.so`) with zero glibc or Windows dependencies.
5. **Build Cache Isolation:** `CacheFingerprint` hashes the effective triple `aarch64-linux-android<api>`, preventing cache collisions across Android API levels (`--android-api 21` vs `--android-api 24`).

---

## 3. CLI Usage & ELF Verification

```powershell
veyxon build examples/android/hello_android.ve --target android-arm64 --release
veyxon build examples/android/hello_android.ve --target android-arm64 --debug --android-api 24
```

Verified with NDK `llvm-readobj --file-headers --program-headers --needed-libs --string-dump=.interp`:
- `Format: elf64-littleaarch64`, `Machine: EM_AARCH64 (0xB7)`, `Type: SharedObject (0x3)` (PIE executable).
- `PT_INTERP`: `/system/bin/linker64`.
- `NeededLibraries`: `libc.so`, `libdl.so`, `libm.so` (no `libc.so.6` or Windows DLLs).
- **M8.9 hardware execution status:** No physical Android device or emulator was attached during M8.9 (`adb devices` empty), so the original M8.9 work verified ELF structure and Bionic dynamic dependencies only.

### 3.1 Physical-device verification (2026-12-20, M9.4 closeout)

- **Device:** Xiaomi POCO `24066PC95I`, Android 16 (API level 36), `arm64-v8a`, 4 KB page size, connected over USB with ADB authorized.
- **Host build:** Windows x64 GNU host, Rust 1.100.1, LLVM 23.1.7, Android NDK r30 LTS (`30.0.16248370`), with the `aarch64-linux-android` Rust target and the `veyxon-rt-native` static library built for `aarch64-linux-android21`.
- **Artifacts tested (all ELF64 AArch64 PIE, `PT_INTERP=/system/bin/linker64`, needing only `libc.so`, `libdl.so`, and `libm.so`):**
  - `examples/android/hello_android.ve` (release, 344,904 B; debug DWARF-4 build, 5,773,648 B)
  - `examples/android/m810_device_test.ve` (release, 487,376 B)
  - `examples/collections/collections_combined.ve` (release, 390,504 B)
  - `examples/loops/for_range.ve` (release, 336,728 B)
  - `examples/native/hello_native.ve` (release, 339,112 B)
  - A temporary divide-by-zero program (release, 332,272 B)
- **Procedure:** Each executable was pushed to `/data/local/tmp/veyxon_m94`, given execute permission with `chmod 755`, and run through `adb shell`.
- **Results:** All six example binaries exited with code `0` and produced output identical to the host Interpreter and VM reference output for the same source files. The M8.10 device test ran 5 consecutive times without failure. The divide-by-zero program printed `error[R006] ... Division by zero.` and exited with code `1`. No dynamic linker errors, missing libraries, or crashes were observed.
- **Scope limits:** The Interpreter and VM were not run on the Android device itself; parity was checked against host Interpreter/VM output. The target produces standalone ELF executables only; no APK, JNI shared library, or on-device VEYXON CLI binary exists yet. Runtime error messages embed the compile-time source path.

---

## 4. ABI Expansion & Future Android App Tooling

| Android ABI | Triple | M8.9 Status | Notes |
| --- | --- | --- | --- |
| `arm64-v8a` | `aarch64-linux-android` | **Implemented (`PROPOSED`)** | Primary 64-bit ARM Android target; API 21 baseline. |
| `armeabi-v7a` | `armv7a-linux-androideabi` | Deferred (`OPEN`) | 32-bit ARM; requires `i32`/pointer ABI audit and `eabi` target tuning. |
| `x86_64` | `x86_64-linux-android` | Deferred (`OPEN`) | Useful for Android emulator testing on x64 hosts. |
| `x86` | `i686-linux-android` | Deferred (`OPEN`) | Legacy 32-bit emulator ABI. |

### Native Executables vs Shared Libraries & APK Packaging (Deferred)
- **M8.9:** Produces standalone Android native CLI ELF executables (runnable via `adb push` to `/data/local/tmp/`).
- **Future Milestones:** Producing `cdylib` / `.so` shared libraries (`lib<name>.so`), JNI C-ABI bridges, Gradle/APK packaging, and Android NDK asset/lifecycle integration.

---

## 5. Measured Benchmark (`examples/android/hello_android.ve` on Windows x64 Host)

| Metric | Measured Value |
| --- | --- |
| Cold Release Compile (`--release --no-cache`) | `686.85 ms` |
| Cached Release Build (`--release`) | `201.37 ms` |
| Cold Debug Compile (`--debug --no-cache`) | `986.61 ms` |
| Release ELF Size | `341,408` bytes |
| Debug ELF Size | `5,725,984` bytes |
| Interpreter == VM Reference Parity | `True` (`Hello from VEYXON Android!` / `42` / `ARM64 native compilation works.`) |
