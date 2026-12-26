//! Windows cross-compilation setup (MinGW-w64 for GNU, clang for the LLVM and
//! MSVC targets, native for MSVC on Windows)

use crate::cli::Args;
use crate::color;
use crate::config::{Arch, HostPlatform, Libc, TargetConfig};
use crate::env::{set_gcc_lib_paths, setup_sysroot_env, CrossEnv};
use crate::error::{CrossError, Result};
use crate::platform::{
    link_lib_archiver, link_static_cxx_runtime, link_target_tools, setup_cmake,
    setup_cross_compile_prefix, setup_generic_cmake_toolchain, should_setup_runner, to_cmake_path,
};
use crate::runner;
use std::path::{Path, PathBuf};

/// Setup Windows cross-compilation environment
///
/// - MSVC targets on Windows host: use native MSVC toolchain (skip setup)
/// - MSVC targets on other hosts: clang-cl and lld-link from the clang
///   toolchain of cross-make, with the MSVC CRT and Windows SDK from xwin
/// - LLVM targets (any host): use the clang toolchain of cross-make
/// - GNU targets (any host): use MinGW-w64 from cross-make
pub async fn setup(
    target_config: &TargetConfig,
    args: &Args,
    host: &HostPlatform,
) -> Result<CrossEnv> {
    let rust_target = target_config.target;

    if target_config.libc == Some(Libc::Msvc) {
        if host.is_windows() {
            color::log_success(&format!(
                "Using native MSVC toolchain for {}",
                color::yellow(rust_target)
            ));
            return Ok(CrossEnv::new());
        }
        return setup_msvc(target_config, args, host).await;
    }

    if target_config.libc == Some(Libc::Gnullvm) {
        return setup_gnullvm(target_config, args, host).await;
    }

    // GNU targets require MinGW-w64 toolchain
    setup_mingw(target_config, args, host).await
}

/// Setup an MSVC target on a host that is not Windows: clang-cl, lld-link
/// and llvm-ar from the clang toolchain of cross-make compile and link
/// against the MSVC CRT and the Windows SDK, which xwin downloads from
/// Microsoft into the directory of the cross compilers
async fn setup_msvc(
    target_config: &TargetConfig,
    args: &Args,
    host: &HostPlatform,
) -> Result<CrossEnv> {
    let rust_target = target_config.target;

    // cross-make has the compiler-rt builtins for these two targets only
    let (triple, arch) = match target_config.arch {
        Arch::X86_64 => ("x86_64-pc-windows-msvc", "x86_64"),
        Arch::Aarch64 => ("aarch64-pc-windows-msvc", "aarch64"),
        arch => {
            return Err(CrossError::UnsupportedArchitecture {
                arch: arch.as_str().to_string(),
                os: "windows-msvc".to_string(),
            });
        }
    };

    let toolchain_dir = super::clang::setup(args, host).await?;
    super::msvc_sdk::setup(args).await?;

    let mut env = CrossEnv::new();
    let exe_ext = if host.is_windows() { ".exe" } else { "" };
    let llvm_bin = toolchain_dir.join("clang").join("bin");

    env.set_cc(
        llvm_bin
            .join(format!("clang-cl{exe_ext}"))
            .display()
            .to_string(),
    );
    env.set_cxx(
        llvm_bin
            .join(format!("clang-cl{exe_ext}"))
            .display()
            .to_string(),
    );
    env.set_ar(
        llvm_bin
            .join(format!("llvm-ar{exe_ext}"))
            .display()
            .to_string(),
    );
    // CMake archives with the command line of lib, which llvm-ar takes under
    // the name of llvm-lib
    if let Some(lib) = link_lib_archiver(&toolchain_dir, &llvm_bin, exe_ext).await {
        env.set_cmake_ar(lib);
    }
    env.set_ranlib(
        llvm_bin
            .join(format!("llvm-ranlib{exe_ext}"))
            .display()
            .to_string(),
    );
    env.set_linker(
        llvm_bin
            .join(format!("lld-link{exe_ext}"))
            .display()
            .to_string(),
    );
    // Let build scripts find llvm-rc and llvm-ml
    env.add_path(&llvm_bin);

    // The headers of the CRT and of the SDK, and the target
    let splat = super::msvc_sdk::splat_dir(args);
    let mut flags = vec![format!("--target={triple}")];
    flags.extend(include_flags(&splat));
    for flag in &flags {
        env.add_cflag(flag.clone());
        env.add_cxxflag(flag.clone());
    }
    // bindgen has to find the same headers
    env.set_bindgen_args(rust_target, flags);

    // So has the resource compiler. llvm-rc takes the directories neither
    // from CFLAGS nor from the arguments a build script gives clang: it reads
    // INCLUDE, and winresource passes it the manifest directory alone. A
    // build script that reads RCFLAGS gets the directories there too.
    let include_dirs: Vec<PathBuf> = SDK_INCLUDES
        .iter()
        .map(|include| splat.join(include))
        .collect();
    env.set_default_env("INCLUDE", join_env_paths(&include_dirs));
    env.set_default_env(
        "RCFLAGS",
        include_dirs
            .iter()
            .map(|dir| format!("/I{}", dir.display()))
            .collect::<Vec<_>>()
            .join(" "),
    );

    // The C++ runtime is the one of the CRT
    env.set_env(
        format!("CXXSTDLIB_{}", rust_target.replace('-', "_")),
        "msvcprt",
    );

    // The libraries of the CRT and of the SDK
    for lib in [
        format!("crt/lib/{arch}"),
        format!("sdk/lib/ucrt/{arch}"),
        format!("sdk/lib/um/{arch}"),
    ] {
        let path = splat.join(lib);
        env.add_link_arg(format!("/LIBPATH:{}", path.display()));
        // CMake links with the paths of the toolchain file alone
        env.add_cmake_link_flag(format!("/libpath:\"{}\"", to_cmake_path(&path)));
    }
    // The SDK has the libraries of the release configuration alone, and CMake
    // tests its compiler in the debug one by default
    env.set_cmake_try_compile_configuration("Release");
    // rustc links the runtime library of a release in every profile, and the
    // C code takes the same one
    env.set_cmake_msvc_runtime_library("MultiThreadedDLL");
    // clang-cl compiles C++ without exceptions unless told otherwise
    env.add_cmake_cxx_flag("/EHsc");

    // The cmake crate hands the platform of Visual Studio to every generator
    // but Ninja, and looks for an installation of it unless one is named
    setup_cmake(
        &mut env,
        args.cmake_generator.as_deref(),
        host.is_windows(),
        true,
    );
    setup_generic_cmake_toolchain(&mut env);

    // Setup Wine runner for cross-compiled Windows binaries (only on non-Windows hosts)
    if !host.is_windows() && should_setup_runner(args) {
        runner::setup_wine_runner(&mut env, target_config.arch, rust_target, host, args);
    }

    color::log_success(&format!(
        "Configured MSVC toolchain for {}",
        color::yellow(rust_target)
    ));

    Ok(env)
}

