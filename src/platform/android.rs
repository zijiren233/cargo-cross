//! Android NDK cross-compilation setup

use crate::cli::Args;
use crate::color;
use crate::config::{Arch, HostPlatform, TargetConfig};
use crate::download::download_and_extract;
use crate::env::CrossEnv;
use crate::error::{CrossError, Result};
use crate::platform::{roots_of_the_user_lines, setup_cmake, to_cmake_path};
use std::path::{Path, PathBuf};
use tokio::fs;

/// Setup Android cross-compilation environment
pub async fn setup(
    target_config: &TargetConfig,
    args: &Args,
    host: &HostPlatform,
) -> Result<CrossEnv> {
    let arch = target_config.arch;
    let rust_target = target_config.target;

    let ndk_dir = args
        .cross_compiler_dir
        .join(format!("android-ndk-{}-{}", host.os, args.ndk_version));

    // Use nested joins to ensure native path separators on Windows
    let prebuilt_dir = ndk_dir.join("toolchains").join("llvm").join("prebuilt");

    // Download NDK if not present
    if !ndk_dir.exists() {
        let ndk_url = format!(
            "https://dl.google.com/android/repository/android-ndk-{}-{}.zip",
            args.ndk_version, host.os
        );

        download_and_extract(
            &ndk_url,
            &ndk_dir,
            Some(crate::download::ArchiveFormat::Zip),
            args.github_proxy.as_deref(),
        )
        .await?;

        // Move contents from nested directory if present
        let nested_dir = ndk_dir.join(format!("android-ndk-{}", args.ndk_version));
        if nested_dir.exists() {
            // Move all contents from nested directory to ndk_dir
            let mut entries = fs::read_dir(&nested_dir).await?;
            while let Some(entry) = entries.next_entry().await? {
                let dest = ndk_dir.join(entry.file_name());
                fs::rename(entry.path(), &dest).await?;
            }
            fs::remove_dir(&nested_dir).await.ok();
        }
    }

    // Detect available prebuilt directory after download
    let clang_base_dir = find_prebuilt_bin_dir(&prebuilt_dir, host).await?;

    // The compilers of the NDK take their name from the target and from the
    // lowest API level the code runs on
    let Some(compilers) = compilers_for(arch, args.android_api, &clang_base_dir) else {
        return Err(CrossError::UnsupportedArchitecture {
            arch: arch.as_str().to_string(),
            os: "android".to_string(),
        });
    };
    let Compilers {
        prefix: clang_prefix,
        abi: android_abi,
        api,
    } = compilers;

    let mut env = CrossEnv::new();

    // Set compiler paths. On Windows the NDK names the compilers for a
    // target with an extension: an .exe, which the releases up to r27 have
    // next to a .cmd wrapper that r28 dropped
    let clang_ext = if host.is_windows() {
        let program = clang_base_dir.join(format!("{clang_prefix}-clang.exe"));
        if program.exists() {
            ".exe"
        } else {
            ".cmd"
        }
    } else {
        ""
    };
    env.set_cc(format!("{clang_prefix}-clang{clang_ext}"));
    env.set_cxx(format!("{clang_prefix}-clang++{clang_ext}"));
    let tool_ext = if host.is_windows() { ".exe" } else { "" };
    env.set_ar(format!("llvm-ar{tool_ext}"));
    env.set_ranlib(format!("llvm-ranlib{tool_ext}"));
    env.set_linker(format!("{clang_prefix}-clang{clang_ext}"));
    env.add_path(&clang_base_dir);

    // The segments of the binary start at a multiple of the page size of the
    // device, 4 KB by default in an NDK before r28: a device with pages of
    // 16 KB, as Android 15 runs on, does not load such a binary
    env.add_link_arg("-Wl,-z,max-page-size=16384");
    env.add_link_arg("-Wl,-z,common-page-size=16384");

    // Create wrapper toolchain file for cmake
    // Use nested joins to ensure native path separators on Windows
    let wrapper_toolchain_dir = ndk_dir.join("build").join("cmake").join("wrappers");
    let wrapper_toolchain_file =
        wrapper_toolchain_dir.join(format!("android-{android_abi}-{api}.cmake"));
    let ndk_toolchain_file = ndk_dir
        .join("build")
        .join("cmake")
        .join("android.toolchain.cmake");

    // The toolchain file of the NDK stands behind the wrapper that names the
    // target. The wrapper is written again when its content is not what this
    // version writes: a directory of toolchains kept from an earlier version
    // holds the wrapper of that one
    let toolchain_content =
        android_toolchain_wrapper(&ndk_dir, &ndk_toolchain_file, android_abi, api);
    let current = match fs::read_to_string(&wrapper_toolchain_file).await {
        Ok(content) => Some(content),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(source) => {
            return Err(CrossError::IoError {
                message: format!(
                    "Failed to read the Android toolchain wrapper at {}",
                    wrapper_toolchain_file.display()
                ),
                source,
            })
        }
    };
    if current.as_deref() != Some(toolchain_content.as_str()) {
        fs::create_dir_all(&wrapper_toolchain_dir).await?;
        fs::write(&wrapper_toolchain_file, toolchain_content).await?;
    }

    // Use the Android wrapper toolchain file for CMake-based builds.
    // This is exported later as a target-specific CMAKE_TOOLCHAIN_FILE_<target>.
    env.set_custom_cmake_toolchain(&wrapper_toolchain_file);

    // Setup CMake generator (auto-detect on Windows, use specified on any platform)
    setup_cmake(
        &mut env,
        args.cmake_generator.as_deref(),
        host.is_windows(),
        false,
    );

    // Set LIBCLANG_PATH for bindgen
    let ndk_llvm_base = clang_base_dir.parent().unwrap_or(&clang_base_dir);
    let libclang_name = if host.is_windows() {
        "libclang.dll"
    } else {
        "libclang.so"
    };

    // Check common library directories for libclang
    let lib_candidates = [
        ndk_llvm_base.join("lib"),
        ndk_llvm_base.join("lib64"),
        ndk_llvm_base.join("musl").join("lib"),
    ];
    for libclang_path in &lib_candidates {
        if libclang_path.join(libclang_name).exists() {
            env.set_env("LIBCLANG_PATH", libclang_path.display().to_string());
            break;
        }
    }

    // The headers of the target for bindgen, found the way the compiler
    // wrappers of the NDK find them: by the target and its sysroot
    let sysroot = ndk_llvm_base.join("sysroot");
    if sysroot.exists() {
        env.set_bindgen_args(
            rust_target,
            [
                format!("--target={clang_prefix}"),
                format!("--sysroot={}", to_cmake_path(&sysroot)),
            ],
        );
    }

    // No runner is set up for these targets: the binaries need a device or
    // an emulator, as those of iOS do
    crate::runner::warn_without_runner(
        &env,
        args,
        rust_target,
        "they need a device or an emulator",
    );

    color::log_success(&format!(
        "Configured Android toolchain for {}",
        color::yellow(rust_target)
    ));

    Ok(env)
}

