//! Linux cross-compilation setup

use crate::cli::Args;
use crate::color;
use crate::config::{HostPlatform, Libc, TargetConfig, DEFAULT_GLIBC_VERSION};
use crate::env::{
    link_static_libgcc, set_gcc_lib_paths, setup_pkg_config_sysroot, setup_sysroot_env, CrossEnv,
};
use crate::error::Result;
use crate::platform::{
    get_linux_bin_prefix, get_linux_folder_name, link_static_cxx_runtime, link_target_tools,
    setup_cmake, setup_cross_compile_prefix, setup_generic_cmake_toolchain, should_setup_runner,
};
use crate::runner;

/// Setup Linux cross-compilation environment
pub async fn setup(
    target_config: &TargetConfig,
    args: &Args,
    host: &HostPlatform,
) -> Result<CrossEnv> {
    let arch = target_config.arch;
    let libc = target_config.libc.expect("Linux target must have libc");
    let abi = target_config.abi;
    let rust_target = target_config.target;

    // Binary names never include glibc version (binaries are in separate versioned folders)
    let bin_prefix = get_linux_bin_prefix(arch, libc, abi);

    // For gnu libc, folder name includes glibc version suffix (except for default version)
    let cross_compiler_name =
        get_linux_folder_name(arch, libc, abi, &args.glibc_version, DEFAULT_GLIBC_VERSION);

    // Add .exe extension on Windows
    let exe_ext = if host.is_windows() { ".exe" } else { "" };
    let gcc_name = format!("{bin_prefix}-gcc{exe_ext}");
    let compiler_dir = args.cross_compiler_dir.join(format!(
        "{}-{}",
        cross_compiler_name, args.cross_make_version
    ));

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
    // static copy comes before the directories of the toolchain: one linked
    // to the shared runtime of GCC needs that library in the release of the
    // toolchain on every machine it runs on
    if let Some(target_lib) = link_static_cxx_runtime(&compiler_dir, &bin_prefix).await {
        env.add_library_search(target_lib);
    }

    // Add library search paths from gcc to rustc
    set_gcc_lib_paths(&mut env, &compiler_dir, &bin_prefix);
    link_static_libgcc(&mut env);

    // Set BINDGEN_EXTRA_CLANG_ARGS and C_INCLUDE_PATH for cross-compilation
    setup_sysroot_env(&mut env, &compiler_dir, &bin_prefix, rust_target);

    // On a host of the triple of the target pkg-config would find the libraries
    // of the host, which this toolchain does not see: it looks in the sysroot
    if host.triple == rust_target {
        if let Some(sysroot) = env.sysroot.clone() {
            setup_pkg_config_sysroot(&mut env, &sysroot);
        }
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

    // Setup runner only if the command needs to execute binaries
    if should_setup_runner(args) {
        if host.is_darwin() {
            runner::setup_docker_qemu_runner(
                &mut env,
                arch,
                &bin_prefix,
                &compiler_dir,
                libc.as_str(),
                args,
                host,
            )
            .await?;
        } else if host.is_linux() {
            runner::setup_qemu_runner(&mut env, arch, &bin_prefix, &compiler_dir, args, host)
                .await?;
        } else {
            runner::warn_without_runner(&env, args, rust_target, "no emulator runs it here");
        }
    }

    let libc_display = if libc == Libc::Gnu && args.glibc_version != DEFAULT_GLIBC_VERSION {
        format!("{} {}", libc.as_str(), args.glibc_version)
    } else {
        libc.as_str().to_string()
    };

    color::log_success(&format!(
        "Configured Linux {} toolchain for {}",
        color::yellow(&libc_display),
        color::yellow(rust_target)
    ));

    Ok(env)
}
