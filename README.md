# Rust Cross Build Action

A powerful GitHub Action for building, testing, and checking Rust projects with cross-compilation support. This action automatically downloads and configures the necessary cross-compilation toolchains, making it easy to execute various Rust commands for multiple platforms. No Need Docker!

## Features

- 🚀 **Cross-compilation support** for Linux (GNU/musl), Windows, macOS, FreeBSD, NetBSD, Android, and iOS
- 🖥️ **Multi-platform hosts** - runs on Linux (x86_64/aarch64/armv7/riscv64/s390x/powerpc64/powerpc64le/mips64/mips64el/loongarch64), macOS (x86_64/aarch64), and Windows (x86_64)
- 📦 **Automatic toolchain setup** - downloads and configures cross-compilers as needed
- 🎯 **Multiple target support** - build for 70+ target platforms in a single run
- 🏗️ **Workspace support** - work with entire workspaces or specific packages
- ⚡ **Flexible linking** - some musl targets default to static (varies by target), GNU targets default to dynamic, both configurable via `crt-static` parameter
- 🔧 **Flexible configuration** - extensive customization options
- 🛠️ **Multiple commands** - supports build/check/clippy/run/test/bench plus build-like cargo subcommands such as `doc`, `fix`, `rustc`, and `rustdoc`
- 🔌 **Environment setup helpers** - use `cargo cross setup` to export environment variables or `cargo cross exec` to run arbitrary commands with the configured environment

## Local Usage

### Installation as Cargo Subcommand

You can install this tool as a cargo subcommand for easy cross-compilation:

```bash
# Install from crate
cargo install cargo-cross

# Install from GitHub
cargo install cargo-cross --git https://github.com/zijiren233/cargo-cross

# Or install from local path
cargo install --path .
```

After installation, you can use `cargo cross` command:

Local CLI invocations use Cargo's command-specific default profile: `dev` for build/check/run,
`test` for test, and `bench` for bench. The GitHub Action keeps using the `release` profile by default.

```bash
# Show help
cargo cross --help

# Show all supported targets (`--format json` and `--format plain` are available too)
cargo cross targets

# Build for a specific target
cargo cross build --target x86_64-unknown-linux-musl

# Build for multiple targets
cargo cross build --targets x86_64-unknown-linux-musl,aarch64-unknown-linux-musl

# Build with release profile
cargo cross build --target x86_64-unknown-linux-musl --release

# Build with features
cargo cross build --target x86_64-unknown-linux-musl --features feature1,feature2

# Test for a target
cargo cross test --target x86_64-unknown-linux-musl

# Check the project
cargo cross check --target x86_64-unknown-linux-musl

# Run clippy for a cross target
cargo cross clippy --target x86_64-unknown-linux-musl -- --deny warnings

# Prepare shell environment variables for a target
eval "$(cargo cross setup --target aarch64-unknown-linux-musl)"

# Force a specific shell format
cargo cross setup --target aarch64-unknown-linux-musl --format fish | source

# Run an arbitrary command with the configured environment
cargo cross exec --target aarch64-unknown-linux-musl -- env

# Run cargo manually inside the configured environment
cargo cross exec --target x86_64-pc-windows-gnu -- cargo clippy --workspace

# Disable automatic --target appending for exec cargo commands
cargo cross exec --target x86_64-pc-windows-gnu --no-append-target -- cargo clippy --workspace

# Forward other build-like cargo subcommands
cargo cross doc --target x86_64-unknown-linux-musl
cargo cross fix --target x86_64-unknown-linux-musl --workspace
cargo cross rustdoc --target x86_64-unknown-linux-musl -- --help

# Build with specific glibc version for GNU targets
cargo cross build --target x86_64-unknown-linux-gnu --glibc-version 2.31

# Build iOS targets with specific iPhone SDK version
cargo cross build --target aarch64-apple-ios --iphone-sdk-version 18.2

# Build macOS targets with specific macOS SDK version (native macOS only)
cargo cross build --target aarch64-apple-darwin --macos-sdk-version 14.0

# Build FreeBSD targets with specific FreeBSD version
cargo cross build --target x86_64-unknown-freebsd --freebsd-version 14

# Build NetBSD targets
cargo cross build --target x86_64-unknown-netbsd

# Build with custom SDK path (skips version lookup)
cargo cross build --target aarch64-apple-darwin --macos-sdk-path /path/to/MacOSX.sdk
cargo cross build --target aarch64-apple-ios --iphone-sdk-path /path/to/iPhoneOS.sdk
cargo cross build --target aarch64-apple-ios-sim --iphone-simulator-sdk-path /path/to/iPhoneSimulator.sdk
```

### `setup` and `exec`

`cargo cross setup` prepares the cross-compilation environment and prints it instead of running Cargo. This is useful when you want to drive another tool manually.

By default it detects the current shell from the environment and emits matching syntax. If the shell cannot be detected, it falls back to bash-compatible exports.

```bash
# Auto-detect the current shell (bash/zsh example)
eval "$(cargo cross setup --target aarch64-unknown-linux-musl)"

# Force a specific shell format
cargo cross setup --target aarch64-unknown-linux-musl --format bash
cargo cross setup --target aarch64-unknown-linux-musl --format zsh
cargo cross setup --target aarch64-unknown-linux-musl --format fish | source
cargo cross setup --target aarch64-unknown-linux-musl --format powershell | Out-String | Invoke-Expression
cargo cross setup --target aarch64-unknown-linux-musl --format cmd

# JSON output
cargo cross setup --target aarch64-unknown-linux-musl --format json
```