/// The directories of the headers in a splat of the SDK: clang-cl, bindgen
/// and the resource compiler all need them
const SDK_INCLUDES: [&str; 4] = [
    "crt/include",
    "sdk/include/ucrt",
    "sdk/include/um",
    "sdk/include/shared",
];

/// The headers of the CRT and of the SDK as flags for both drivers of clang:
/// clang-cl, which the cc crate runs, and clang, which some build scripts
/// choose for aarch64-pc-windows-msvc as ring does. `/imsvc` and `-isystem`
/// are each understood by one driver only, `-Xclang` by both. Each argument
/// is an entry of its own, and the directories are written with forward
/// slashes, which the tools of Windows take as well: a backslash is an
/// escape to the readers of the flags that split them the way a shell does,
/// and starts an escape sequence in a file of CMake.
fn include_flags(splat: &Path) -> Vec<String> {
    let mut flags = Vec::new();
    for include in SDK_INCLUDES {
        flags.extend(
            [
                "-Xclang",
                "-internal-isystem",
                "-Xclang",
                to_cmake_path(&splat.join(include)).as_str(),
            ]
            .map(String::from),
        );
    }
    flags
}

/// The directories separated the way the INCLUDE of Windows is written
fn join_env_paths(dirs: &[PathBuf]) -> String {
    dirs.iter()
        .map(|dir| dir.display().to_string())
        .collect::<Vec<_>>()
        .join(";")
}