/// The toolchain file of the NDK, behind the variables that name the target.
/// The toolchain of the NDK keeps the search of CMake to its roots, so the
/// search paths the user names join them, as in the toolchain file
/// cargo-cross writes for the other targets.
fn android_toolchain_wrapper(
    ndk_dir: &Path,
    ndk_toolchain_file: &Path,
    android_abi: &str,
    api: u32,
) -> String {
    let mut lines = vec![
        "# Auto-generated Android toolchain wrapper".to_string(),
        format!("set(ANDROID_ABI \"{android_abi}\")"),
        format!("set(ANDROID_PLATFORM \"android-{api}\")"),
        format!("set(ANDROID_NDK \"{}\")", to_cmake_path(ndk_dir)),
        format!("include(\"{}\")", to_cmake_path(ndk_toolchain_file)),
    ];
    lines.extend(roots_of_the_user_lines());
    let mut content = lines.join("\n");
    content.push('\n');
    content
}

/// The compilers of the NDK for a target
struct Compilers {
    /// The name of the compilers without `-clang`: the target and its API level
    prefix: String,
    /// The ABI of the target, as the NDK names it
    abi: &'static str,
    /// The API level in the name: the one given, or the first one of the target
    api: u32,
}

/// The compilers of the NDK for a target and the API level the code is built
/// for. An API level below the first one of the target takes that one, and one
/// the NDK has no wrapper for takes the next one it has: RISC-V has a single
/// wrapper, at API 35 up to r29 and at API 37 from r30 on.
fn compilers_for(arch: Arch, api: u32, clang_base_dir: &Path) -> Option<Compilers> {
    // The target as the compilers are named by it, its first API level, and its ABI
    let (target, first_api, abi) = match arch {
        Arch::Armv7 => ("armv7a-linux-androideabi", 21, "armeabi-v7a"),
        Arch::Aarch64 => ("aarch64-linux-android", 21, "arm64-v8a"),
        Arch::I686 => ("i686-linux-android", 21, "x86"),
        Arch::X86_64 => ("x86_64-linux-android", 21, "x86_64"),
        Arch::Riscv64 => ("riscv64-linux-android", 35, "riscv64"),
        _ => return None,
    };
    let wanted = api.max(first_api);
    let level = (wanted..=wanted + 16)
        .find(|level| has_wrapper(clang_base_dir, &format!("{target}{level}-clang")))
        .unwrap_or(wanted);
    Some(Compilers {
        prefix: format!("{target}{level}"),
        abi,
        api: level,
    })
}

/// Whether the NDK has the compiler wrapper of this name: as it is, or with
/// the extension Windows gives it
fn has_wrapper(clang_base_dir: &Path, wrapper: &str) -> bool {
    ["", ".exe", ".cmd"]
        .iter()
        .any(|ext| clang_base_dir.join(format!("{wrapper}{ext}")).exists())
}