When `GITHUB_ENV` is present, `cargo cross setup` also appends the configured environment variables to that file automatically. This makes `command: setup` work directly in GitHub Actions without an extra wrapper script.

`cargo cross exec` prepares the same environment and then runs an arbitrary command.

```bash
# Run a non-cargo command
cargo cross exec --target aarch64-unknown-linux-musl -- env

# Run cargo inside the prepared environment
cargo cross exec --target x86_64-pc-windows-gnu -- cargo clippy --workspace --all-targets
```

When the command after `exec --` starts with `cargo`, `cargo-cross` automatically appends `--target <triple>` before the first `--` separator unless:

- the cargo command already contains `--target`, `--target=...`, `-t ...`, or `-t...` before its passthrough separator
- you pass `--no-append-target`

For example:

```bash
# Automatically becomes:
# cargo clippy --workspace --target x86_64-pc-windows-gnu
cargo cross exec --target x86_64-pc-windows-gnu -- cargo clippy --workspace

# Automatically becomes:
# cargo test --target x86_64-pc-windows-gnu -- --nocapture
cargo cross exec --target x86_64-pc-windows-gnu -- cargo test -- --nocapture
```

### External Cargo Subcommands

Besides the built-in commands (`build`, `check`, `clippy`, `run`, `test`, `bench`), `cargo-cross` also supports a small set of build-like Cargo subcommands directly:

- `doc`
- `fix`
- `rustc`
- `rustdoc`

These commands still go through the normal cross-compilation setup, so options such as `--target`, `--features`, `--workspace`, `--profile`, and toolchain-related flags continue to work as expected.

For Cargo subcommands outside this build-like set, use `cargo cross exec -- cargo <subcommand> ...` instead.

## GitHub Actions Usage

### Basic Usage

```yaml
name: Build

on: [push, pull_request]

jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v3

      - name: Cross compile
        uses: zijiren233/cargo-cross@v1
        with:
          command: build
          targets: |
            x86_64-unknown-linux-musl
            aarch64-unknown-linux-musl
```

### Prepare Environment For Later Steps

```yaml
- name: Configure cross environment
  uses: zijiren233/cargo-cross@v1
  with:
    command: setup
    cross-args: --target aarch64-unknown-linux-musl

- name: Use configured environment
  run: cargo clippy --workspace --all-targets --target aarch64-unknown-linux-musl
```

### Build for Multiple Platforms

```yaml
name: Release

on:
  release:
    types: [created]

jobs:
  build:
    strategy:
      matrix:
        os: [ubuntu-latest, macos-latest]
    runs-on: ${{ matrix.os }}
    steps:
      - uses: actions/checkout@v3
      
      - name: Build Release
        uses: zijiren233/cargo-cross@v1
        with:
          command: build
          targets: |
            x86_64-unknown-linux-musl
            aarch64-unknown-linux-musl
            x86_64-pc-windows-gnu
            x86_64-apple-darwin
            aarch64-apple-darwin
          profile: release

      - name: Upload artifacts
        uses: actions/upload-artifact@v3
        with:
          name: binaries-${{ matrix.os }}
          path: target/*/release/*
```

## Host Platforms (Runners)

This action can run on the following GitHub Actions runners or local platforms:

### Supported Host Platforms

| Platform | Architecture | GitHub Runner | Local Support |
|----------|--------------|---------------|---------------|
| **Linux** | x86_64 (amd64) | `ubuntu-latest`, `ubuntu-24.04`, `ubuntu-22.04`, `ubuntu-20.04` | ✅ Yes |
| **Linux** | aarch64 (arm64) | `ubuntu-24.04-arm` | ✅ Yes |
| **Linux** | armv7 | Self-hosted runners | ✅ Yes |
| **Linux** | riscv64 | Self-hosted runners | ✅ Yes |
| **Linux** | s390x | Self-hosted runners | ✅ Yes |
| **Linux** | powerpc64 | Self-hosted runners | ✅ Yes |
| **Linux** | powerpc64le | Self-hosted runners | ✅ Yes |
| **Linux** | mips64 | Self-hosted runners | ✅ Yes |
| **Linux** | mips64el | Self-hosted runners | ✅ Yes |
| **Linux** | loongarch64 | Self-hosted runners | ✅ Yes |
| **macOS** | x86_64 (Intel) | `macos-15-intel` | ✅ Yes |
| **macOS** | aarch64 (Apple Silicon) | `macos-26`, `macos-15` | ✅ Yes |
| **Windows** | x86_64 | `windows-latest` | ✅ Yes |

### Recommended Usage

For maximum compatibility and cross-compilation support, use **Linux x86_64** runners:

```yaml
jobs:
  build:
    runs-on: ubuntu-latest  # Best for cross-compilation
    steps:
      - uses: actions/checkout@v3
      - uses: zijiren233/cargo-cross@v1
        with:
          targets: |
            x86_64-unknown-linux-musl
            aarch64-unknown-linux-musl
            x86_64-pc-windows-gnu
            aarch64-apple-darwin
            aarch64-apple-ios
```

For macOS/iOS native/cross builds, use macOS runners:

```yaml
jobs:
  build-macos:
    runs-on: macos-latest  # Apple Silicon
    steps:
      - uses: actions/checkout@v3
      - uses: zijiren233/cargo-cross@v1
        with:
          targets: |
            x86_64-unknown-linux-musl
            aarch64-unknown-linux-musl
            x86_64-pc-windows-gnu
            aarch64-apple-darwin
            aarch64-apple-ios
```

## Supported Targets

### Linux (musl)

