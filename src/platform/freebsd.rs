//! FreeBSD cross-compilation setup

use crate::cli::Args;
use crate::color;
use crate::config::{Arch, HostPlatform, TargetConfig};
use crate::env::{add_gcc_lib_dir, link_static_libgcc, setup_sysroot_env, CrossEnv};
use crate::error::{CrossError, Result};
use crate::platform::{
    link_libcxx_script, link_target_tools, setup_cmake, setup_cross_compile_prefix,
    setup_generic_cmake_toolchain,
};
use std::path::Path;

/// Setup FreeBSD cross-compilation environment
pub async fn setup(
    target_config: &TargetConfig,
    args: &Args,
    host: &HostPlatform,
) -> Result<CrossEnv> {
    let arch = target_config.arch;
    let rust_target = target_config.target;
    let freebsd_version = &args.freebsd_version;

    // Validate architecture
    if !matches!(
        arch,
        Arch::Powerpc
            | Arch::Powerpc64
            | Arch::Powerpc64le
            | Arch::Riscv64
            | Arch::Aarch64
            | Arch::X86_64
    ) {
        return Err(CrossError::UnsupportedArchitecture {
            arch: arch.as_str().to_string(),
            os: "freebsd".to_string(),
        });
    }

    let bin_prefix = format!("{}-unknown-freebsd{}", arch.as_str(), freebsd_version);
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
    let linker = if arch == Arch::Powerpc {
        write_linker_wrapper(args, host, &bin_prefix, &gcc_path).await?
    } else {
        gcc_name.clone()
    };
    env.set_linker(linker);
    env.add_path(&bin_dir);

    // The tools under the name of the target as well, for the build systems
    // that look them up that way
    if let Some(target_bin) = link_target_tools(&compiler_dir, &bin_prefix, rust_target).await {
        env.add_path(target_bin);
    }

    // The cc crate links c++, the library of clang, for the FreeBSD targets
    // whatever the compiler; the toolchain of cross-make is GCC, so C++ code
    // is built against libstdc++
    env.set_env(
        format!("CXXSTDLIB_{}", rust_target.replace('-', "_")),
        "stdc++",
    );

    // Add library search paths from gcc to rustc. The directory with the
    // script of `libc++` comes first, where the sysroot needs one
    if let Some(dir) =
        link_libcxx_script(&compiler_dir.join(&bin_prefix).join("lib"), &compiler_dir).await
    {
        env.add_library_search(dir);
    }
    // The library directory of GCC for rustc. The sysroot stays off the search
    // path of rustc: its static libraries are not position independent, and
    // rustc puts a library that a crate links without naming its kind into
    // the rlib of the crate when it finds the static one, whereupon the linker
    // of a PIE executable rejects it. The driver of gcc finds the libraries of
    // the sysroot by itself and picks the shared ones
    add_gcc_lib_dir(&mut env, &compiler_dir, &bin_prefix);
    link_static_libgcc(&mut env);
    compile_position_independent_code(&mut env);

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

    color::log_success(&format!(
        "Configured FreeBSD {} toolchain for {}",
        color::yellow(freebsd_version),
        color::yellow(rust_target)
    ));

    Ok(env)
}

/// The C and C++ code of the target is compiled position independent: rustc
/// links the executables of the FreeBSD targets as PIE, as the clang of a
/// FreeBSD host builds them, while the gcc of the toolchain leaves absolute
/// addresses in the code, which the linker rejects. The flags the user
/// passes follow these, so a later flag wins.
fn compile_position_independent_code(env: &mut CrossEnv) {
    env.add_cflag("-fPIE");
    env.add_cxxflag("-fPIE");
}

/// The script that links through `gcc` without the `--target` argument, for
/// the 32-bit PowerPC target: rustc passes its linker a clang-style `--target`
/// because the target specification assumes the clang of a FreeBSD host, and
/// the gcc driver rejects it
async fn write_linker_wrapper(
    args: &Args,
    host: &HostPlatform,
    bin_prefix: &str,
    gcc: &Path,
) -> Result<String> {
    let gcc = super::resolve_path_from_current_dir(gcc)?;
    let path = args.cross_compiler_dir.join(format!(
        "linker-{bin_prefix}-{}{}",
        args.cross_make_version,
        if host.is_windows() { ".cmd" } else { ".sh" }
    ));

    let script = if host.is_windows() {
        format!(
            "@echo off
setlocal DisableDelayedExpansion
rem rustc passes a clang-style --target that the gcc driver rejects
set \"kept=\"
:loop
if \"%~1\"==\"\" goto run
set \"arg=%~1\"
if \"%arg:~0,9%\"==\"--target=\" (
    shift
    goto loop
)
set \"kept=%kept% %1\"
shift
goto loop
:run
\"{}\" %kept%
exit /b %errorlevel%
",
            gcc.display()
        )
    } else {
        format!(
            "#!/bin/sh
# rustc passes a clang-style --target that the gcc driver rejects
first=1
for arg in \"$@\"; do
    case \"$arg\" in
        --target=*) ;;
        *) if [ \"$first\" = 1 ]; then set -- \"$arg\"; first=0; else set -- \"$@\" \"$arg\"; fi ;;
    esac
done
exec \"{}\" \"$@\"
",
            gcc.display()
        )
    };

    tokio::fs::write(&path, script)
        .await
        .map_err(|source| CrossError::IoError {
            message: format!("Failed to write linker wrapper at {}", path.display()),
            source,
        })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = tokio::fs::metadata(&path).await?.permissions();
        permissions.set_mode(0o755);
        tokio::fs::set_permissions(&path, permissions).await?;
    }

    Ok(path.display().to_string())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::cli::{BuildArgs, Command};

    #[tokio::test]
    async fn test_linker_wrapper_drops_the_target_argument() {
        let dir =
            std::env::temp_dir().join(format!("cargo-cross-linker-wrapper-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let args = Args {
            toolchain: None,
            command: Command::build(),
            targets: vec!["powerpc-unknown-freebsd".to_string()],
            no_cargo_target: false,
            init_runner: false,
            cross_make_version: "v0.8.2".to_string(),
            cross_compiler_dir: dir.clone(),
            build: BuildArgs::default(),
        };

        let wrapper = write_linker_wrapper(
            &args,
            &HostPlatform::detect(),
            "powerpc-unknown-freebsd13",
            Path::new("/bin/echo"),
        )
        .await
        .unwrap();
        assert_eq!(
            wrapper,
            dir.join("linker-powerpc-unknown-freebsd13-v0.8.2.sh")
                .display()
                .to_string()
        );

        let output = std::process::Command::new(&wrapper)
            .args(["-m32", "--target=powerpc-unknown-freebsd13.0", "a b.o"])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(String::from_utf8_lossy(&output.stdout), "-m32 a b.o\n");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_the_code_of_the_target_is_position_independent_ahead_of_the_flags_of_the_user() {
        let mut env = CrossEnv::new();
        compile_position_independent_code(&mut env);
        env.add_cflag("-fPIC");
        assert_eq!(env.cflags, ["-fPIE", "-fPIC"]);
        assert_eq!(env.cxxflags, ["-fPIE"]);
    }
}
