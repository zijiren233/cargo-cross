//! NetBSD cross-compilation setup

use crate::cli::Args;
use crate::color;
use crate::config::{Arch, HostPlatform, TargetConfig};
use crate::env::{
    add_gcc_lib_dir, compile_position_independent_code, link_static_libgcc, setup_sysroot_env,
    CrossEnv,
};
use crate::error::{CrossError, Result};
use crate::platform::{
    link_static_cxx_runtime, link_target_tools, setup_cmake, setup_cross_compile_prefix,
    setup_generic_cmake_toolchain,
};

/// Toolchain prefix of a NetBSD architecture
fn bin_prefix(arch: Arch) -> Result<&'static str> {
    match arch {
        Arch::X86_64 => Ok("x86_64-unknown-netbsd"),
        Arch::I586 => Ok("i586-unknown-netbsdelf"),
        Arch::I686 => Ok("i686-unknown-netbsdelf"),
        Arch::Mipsel => Ok("mipsel-unknown-netbsd"),
        Arch::Powerpc => Ok("powerpc-unknown-netbsd"),
        Arch::Sparc64 => Ok("sparc64-unknown-netbsd"),
        _ => Err(CrossError::UnsupportedArchitecture {
            arch: arch.as_str().to_string(),
            os: "netbsd".to_string(),
        }),
    }
}

/// Setup NetBSD cross-compilation environment
pub async fn setup(
    target_config: &TargetConfig,
    args: &Args,
    host: &HostPlatform,
) -> Result<CrossEnv> {
    let arch = target_config.arch;
    let rust_target = target_config.target;

    let bin_prefix = bin_prefix(arch)?;
    let cross_compiler_name = format!("{bin_prefix}-cross");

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
    if let Some(target_bin) = link_target_tools(&compiler_dir, bin_prefix, rust_target).await {
        env.add_path(target_bin);
    }

    // The C++ runtime becomes part of the binary, so the directory with its
    // static copy comes before the directories of the toolchain: one linked
    // to the shared runtime of GCC needs that library in the release of the
    // toolchain on every machine it runs on
    if let Some(target_lib) = link_static_cxx_runtime(&compiler_dir, bin_prefix).await {
        env.add_library_search(target_lib);
    }

    // The library directory of GCC for rustc. The sysroot stays off the search
    // path of rustc, as with FreeBSD: a library that a build script links as
    // static is taken from the sysroot when it is there under the same name,
    // as libz-sys finds the libz.a of the system, which is not position
    // independent
    add_gcc_lib_dir(&mut env, &compiler_dir, bin_prefix);
    link_static_libgcc(&mut env);
    compile_position_independent_code(&mut env);

    // Set BINDGEN_EXTRA_CLANG_ARGS for cross-compilation
    setup_sysroot_env(&mut env, &compiler_dir, bin_prefix, rust_target);

    // Set CROSS_COMPILE prefix for cc crate and other build systems
    setup_cross_compile_prefix(&mut env, bin_prefix);

    // Setup CMake generator (auto-detect on Windows, use specified on any platform)
    setup_cmake(
        &mut env,
        args.cmake_generator.as_deref(),
        host.is_windows(),
        false,
    );
    setup_generic_cmake_toolchain(&mut env);

    // No runner is set up for these targets, as for those of Linux without an emulator
    crate::runner::warn_without_runner(&env, args, rust_target, "no emulator runs it here");

    color::log_success(&format!(
        "Configured NetBSD toolchain for {}",
        color::yellow(rust_target)
    ));

    Ok(env)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_bin_prefix_of_the_netbsd_architectures() {
        assert_eq!(bin_prefix(Arch::X86_64).unwrap(), "x86_64-unknown-netbsd");
        assert_eq!(bin_prefix(Arch::I586).unwrap(), "i586-unknown-netbsdelf");
        assert_eq!(bin_prefix(Arch::I686).unwrap(), "i686-unknown-netbsdelf");
        assert_eq!(bin_prefix(Arch::Mipsel).unwrap(), "mipsel-unknown-netbsd");
        assert_eq!(bin_prefix(Arch::Powerpc).unwrap(), "powerpc-unknown-netbsd");
        assert_eq!(bin_prefix(Arch::Sparc64).unwrap(), "sparc64-unknown-netbsd");
        assert!(bin_prefix(Arch::Aarch64).is_err());
    }
}