Most musl targets produce **statically linked binaries by default**, but this varies by target (check `rustc --print=target-spec-json -Z unstable-options --target <target>` for the actual default). Use `crt-static: true/false` to explicitly control linking behavior.

- `i586-unknown-linux-musl` - Linux i586
- `i686-unknown-linux-musl` - Linux i686
- `x86_64-unknown-linux-musl` - Linux x86_64
- `arm-unknown-linux-musleabi` - ARM Linux
- `arm-unknown-linux-musleabihf` - ARM Linux hard-float
- `armv5te-unknown-linux-musleabi` - ARMv5TE Linux
- `armv7-unknown-linux-musleabi` - ARMv7 Linux
- `armv7-unknown-linux-musleabihf` - ARMv7 Linux hard-float
- `aarch64-unknown-linux-musl` - ARM64 Linux
- `aarch64_be-unknown-linux-musl` - ARM64 big-endian Linux
- `loongarch64-unknown-linux-musl` - LoongArch64 Linux
- `mips-unknown-linux-musl` - MIPS Linux soft-float
- `mipsel-unknown-linux-musl` - MIPS little-endian Linux soft-float
- `mips64-unknown-linux-muslabi64` - MIPS64 Linux
- `mips64-openwrt-linux-musl` - MIPS64 OpenWrt Linux
- `mips64el-unknown-linux-muslabi64` - MIPS64 little-endian Linux
- `powerpc64-unknown-linux-musl` - PowerPC64 Linux
- `powerpc64le-unknown-linux-musl` - PowerPC64 little-endian Linux
- `riscv32gc-unknown-linux-musl` - RISC-V 32-bit Linux
- `riscv64gc-unknown-linux-musl` - RISC-V 64-bit Linux
- `s390x-unknown-linux-musl` - S390x Linux

### Linux (GNU libc - dynamic by default)

GNU libc targets produce **dynamically linked binaries by default**. Use `crt-static: true` to enable static linking.

**Glibc version**: By default, the toolchain without a version suffix is used, with the glibc that cross-make builds for its target: 2.28 for x86_64, aarch64, arm, mips and s390x, and the oldest one that builds for the others (2.31 for powerpc64, 2.32 for mips r6, 2.33 for riscv32, 2.35 for riscv64, 2.36 for loongarch64). You can specify a different version (2.17, 2.27-2.44) using the `glibc-version` parameter for better compatibility with specific Linux distributions. Not every version is built for every target: 2.36 and later cover all of them, the earlier ones 22 to 30.

**Same triple as the host**: On a Linux host whose triple is the target, as `x86_64-unknown-linux-gnu` on a GitHub `ubuntu` runner, the libraries of the host are built against its glibc and are not seen by the toolchain. pkg-config therefore searches only the sysroot of the toolchain, which holds no libraries beyond libc, so crates build the copies they ship. To use libraries of a sysroot of your own, set `PKG_CONFIG_LIBDIR` and `PKG_CONFIG_SYSROOT_DIR` (or `PKG_CONFIG_PATH`); these variables turn the default off.

- `i586-unknown-linux-gnu` - Linux i586
- `i686-unknown-linux-gnu` - Linux i686
- `x86_64-unknown-linux-gnu` - Linux x86_64
- `x86_64-unknown-linux-gnux32` - Linux x86_64 x32 ABI
- `arm-unknown-linux-gnueabi` - ARM Linux
- `arm-unknown-linux-gnueabihf` - ARM Linux hard-float
- `armv5te-unknown-linux-gnueabi` - ARMv5TE Linux
- `armv7-unknown-linux-gnueabi` - ARMv7 Linux
- `armv7-unknown-linux-gnueabihf` - ARMv7 Linux hard-float
- `aarch64-unknown-linux-gnu` - ARM64 Linux
- `aarch64_be-unknown-linux-gnu` - ARM64 big-endian Linux
- `loongarch64-unknown-linux-gnu` - LoongArch64 Linux
- `mips-unknown-linux-gnu` - MIPS Linux
- `mipsel-unknown-linux-gnu` - MIPS little-endian Linux
- `mipsisa32r6-unknown-linux-gnu` - MIPS32 R6 Linux
- `mipsisa32r6el-unknown-linux-gnu` - MIPS32 R6 little-endian Linux
- `mips64-unknown-linux-gnuabi64` - MIPS64 Linux
- `mips64el-unknown-linux-gnuabi64` - MIPS64 little-endian Linux
- `mipsisa64r6-unknown-linux-gnuabi64` - MIPS64 R6 Linux
- `mipsisa64r6el-unknown-linux-gnuabi64` - MIPS64 R6 little-endian Linux
- `powerpc64-unknown-linux-gnu` - PowerPC64 Linux
- `powerpc64le-unknown-linux-gnu` - PowerPC64 little-endian Linux
- `riscv32gc-unknown-linux-gnu` - RISC-V 32-bit Linux
- `riscv64gc-unknown-linux-gnu` - RISC-V 64-bit Linux
- `s390x-unknown-linux-gnu` - S390x Linux

### Windows

- `i686-pc-windows-gnu` - Windows i686 (MinGW)
- `x86_64-pc-windows-gnu` - Windows x86_64 (MinGW)
- `x86_64-pc-windows-gnullvm` - Windows x86_64 (LLVM runtime)
- `aarch64-pc-windows-gnullvm` - Windows ARM64 (LLVM runtime)
- `x86_64-pc-windows-msvc` - Windows x86_64 (MSVC)
- `aarch64-pc-windows-msvc` - Windows ARM64 (MSVC)