/// Setup the clang toolchain of cross-make for a Windows LLVM target; the
/// toolchain brings the CRT, winpthreads and the LLVM C++ runtime for the
/// mingw targets, so no SDK is needed
async fn setup_gnullvm(
    target_config: &TargetConfig,
    args: &Args,
    host: &HostPlatform,
) -> Result<CrossEnv> {
    let arch = target_config.arch;
    let rust_target = target_config.target;

    // Validate architecture for the LLVM targets
    if !matches!(arch, Arch::X86_64 | Arch::Aarch64) {
        return Err(CrossError::UnsupportedArchitecture {
            arch: arch.as_str().to_string(),
            os: "windows-gnullvm".to_string(),
        });
    }

    let toolchain_dir = super::clang::setup(args, host).await?;

    let mut env = CrossEnv::new();

    // The driver and the llvm tools under the name of the mingw target; the
    // driver reads the configuration of the target next to the real binary
    let bin_prefix = format!("{}-w64-mingw32", arch.as_str());
    let exe_ext = if host.is_windows() { ".exe" } else { "" };
    let clang = format!("{bin_prefix}-clang{exe_ext}");

    env.set_cc(&clang);
    env.set_cxx(format!("{bin_prefix}-clang++{exe_ext}"));
    env.set_ar(format!("{bin_prefix}-ar{exe_ext}"));
    env.set_ranlib(format!("{bin_prefix}-ranlib{exe_ext}"));
    env.set_linker(&clang);
    env.add_path(toolchain_dir.join("bin"));
    env.add_path(toolchain_dir.join("clang").join("bin"));

    // Set COMPILER_PATH for cc crate
    let bin_dir = toolchain_dir.join("bin");
    env.set_env("COMPILER_PATH", bin_dir.display().to_string());

    // The C++ runtime of the toolchain is libc++
    env.set_env(
        format!("CXXSTDLIB_{}", rust_target.replace('-', "_")),
        "c++",
    );

    // libclang rejects the triple of a gnullvm target, which bindgen hands it
    // as it finds no other: clang knows the target under the name of mingw,
    // whose headers the toolchain keeps next to the libraries
    env.set_bindgen_args(
        rust_target,
        [
            format!("--target={bin_prefix}"),
            format!(
                "-isystem{}",
                to_cmake_path(&toolchain_dir.join(&bin_prefix).join("include"))
            ),
        ],
    );

    // The configuration of the target stands under the name of the toolchain,
    // x86_64-w64-mingw32, which clang normalizes to x86_64-w64-windows-gnu.
    // On a host of Windows the cc crate gives the driver the target as rustc
    // spells it, x86_64-pc-windows-gnu, and a build script hands that on to
    // CMake; the driver then looks for the configuration file of that target,
    // which the toolchain does not have: the headers of libc++, the runtime
    // libraries and the builtins are not found. The target of the toolchain
    // comes last there, where it wins. On the other hosts the cc crate leaves
    // the target to the name of the compiler.
    if host.is_windows() {
        target_of_the_toolchain_last(&mut env, &bin_prefix);
    }

    // Set CROSS_COMPILE prefix for cc crate and other build systems
    setup_cross_compile_prefix(&mut env, &bin_prefix);

    // Setup CMake generator (auto-detect on Windows, use specified on any platform)
    setup_cmake(
        &mut env,
        args.cmake_generator.as_deref(),
        host.is_windows(),
        false,
    );
    setup_generic_cmake_toolchain(&mut env);

    // Setup Wine runner for cross-compiled Windows binaries (only on non-Windows hosts)
    if !host.is_windows() && should_setup_runner(args) {
        runner::setup_wine_runner(&mut env, target_config.arch, rust_target, host, args);
    }

    color::log_success(&format!(
        "Configured LLVM toolchain for {}",
        color::yellow(rust_target)
    ));

    Ok(env)
}

/// The target as the toolchain names it, behind the target the cc crate gives
/// the driver on a host of Windows: in the flags of the cc crate, which puts
/// the ones from the environment behind its own, and in the toolchain file of
/// CMake, behind the flags a build script hands over. The driver takes the
/// last target, and finds the configuration file of the toolchain under it.
fn target_of_the_toolchain_last(env: &mut CrossEnv, bin_prefix: &str) {
    let target = format!("--target={bin_prefix}");
    env.add_cflag(target.clone());
    env.add_cxxflag(target.clone());
    env.add_cmake_last_flag(target);
}