/// Find the prebuilt bin directory in the NDK
/// Tries multiple possible directory names for cross-platform compatibility
async fn find_prebuilt_bin_dir(prebuilt_dir: &PathBuf, host: &HostPlatform) -> Result<PathBuf> {
    // Possible prebuilt directory names in order of preference
    let candidates = if host.os == "darwin" {
        // macOS: try arch-specific first, then generic
        vec![
            format!("darwin-{}", host.arch), // darwin-aarch64 or darwin-x86_64
            "darwin-x86_64".to_string(),     // Rosetta fallback for ARM Mac
            "darwin".to_string(),            // Generic (some NDK versions)
        ]
    } else {
        // Linux/Windows: typically os-x86_64
        vec![
            format!("{}-{}", host.os, host.arch),
            format!("{}-x86_64", host.os),
        ]
    };

    for candidate in &candidates {
        let bin_dir = prebuilt_dir.join(candidate).join("bin");
        if bin_dir.exists() {
            return Ok(bin_dir);
        }
    }

    // If no known directory found, try to find any directory in prebuilt
    if prebuilt_dir.exists() {
        let mut entries = fs::read_dir(prebuilt_dir).await?;
        while let Some(entry) = entries.next_entry().await? {
            let bin_dir = entry.path().join("bin");
            if bin_dir.exists() {
                return Ok(bin_dir);
            }
        }
    }

    Err(CrossError::CompilerNotFound {
        path: prebuilt_dir.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_the_toolchain_wrapper_lets_the_prefixes_of_the_user_join_the_roots() {
        let content = android_toolchain_wrapper(
            Path::new("/ndk"),
            Path::new("/ndk/build/cmake/android.toolchain.cmake"),
            "arm64-v8a",
            24,
        );
        assert!(content.starts_with(concat!(
            "# Auto-generated Android toolchain wrapper\n",
            "set(ANDROID_ABI \"arm64-v8a\")\n",
            "set(ANDROID_PLATFORM \"android-24\")\n",
            "set(ANDROID_NDK \"/ndk\")\n",
            "include(\"/ndk/build/cmake/android.toolchain.cmake\")\n",
        )));
        // Behind the toolchain of the NDK, which sets the roots and keeps the
        // search to them
        let include = content.find("include(").unwrap();
        let roots = content.find("string(APPEND CMAKE_FIND_ROOT_PATH").unwrap();
        assert!(include < roots, "{content}");
        assert!(content.contains(
            "foreach(_cargo_cross_paths CMAKE_PREFIX_PATH CMAKE_INCLUDE_PATH CMAKE_LIBRARY_PATH)"
        ));
    }
    #[test]
    fn test_the_compilers_are_named_by_the_target_and_its_api_level() {
        let dir =
            std::env::temp_dir().join(format!("cargo-cross-ndk-wrappers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let wrappers = |ndk: &str, wrapper: &str| {
            let path = dir.join(ndk);
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(path.join(wrapper), "").unwrap();
            path
        };
        // The wrapper of RISC-V sits at one level only, which r30 moved; the
        // one of aarch64 is there for a level between others, without its own
        let r29 = wrappers("r29", "riscv64-linux-android35-clang");
        let r30 = wrappers("r30", "riscv64-linux-android37-clang.cmd");
        let r30 = {
            let path = wrappers("r30", "aarch64-linux-android29-clang.cmd");
            assert_eq!(path, r30);
            path
        };

        let compilers = compilers_for(Arch::Aarch64, 29, &r30).unwrap();
        assert_eq!(compilers.prefix, "aarch64-linux-android29");
        assert_eq!(compilers.abi, "arm64-v8a");
        assert_eq!(compilers.api, 29);

        let compilers = compilers_for(Arch::Armv7, 24, &r30).unwrap();
        assert_eq!(compilers.prefix, "armv7a-linux-androideabi24");
        assert_eq!(compilers.abi, "armeabi-v7a");
        for (arch, abi) in [
            (Arch::I686, "x86"),
            (Arch::X86_64, "x86_64"),
            (Arch::Aarch64, "arm64-v8a"),
        ] {
            assert_eq!(compilers_for(arch, 24, &r30).unwrap().abi, abi);
        }

        // A level below the first one of the target takes that one, and a level
        // without a wrapper of its own the next one that has
        let compilers = compilers_for(Arch::Riscv64, 24, &r29).unwrap();
        assert_eq!(compilers.prefix, "riscv64-linux-android35");
        assert_eq!(compilers.api, 35);
        for api in [24, 36] {
            assert_eq!(
                compilers_for(Arch::Riscv64, api, &r30).unwrap().prefix,
                "riscv64-linux-android37"
            );
        }
        assert!(compilers_for(Arch::S390x, 24, &r30).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