The `gnullvm` targets use the clang toolchain of cross-make with the LLVM runtime (libc++, libunwind, compiler-rt) and the mingw-w64 CRT. They need no SDK and build from Linux, macOS and Windows hosts, including ARM64 Windows. Rust ranks them tier 2: crates whose build scripts pick a branch by `target_env = "msvc"` take the GNU branch for them. C and C++ dependencies use the LLVM C++ runtime, which `cargo-cross` selects for the cc crate.

OpenMP is part of the toolchain: C and C++ dependencies build with `-fopenmp`. The runtime is a DLL (`libomp.dll`, in `bin/` of the target's directory of the toolchain), which an executable that uses it carries along. What these targets leave out: projects built with libtool (the linker of LLVM reads no COFF link scripts), and `-fsanitize` with the instrumentation of profiling (the toolchain carries no runtime of LLVM for them). `-nostdinc++` does not hide libc++: its headers stand in directories the toolchain names as system directories. A compiler called with `--no-default-config` finds no sysroot. A CMake dependency with interprocedural optimization builds.

The `gnu` targets use the MinGW-w64 toolchain of cross-make with the UCRT. The C++ runtime is part of the binary: an executable with C++ code needs no DLL of the toolchain beside it.

The `msvc` targets use the native toolchain on a Windows host. From Linux and macOS hosts, `cargo-cross` takes clang-cl, lld-link and llvm-ar from the clang toolchain of cross-make and downloads the MSVC CRT and the Windows SDK from Microsoft with [xwin](https://github.com/Jake-Shadle/xwin) into the cross-compiler directory. See [MSVC Targets](#msvc-targets) for the license and the limits.

### FreeBSD

- `x86_64-unknown-freebsd` - FreeBSD x86_64
- `aarch64-unknown-freebsd` - FreeBSD ARM64
- `powerpc-unknown-freebsd` - FreeBSD PowerPC (build-std)
- `powerpc64-unknown-freebsd` - FreeBSD PowerPC64
- `powerpc64le-unknown-freebsd` - FreeBSD PowerPC64 little-endian
- `riscv64gc-unknown-freebsd` - FreeBSD RISC-V 64-bit

### NetBSD

- `x86_64-unknown-netbsd` - NetBSD x86_64
- `i586-unknown-netbsd` - NetBSD i586 (build-std)
- `i686-unknown-netbsd` - NetBSD i686 (build-std)
- `mipsel-unknown-netbsd` - NetBSD MIPS little-endian (build-std)
- `powerpc-unknown-netbsd` - NetBSD PowerPC (build-std)
- `sparc64-unknown-netbsd` - NetBSD SPARC64 (build-std)

Targets marked **build-std** have no prebuilt standard library in rustup. `cargo-cross` builds it from source, which needs the nightly toolchain with the `rust-src` component.

`powerpc-unknown-freebsd` links through a script of `cargo-cross` that drops the `--target` argument rustc passes. On a Windows host the script is a batch file, which limits the length of the link command, so a crate with many objects may fail to link there.

### macOS

- `x86_64-apple-darwin` - macOS Intel (x86_64)
- `x86_64h-apple-darwin` - macOS Intel (x86_64h, optimized for Haswell+, build-std)
- `aarch64-apple-darwin` - macOS Apple Silicon (ARM64)
- `arm64e-apple-darwin` - macOS Apple Silicon (ARM64e, build-std)

### Android

- `i686-linux-android` - Android x86
- `x86_64-linux-android` - Android x86_64
- `armv7-linux-androideabi` - Android ARMv7
- `arm-linux-androideabi` - Android ARM
- `aarch64-linux-android` - Android ARM64
- `riscv64-linux-android` - Android RISC-V 64-bit

The NDK is r30 by default (`ndk-version` names another release), and the code is built for API level 24 (`android-api`): the compilers of the NDK are named by that level, the headers bindgen reads follow it, and it is the oldest version of Android the binary runs on. `riscv64-linux-android` starts at a later level, and the NDK has a compiler for it at one level only: 35 up to r29, 37 in r30. A level the NDK has no compiler for takes the next one it has.

Libraries (`cdylib`) are laid out for devices with pages of 16 KB, which Android 15 runs on, whatever the NDK release in use.

### iOS

- `x86_64-apple-ios` - iOS Simulator (x86_64)
- `aarch64-apple-ios` - iOS ARM64
- `aarch64-apple-ios-sim` - iOS ARM64 Simulator

## Inputs

| Input | Description | Default |
|-------|-------------|---------|
| `command` | Command to execute (`build`, `check`, `clippy`, `run`, `test`, `bench`, `doc`, `fix`, `rustc`, `rustdoc`, `setup`, `exec`) | `build` |
| `targets` | Newline-separated list of Rust target triples (comma-separated also supported) | Host target |
| `profile` | Cargo build profile name | `release` |
| `features` | Comma-separated list of features to activate | |
| `no-default-features` | Do not activate default features | `false` |
| `all-features` | Activate all available features | `false` |
| `package` | Package to build (workspace member) | |
| `bin` | Binary target to build | |
| `workspace` | Build all workspace members | `false` |
| `manifest-path` | Path to Cargo.toml | |
| `source-dir` | Directory containing the Rust project | `${{ github.workspace }}` |
| `github-proxy-mirror` | GitHub proxy mirror URL | |
| `cross-compiler-dir` | Directory to store cross compilers | |
| `ndk-version` | Android NDK version (e.g., r30, r27d) | `r30` (LTS) |
| `android-api` | Android API level the code is built for (e.g., 24, 29, 35) | `24` |
| `glibc-version` | Glibc version for GNU targets (e.g., 2.17, 2.31, 2.44) | (default) |
| `iphone-sdk-version` | iPhone SDK version for iOS targets (non-macOS: bundled SDKs, macOS: installed Xcode SDK) | (default 26.5) |
| `iphone-sdk-path` | Override iPhoneOS SDK path for device targets (skips version lookup, native macOS only) | |
| `iphone-simulator-sdk-path` | Override iPhoneSimulator SDK path for simulator targets (skips version lookup, native macOS only) | |
| `macos-sdk-version` | macOS SDK version for Darwin targets (non-macOS: bundled SDKs, macOS: installed Xcode SDK) | (default 26.5) |
| `macos-sdk-path` | Override macOS SDK path directly (skips version lookup, native macOS only) | |
| `freebsd-version` | FreeBSD version for FreeBSD targets (13, 14, or 15) | `13` |
| `qemu-version` | QEMU version for the runner of Linux targets (e.g., v11.1.3); a host of ARMv7 takes v10.2.0, the last release with an archive for it | `v11.1.3` |
| `cross-make-version` | Cross-compiler make version (e.g., v0.8.2) | `v0.8.2` |
| `accept-license` | Accept the license of the Windows SDK and MSVC CRT that `msvc` targets download on non-Windows hosts | `false` |
| `use-default-linker` | Use system default linker | `false` |
| `init-runner` | Initialize target runner variables for `setup`/`exec` commands | `false` |
| `cc` | Force set the C compiler | |
| `cxx` | Force set the C++ compiler | |
| `rustflags` | Additional rustflags | |
| `crt-static` | Control CRT linking mode: `true` for static (+crt-static), `false` for dynamic (-crt-static), empty for target default (varies by target) | |
| `build-std` | Use -Zbuild-std for building standard library from source (`true` for default, or specify crates like `core,alloc`) | `false` |
| `args` | Additional arguments to pass to cargo command | |
| `toolchain` | Rust toolchain to use (stable, nightly, etc.) | The toolchain of the project (`rust-toolchain.toml`), else the default toolchain of rustup |
| `cargo-trim-paths` | Set CARGO_TRIM_PATHS environment variable for reproducible builds | |
| `no-embed-metadata` | Add -Zno-embed-metadata flag to cargo | `false` |
| `rustc-bootstrap` | Set RUSTC_BOOTSTRAP environment variable: `1` for all crates, `-1` for stable behavior, or `crate_name` for specific crate | |
| `clean-cache` | Clean build cache before building | `false` |
| `no-strip` | Do not strip binaries | `false` |
| `verbose` | Use verbose output | `false` |

## Outputs

| Output | Description |
|--------|-------------|
| `targets` | Targets that were processed |

## Advanced Examples

### Build with Features

```yaml
- name: Build with features
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: x86_64-unknown-linux-musl
    features: feature1,feature2
    no-default-features: true
```

### Build Specific Binary from Workspace

```yaml
- name: Build specific binary
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: x86_64-unknown-linux-musl
    package: my-package
    bin: my-binary
```

### Android Build

```yaml
- name: Build for Android
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: |
      aarch64-linux-android
      armv7-linux-androideabi
    # ndk-version: r27d  # Optional: another release of the NDK (default: r30 LTS)
    # android-api: 29    # Optional: the API level the code is built for (default: 24)
```

### Custom Compiler

```yaml
- name: Build with custom compiler
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: x86_64-unknown-linux-gnu
    cc: /usr/bin/custom-gcc
    cxx: /usr/bin/custom-g++
```

### Static/Dynamic Linking Configuration

> **Note**: The default linking behavior varies by target. Most musl targets default to static linking, but not all. Use `crt-static` to explicitly control the behavior.

```yaml
# Force static linking for musl target
- name: Build musl with static linking
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: x86_64-unknown-linux-musl
    crt-static: true

# Force dynamic linking for musl target
- name: Build musl with dynamic linking
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: x86_64-unknown-linux-musl
    crt-static: false

# GNU targets: dynamic by default, set to true for static linking
- name: Build GNU with static linking
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: x86_64-unknown-linux-gnu
    crt-static: true

# Leave empty to use target's default behavior
- name: Build with default linking
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: |
      x86_64-unknown-linux-musl
      x86_64-unknown-linux-gnu
    # crt-static not specified - uses target defaults
```

### Custom Glibc Version

The cross-make toolchains are built against several glibc versions (2.17 and 2.27 to 2.44). Use the `glibc-version` parameter to specify a particular version for GNU targets.

```yaml
# Use glibc 2.31 (Ubuntu 20.04 compatible)
- name: Build with glibc 2.31
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: x86_64-unknown-linux-gnu
    glibc-version: "2.31"

# Use glibc 2.44
- name: Build with glibc 2.44
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: |
      x86_64-unknown-linux-gnu
      aarch64-unknown-linux-gnu
    glibc-version: "2.44"

# Leave empty for the default glibc (2.28 for x86_64 and aarch64)
- name: Build with default glibc
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: x86_64-unknown-linux-gnu
    # glibc-version not specified - uses default
```

Supported glibc versions: 2.17, 2.27, 2.28, 2.29, 2.30, 2.31, 2.32, 2.33, 2.34, 2.35, 2.36, 2.37, 2.38, 2.39, 2.40, 2.41, 2.42, 2.43, 2.44

### Custom iPhone SDK Version

You can specify a specific iPhone SDK version using the `iphone-sdk-version` parameter:

- **On non-macOS**: Uses bundled SDK versions for cross-compilation. Only supported versions can be used.
- **On macOS**: Uses installed Xcode SDK. If the specified version is not found, falls back to system default with a warning.

```yaml
# Use iPhone SDK 18.2
- name: Build with iPhone SDK 18.2
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: aarch64-apple-ios
    iphone-sdk-version: "18.2"

# Use iPhone SDK 17.5
- name: Build with iPhone SDK 17.5
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: |
      aarch64-apple-ios
      aarch64-apple-ios-sim
    iphone-sdk-version: "17.5"

# Leave empty or use default (26.5)
- name: Build with default iPhone SDK
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: aarch64-apple-ios
    # iphone-sdk-version not specified - uses default 26.5
```

Supported iPhone SDK versions: 17.0, 17.2, 17.4, 17.5, 18.0, 18.1, 18.2, 18.4, 18.5, 26.0, 26.1, 26.2, 26.4, 26.5 (default), 27.0, 27.1, 27.2. The 17.x SDKs are no longer built by cctools-port; they come from its release v0.1.10, the last one that has them.

### Custom macOS SDK Version

You can specify a specific macOS SDK version using the `macos-sdk-version` parameter:

- **On non-macOS**: Uses bundled SDK versions for cross-compilation via osxcross. Only supported versions can be used.
- **On macOS**: Uses installed Xcode SDK. If the specified version is not found, falls back to system default with a warning.

```yaml
# Use macOS SDK 15.2
- name: Build with macOS SDK 15.2
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: aarch64-apple-darwin
    macos-sdk-version: "15.2"

# Use macOS SDK 14.0
- name: Build with macOS SDK 14.0
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: |
      x86_64-apple-darwin
      aarch64-apple-darwin
    macos-sdk-version: "14.0"

# Leave empty or use default (26.5)
- name: Build with default macOS SDK
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: aarch64-apple-darwin
    # macos-sdk-version not specified - uses default 26.5
```

Supported macOS SDK versions (for non-macOS cross-compilation): 14, 14.0, 14.2, 14.4, 14.5, 15, 15.0, 15.1, 15.2, 15.4, 15.5, 26, 26.0, 26.1, 26.2, 26.4, 26.5 (default), 27.0, 27.2. The 14.x SDKs and the aliases 15 and 26 are no longer built by osxcross; they come from its release v0.2.8, the last one that has them.

On macOS, any SDK version installed via Xcode can be used.

### Custom FreeBSD Version

You can specify a specific FreeBSD version using the `freebsd-version` parameter. Available versions are 13, 14, and 15:

```yaml
# Use FreeBSD 15 (latest)
- name: Build with FreeBSD 15
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: x86_64-unknown-freebsd
    freebsd-version: "15"

# Use FreeBSD 13 (default)
- name: Build with FreeBSD 13
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: |
      x86_64-unknown-freebsd
      aarch64-unknown-freebsd
    freebsd-version: "13"

# Leave empty for default (FreeBSD 13)
- name: Build with default FreeBSD
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: x86_64-unknown-freebsd
    # freebsd-version not specified - uses default 13
```

Supported FreeBSD versions: 13 (default), 14, 15. In cross-make v0.8.2, 13 and 14 are both FreeBSD 14.5 and 15 is FreeBSD 15.2.

### NetBSD Build

NetBSD support is provided through pre-built cross-compilation toolchains:

```yaml
- name: Build for NetBSD
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: |
      x86_64-unknown-netbsd
      sparc64-unknown-netbsd
    toolchain: nightly   # required by the targets marked build-std
```

### MSVC Targets

`x86_64-pc-windows-msvc` and `aarch64-pc-windows-msvc` build with the native toolchain on a Windows host. On Linux and macOS hosts `cargo-cross` takes clang-cl, lld-link and llvm-ar from the clang toolchain of cross-make and downloads the MSVC CRT and the Windows SDK from Microsoft with [xwin](https://github.com/Jake-Shadle/xwin). The download happens once, into `msvc-sdk` under the cross-compiler directory; later builds use what is there, so delete the directory to download again.

The CRT and the SDK come under a Microsoft license. Before the first download `cargo-cross` gets it accepted, in this order:

- `--accept-license`, the `accept-license` input of the action, or the environment variable `ACCEPT_LICENSE=1` (also `XWIN_ACCEPT_LICENSE=1`): no prompt, no notice.
- A terminal without `CI` set: one prompt, answered with `y`. Any other answer stops the build and names the two ways to accept.
- Any other run, such as CI: no prompt, and one line in the log names the license and how to accept it explicitly.

```yaml
- name: Build for Windows ARM64 from Linux
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: |
      x86_64-pc-windows-msvc
      aarch64-pc-windows-msvc
    accept-license: true
```

C and C++ dependencies compile against the headers of the CRT and link its runtime; C++ code uses the C++ standard library of the CRT, so the executable needs the Visual C++ runtime on the target machine like any MSVC build. CMake-based dependencies build with the Ninja generator, so Ninja has to be on the `PATH` unless `--cmake-generator` names NMake: the cmake crate hands the platform of Visual Studio to every other generator, and those refuse it. The SDK holds the libraries of the release configuration alone, so CMake gives its C and C++ code the release runtime library in every profile, which is the one rustc links. Limits of this route: `i686-pc-windows-msvc` and `arm64ec-pc-windows-msvc` stay on the native toolchain, cross-make has no compiler-rt builtins for them; OpenMP does not link, as clang-cl asks for `libomp.lib`, which neither the toolchain nor the SDK has.

### Custom Rustflags

```yaml
- name: Build with custom rustflags
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: x86_64-unknown-linux-musl
    rustflags: "-C opt-level=3 -C codegen-units=1"
```

`cargo-cross` passes the rustflags of the toolchains next to those of the project: they reach rustc through `CARGO_TARGET_<target>_RUSTFLAGS`, which Cargo joins with the `target` entries of `.cargo/config.toml`. A `RUSTFLAGS` or `CARGO_ENCODED_RUSTFLAGS` variable in the environment keeps the first place, as Cargo has it, and Cargo then ignores the rustflags of its configuration files; `target.<triple>.rustflags` in the configuration keeps them together.

### Cross-Make Version

The toolchains come from [cross-make](https://github.com/zijiren233/cross-make) v0.8.2. Use `cross-make-version` to pin a version, so that a build keeps the same toolchains when the default moves on:

```yaml
# Pin the toolchain version
- name: Build with cross-make v0.8.2
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: x86_64-unknown-linux-musl
    cross-make-version: "v0.8.2"

# Leave empty for the default (v0.8.2)
- name: Build with default cross-make
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: x86_64-unknown-linux-musl
    # cross-make-version not specified - uses default v0.8.2
```

A version spreads its toolchains over one release per host platform and system (`v0.8.2-linux-x86_64-musl`, `v0.8.2-linux-x86_64-glibc-2.31`, `v0.8.2-darwin-aarch64-mingw`, ...) and puts the clang packages in the release of the version itself. Only v0.8.2 and later are available.

### Build Standard Library from Source

```yaml
# Build with default std crates
- name: Build with build-std (default)
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: x86_64-unknown-linux-musl
    build-std: true
    toolchain: nightly

# Build with specific crates
- name: Build with build-std (custom crates)
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: x86_64-unknown-linux-musl
    build-std: core,alloc
    toolchain: nightly
```

### Matrix Build

```yaml
jobs:
  build:
    strategy:
      matrix:
        target:
          - x86_64-unknown-linux-musl
          - aarch64-unknown-linux-musl
          - x86_64-pc-windows-gnu
          - x86_64-apple-darwin
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v3
      
      - name: Build
        uses: zijiren233/cargo-cross@v1
        with:
          command: build
          targets: ${{ matrix.target }}
          
      - name: Upload
        uses: actions/upload-artifact@v3
        with:
          name: ${{ matrix.target }}
          path: target/${{ matrix.target }}/release/*
```

### Test Across Multiple Targets

```yaml
- name: Test cross-platform
  uses: zijiren233/cargo-cross@v1
  with:
    command: test
    targets: |
      x86_64-unknown-linux-musl
      aarch64-unknown-linux-musl
```

`run`, `test` and `bench` execute the binaries of the target through an emulator: QEMU user-mode on Linux hosts, at the version of `qemu-version`; QEMU inside a Docker container on macOS hosts, in an `alpine` image for the musl targets and an `ubuntu` image for the others, so `docker` has to be on the machine; Wine for the Windows targets where it is installed; Rosetta for the x86_64 macOS targets on Apple Silicon machines. A target the processor of the host runs by itself, such as an ARM64 Linux target on an ARM64 Linux host or a simulator target of the architecture of the host on macOS, needs no emulator. Where none exists for the host and the target, `cargo-cross` says so before cargo tries to start the binary.

### Check Code Quality

```yaml
- name: Check code
  uses: zijiren233/cargo-cross@v1
  with:
    command: check
    targets: x86_64-unknown-linux-musl
    all-features: true
```

### Use Nightly Toolchain

```yaml
- name: Build with nightly
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: x86_64-unknown-linux-musl
    toolchain: nightly
```

### Reproducible Builds with CARGO_TRIM_PATHS

```yaml
- name: Build with reproducible paths
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: x86_64-unknown-linux-musl
    cargo-trim-paths: all
```

### Build without Metadata Embedding

```yaml
- name: Build without embedding metadata
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: x86_64-unknown-linux-musl
    no-embed-metadata: true
    toolchain: nightly
```

### Build with RUSTC_BOOTSTRAP

The RUSTC_BOOTSTRAP environment variable tells rustc to act as if it is a nightly compiler, allowing use of `#![feature(...)]` attributes and `-Z` flags even on the stable release channel.

```yaml
# Enable nightly features for all crates
- name: Build with nightly features on stable
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: x86_64-unknown-linux-musl
    rustc-bootstrap: "1"

# Enable nightly features for specific crate
- name: Build with nightly features for specific crate
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: x86_64-unknown-linux-musl
    rustc-bootstrap: "my_crate_name"

# Force stable behavior even on nightly
- name: Build with stable behavior on nightly
  uses: zijiren233/cargo-cross@v1
  with:
    command: build
    targets: x86_64-unknown-linux-musl
    toolchain: nightly
    rustc-bootstrap: "-1"
```

## Toolchain Versions

This action uses the following toolchain versions from [cross-make](https://github.com/zijiren233/cross-make) v0.8.2 by default. You can specify a different version using the `cross-make-version` parameter:

### Core Components

| Component | Version |
|-----------|---------|
| GCC | 16.2.0 |
| Binutils | 2.47 |
| GMP | 6.3.0 |
| MPC | 1.4.1 |
| MPFR | 4.2.2 |
| ISL | 0.28 |
| Zstd | 1.6.0 |

### Platform-Specific

| Platform | C Library / SDK | Version |
|----------|-----------------|---------|
| Linux musl | musl | 1.2.6 |
| Linux GNU | glibc | 2.28 (default; higher for a few architectures), 2.17 and 2.27-2.44 available |
| Linux | Linux Headers | 6.12.122 |
| Windows | MinGW-w64 | v14.0.0 |
| FreeBSD 13 | FreeBSD | 14.5 |
| FreeBSD 14 | FreeBSD | 14.5 |
| FreeBSD 15 | FreeBSD | 15.2 |
| NetBSD | NetBSD | 11.1 |
| NetBSD | NetBSD | 10.1 |
| macOS | macOS SDK | 26.5 (default), 14 to 27.2 available on Linux hosts |
| iOS | iPhone SDK | 26.5 (default), 17.0 to 27.2 available on Linux hosts |
| Android | NDK | r30 LTS (default), older releases by name such as r27d |

### Supported Glibc Versions

For GNU libc targets, use `glibc-version` parameter to select:

| Version | Compatible With |
|---------|-----------------|
| 2.17 | CentOS 7, RHEL 7 |
| 2.27 | Ubuntu 18.04 |
| 2.28 | Debian 10, RHEL 8 |
| 2.31 | Ubuntu 20.04, Debian 11 |
| 2.34 | RHEL 9, Ubuntu 22.04 |
| 2.35 | Ubuntu 22.04 |
| 2.36 | Debian 12 |
| 2.38 | Ubuntu 24.04 |
| 2.39-2.44 | Latest distributions |

### Supported iPhone SDK Versions

For iOS targets, use `iphone-sdk-version` parameter to select the SDK version. On non-macOS hosts, only the following bundled versions are available:

| Version | Notes |
|---------|-------|
| 17.0 | iOS 17.0 SDK |
| 17.2 | iOS 17.2 SDK |
| 17.4 | iOS 17.4 SDK |
| 17.5 | iOS 17.5 SDK |
| 18.0 | iOS 18.0 SDK |
| 18.1 | iOS 18.1 SDK |
| 18.2 | iOS 18.2 SDK |
| 18.4 | iOS 18.4 SDK |
| 18.5 | iOS 18.5 SDK |
| 26.0 | iOS 26.0 SDK |
| 26.1 | iOS 26.1 SDK |
| 26.2 | iOS 26.2 SDK |
| 26.4 | iOS 26.4 SDK |
| 26.5 | iOS 26.5 SDK (default) |
| 27.0 | iOS 27.0 SDK |
| 27.1 | iOS 27.1 SDK |
| 27.2 | iOS 27.2 SDK |

The 17.x SDKs come from cctools-port v0.1.10, the others from v0.1.11.

On macOS, any SDK version installed via Xcode can be used. If the specified version is not found, the system default SDK will be used with a warning.

### Supported macOS SDK Versions

For macOS (Darwin) targets, use `macos-sdk-version` parameter to select the SDK version. On non-macOS hosts, only the following bundled versions are available:

| Version | Notes |
|---------|-------|
| 14.0 | macOS 14.0 (Sonoma) SDK |
| 14.2 | macOS 14.2 SDK |
| 14.4 | macOS 14.4 SDK |
| 14.5 | macOS 14.5 SDK |
| 15.0 | macOS 15.0 (Sequoia) SDK |
| 15.1 | macOS 15.1 SDK |
| 15.2 | macOS 15.2 SDK |
| 15.4 | macOS 15.4 SDK |
| 15.5 | macOS 15.5 SDK |
| 26.0 | macOS 26.0 SDK |
| 26.1 | macOS 26.1 SDK |
| 26.2 | macOS 26.2 SDK |
| 26.4 | macOS 26.4 SDK |
| 26.5 | macOS 26.5 SDK (default) |
| 27.0 | macOS 27.0 SDK |
| 27.2 | macOS 27.2 SDK |

The 14.x SDKs and the aliases 15 and 26 come from osxcross v0.2.8, the others from v0.2.9.

On macOS, any SDK version installed via Xcode can be used.

### Supported FreeBSD Versions

For FreeBSD targets, use `freebsd-version` parameter to select the FreeBSD version:

| Version | Notes |
|---------|-------|
| 13 | FreeBSD 14.5 (default) |
| 14 | FreeBSD 14.5 |
| 15 | FreeBSD 15.2 |

## How It Works

1. **Command Detection**: The action detects the requested command (build, test, or check)
2. **Target Detection**: The action detects the requested target platforms
3. **Toolchain Setup**: Automatically downloads and configures the necessary cross-compilation toolchains
4. **Environment Configuration**: Sets up the correct environment variables for cross-compilation
5. **Command Execution**: Runs the specified cargo command with the appropriate flags and configuration
6. **Artifact Output**: Built binaries and libraries are placed in `target/{target}/{profile}/` directories following Cargo's standard structure

## Troubleshooting

### Build fails with "linker not found"

Make sure you're running on a supported host OS. Linux hosts support the most targets. For macOS and Windows targets, you may need to run on the respective OS runners.

### Binary is too large

Use `profile: release` and ensure stripping is enabled (default). Note that:

- **musl targets** usually produce statically linked binaries by default (varies by target), which are larger but completely self-contained
- **GNU targets** produce dynamically linked binaries by default, which are smaller but require system libraries
- You can explicitly configure the linking behavior using the `crt-static` parameter

### Android build fails

Ensure you have enough disk space for the Android NDK download. You can also try a different NDK version with the `ndk-version` input.

## Contributing

Contributions are welcome! Please feel free to submit a Pull Request.

## License

This project is licensed under the MIT License - see the [LICENSE](LICENSE) file for details.

## Credits

This action uses cross-compilation toolchains from:

- [cross-make](https://github.com/zijiren233/cross-make) for Linux/Windows/FreeBSD/NetBSD targets
- [osxcross](https://github.com/zijiren233/osxcross) for macOS targets
- [cctools-port](https://github.com/zijiren233/cctools-port) for ios targets
- Android NDK for Android targets