/// Setup MinGW-w64 toolchain for GNU targets
async fn setup_mingw(
    target_config: &TargetConfig,
    args: &Args,
    host: &HostPlatform,
) -> Result<CrossEnv> {
    let arch = target_config.arch;
    let rust_target = target_config.target;

    // Validate architecture for MinGW
    if !matches!(arch, Arch::I686 | Arch::X86_64) {
        return Err(CrossError::UnsupportedArchitecture {
            arch: arch.as_str().to_string(),
            os: "windows-gnu".to_string(),
        });
    }

    // Setup MinGW-w64 toolchain (required even on Windows for GNU targets)
    let bin_prefix = format!("{}-w64-mingw32", arch.as_str());
    let cross_compiler_name = format!("{bin_prefix}-cross");
    let compiler_dir = args.cross_compiler_dir.join(format!(
        "{}-{}",
        cross_compiler_name, args.cross_make_version
    ));

    // Determine executable extension and gcc name based on host
    let exe_ext = if host.is_windows() { ".exe" } else { "" };
    let gcc_name = format!("{bin_prefix}-gcc{exe_ext}");

    // Download compiler if not present
    let gcc_path = compiler_dir.join("bin").join(&gcc_name);
    if !gcc_path.exists() {
        crate::cross_make::download_toolchain(args, host, &cross_compiler_name, &compiler_dir)
            .await?;
    }

    let mut env = CrossEnv::new();
    let bin_dir = compiler_dir.join("bin");

    env.set_cc(&gcc_name);
    env.set_cxx(format!("{bin_prefix}-g++{exe_ext}"));
    env.set_ar(format!("{bin_prefix}-ar{exe_ext}"));
    env.set_ranlib(format!("{bin_prefix}-ranlib{exe_ext}"));
    env.set_linker(&gcc_name);
    env.add_path(&bin_dir);

    // The tools under the name of the target as well, for the build systems
    // that look them up that way
    if let Some(target_bin) = link_target_tools(&compiler_dir, &bin_prefix, rust_target).await {
        env.add_path(target_bin);
    }

    // The C++ runtime becomes part of the binary, so the directory with its
    // static copy comes before the directories of the toolchain
    if let Some(target_lib) = link_static_cxx_runtime(&compiler_dir, &bin_prefix).await {
        env.add_library_search(target_lib);
    }

    // Add library search paths from gcc to rustc
    set_gcc_lib_paths(&mut env, &compiler_dir, &bin_prefix);

    // Set BINDGEN_EXTRA_CLANG_ARGS for cross-compilation
    setup_sysroot_env(&mut env, &compiler_dir, &bin_prefix, rust_target);

    // Set CROSS_COMPILE prefix for cc crate and other build systems
    setup_cross_compile_prefix(&mut env, &bin_prefix);

    // Setup CMake generator (auto-detect on Windows, use specified on any platform)
    setup_cmake(
        &mut env,
        args.cmake_generator.as_deref(),
        host.is_windows(),
        false,
    );
    setup_generic_cmake_toolchain(&mut env);

    // Setup Wine runner for cross-compiled Windows binaries (only on non-Windows hosts)
    if !host.is_windows() && should_setup_runner(args) {
        runner::setup_wine_runner(&mut env, target_config.arch, rust_target, host, args);
    }

    color::log_success(&format!(
        "Configured MinGW-w64 toolchain for {}",
        color::yellow(rust_target)
    ));

    Ok(env)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_include_flags_of_the_msvc_targets() {
        let splat = Path::new("/cross-compilers/msvc-sdk/splat");
        // The directories are written with forward slashes
        let dir = |path: &str| to_cmake_path(&splat.join(path));
        assert_eq!(
            include_flags(splat),
            [
                "-Xclang",
                "-internal-isystem",
                "-Xclang",
                dir("crt/include").as_str(),
                "-Xclang",
                "-internal-isystem",
                "-Xclang",
                dir("sdk/include/ucrt").as_str(),
                "-Xclang",
                "-internal-isystem",
                "-Xclang",
                dir("sdk/include/um").as_str(),
                "-Xclang",
                "-internal-isystem",
                "-Xclang",
                dir("sdk/include/shared").as_str(),
            ]
        );
    }

    #[test]
    fn test_the_target_of_the_toolchain_comes_last() {
        use crate::config::get_target_config;
        use crate::platform::render_cmake_toolchain_file;

        let mut env = CrossEnv::new();
        target_of_the_toolchain_last(&mut env, "x86_64-w64-mingw32");
        let target = "--target=x86_64-w64-mingw32";
        assert_eq!(env.cflags, [target]);
        assert_eq!(env.cxxflags, [target]);

        // The toolchain file of CMake ends with it, behind the flags a build
        // script hands over; a target without the flag has no such line. That
        // CMake can read the file is checked with CMake itself, in the tests
        // of the toolchain file
        let target_config = get_target_config("x86_64-pc-windows-gnullvm").unwrap();
        let rendered = render_cmake_toolchain_file(target_config, &env);
        assert!(
            rendered.ends_with(concat!(
                "string(APPEND CMAKE_C_FLAGS \" --target=x86_64-w64-mingw32\")\n",
                "string(APPEND CMAKE_CXX_FLAGS \" --target=x86_64-w64-mingw32\")\n",
            )),
            "{rendered}"
        );
        let rendered = render_cmake_toolchain_file(target_config, &CrossEnv::new());
        assert!(!rendered.contains("string(APPEND"), "{rendered}");
    }
}
