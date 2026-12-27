//! Darwin (macOS) cross-compilation setup

use crate::cli::Args;
use crate::color;
use crate::config::{Arch, HostPlatform, TargetConfig};
use crate::download::download_and_extract;
use crate::env::CrossEnv;
use crate::error::{CrossError, Result};
use crate::platform::{
    set_bindgen_sdkroot, setup_cmake, setup_generic_cmake_toolchain, should_setup_runner,
};
use crate::runner;

/// Setup Darwin cross-compilation environment
pub async fn setup(
    target_config: &TargetConfig,
    args: &Args,
    host: &HostPlatform,
) -> Result<CrossEnv> {
    let arch = target_config.arch;
    let rust_target = target_config.target;

    if host.is_darwin() {
        setup_native(arch, rust_target, args, host).await
    } else if host.is_linux() {
        setup_osxcross(arch, rust_target, args, host).await
    } else {
        Err(CrossError::CrossCompilationNotSupported {
            target_os: "darwin".to_string(),
            host_os: host.os.to_string(),
        })
    }
}

/// Setup native Darwin compilation (on macOS host)
async fn setup_native(
    arch: Arch,
    rust_target: &str,
    args: &Args,
    host: &HostPlatform,
) -> Result<CrossEnv> {
    let mut env = CrossEnv::new();

    // Setup Rosetta runner for x86_64 targets on ARM macOS
    if should_setup_runner(args) {
        runner::setup_rosetta_runner(&mut env, arch, rust_target, host);
        // The binary of another architecture than the host runs here through
        // Rosetta 2 alone
        let native = matches!(
            (arch, host.arch),
            (Arch::X86_64, "x86_64") | (Arch::Aarch64, "aarch64")
        );
        if !native {
            runner::warn_without_runner(
                &env,
                args,
                rust_target,
                "only the x86_64 targets run through Rosetta 2",
            );
        }
    }

    // Priority: MACOS_SDK_PATH > MACOS_SDK_VERSION > system default
    let (sdk_path, asked_for) = if let Some(ref path) = args.macos_sdk_path {
        if !path.exists() {
            return Err(CrossError::SdkPathNotExist { path: path.clone() });
        }
        (Some(path.clone()), None)
    } else {
        match super::apple_sdk_or_system(super::AppleSdkType::MacOS, &args.macos_sdk_version).await
        {
            Some(found) => (Some(found.0), found.1),
            // Asked for a release that is not there and nothing to fall back to
            None => {
                return Err(CrossError::SdkVersionNotFound {
                    version: args.macos_sdk_version.clone(),
                });
            }
        }
    };

    if let Some(ref sdk) = sdk_path {
        env.set_sdkroot(sdk);
        set_bindgen_sdkroot(&mut env, rust_target, sdk);
        env.add_link_arg(format!("--sysroot={}", sdk.display()));
        match asked_for {
            // The release is not installed: the SDK of the system is taken
            // instead, and that is said out loud
            Some(version) => color::log_warning(&format!(
                "SDK {version} is not installed, the one of the system is taken instead: {}",
                color::cyan(&sdk.display().to_string())
            )),
            None => color::log_success(&format!(
                "Using macOS SDK at {}",
                color::cyan(&sdk.display().to_string())
            )),
        }
    }

    // Setup CMake generator if specified
    setup_cmake(
        &mut env,
        args.cmake_generator.as_deref(),
        host.is_windows(),
        false,
    );
    setup_generic_cmake_toolchain(&mut env);

    // The minimum version of macOS for the C code as on the path of
    // osxcross, so that rustc and the C code agree on the symbols the system
    // has; rustc follows a value of the user
    env.set_default_env("MACOSX_DEPLOYMENT_TARGET", "10.12");

    color::log_success(&format!(
        "Using native macOS toolchain for {}",
        color::yellow(rust_target)
    ));

    Ok(env)
}

/// Release of osxcross that holds the packages of the current SDK versions
const OSXCROSS_VERSION: &str = "v0.2.9";

/// Release before it, the last one with the SDK versions below
const EARLIER_OSXCROSS_VERSION: &str = "v0.2.8";

/// macOS SDK versions that only the earlier release has
const MACOS_SDKS_OF_EARLIER_RELEASE: &[&str] = &["14", "14.0", "14.2", "14.4", "14.5", "15", "26"];

/// The release of osxcross that holds the package of an SDK version
fn osxcross_version(macos_sdk_version: &str) -> &'static str {
    if MACOS_SDKS_OF_EARLIER_RELEASE.contains(&macos_sdk_version) {
        EARLIER_OSXCROSS_VERSION
    } else {
        OSXCROSS_VERSION
    }
}

/// Setup osxcross for cross-compilation from Linux
async fn setup_osxcross(
    arch: Arch,
    rust_target: &str,
    args: &Args,
    host: &HostPlatform,
) -> Result<CrossEnv> {
    // Map host architecture
    let host_arch_name = match host.arch {
        "x86_64" | "amd64" => "amd64",
        "aarch64" | "arm64" => "aarch64",
        _ => {
            return Err(CrossError::CrossCompilationNotSupported {
                target_os: "darwin".to_string(),
                host_os: format!("{}/{}", host.os, host.arch),
            });
        }
    };

    let osxcross_version = osxcross_version(&args.macos_sdk_version);
    let macos_sdk_suffix = args.macos_sdk_version.replace('.', "-");
    let osxcross_dir = args.cross_compiler_dir.join(format!(
        "osxcross-{macos_sdk_suffix}-{host_arch_name}-{osxcross_version}"
    ));

    // Download osxcross if not present
    if !osxcross_dir.join("bin").exists() {
        let ubuntu_version = super::package_release_of_the_host().await;
        let url_arch = if host_arch_name == "amd64" {
            "x86_64"
        } else {
            host_arch_name
        };

        let download_url = format!(
            "https://github.com/zijiren233/osxcross/releases/download/{osxcross_version}/osxcross-{macos_sdk_suffix}-linux-{url_arch}-gnu-ubuntu-{ubuntu_version}.tar.gz"
        );

        download_and_extract(
            &download_url,
            &osxcross_dir,
            None,
            args.github_proxy.as_deref(),
        )
        .await?;
    }

    let mut env = CrossEnv::new();

    // Setup library path for linker to find its shared libraries
    super::setup_darwin_linker_library_path(&mut env, &osxcross_dir);

    // Set osxcross environment
    env.set_env("OSXCROSS_MP_INC", "1");
    // The minimum version of Rust for the C code as well, so that both agree
    // on the symbols the system has; rustc follows a value of the user
    env.set_default_env("MACOSX_DEPLOYMENT_TARGET", "10.12");

    // Enable osxcross debug output in verbose mode
    if args.verbose_level > 0 {
        env.set_env("OCDEBUG", "1");
    }

    // Find the clang binary using wildcard pattern
    let clang_pattern = format!("{}-apple-darwin*-clang", arch.as_str());
    let clang_path = super::find_file_by_pattern(&osxcross_dir.join("bin"), &clang_pattern)
        .await
        .ok_or_else(|| CrossError::CompilerNotFound {
            path: osxcross_dir.join("bin"),
        })?;

    // Extract tool prefix (e.g., aarch64-apple-darwin25.2)
    let tool_prefix = clang_path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_suffix("-clang"))
        .ok_or_else(|| CrossError::CompilerNotFound {
            path: clang_path.clone(),
        })?
        .to_string();

    // Set compiler paths
    env.set_cc(format!("{tool_prefix}-clang"));
    env.set_cxx(format!("{tool_prefix}-clang++"));
    env.set_ar(format!("{tool_prefix}-ar"));
    env.set_ranlib(format!("{tool_prefix}-ranlib"));
    env.set_linker(format!("{tool_prefix}-clang"));
    env.add_path(osxcross_dir.join("bin"));
    env.add_path(osxcross_dir.join("clang/bin"));

    // Set COMPILER_PATH for cc crate
    env.set_env(
        "COMPILER_PATH",
        osxcross_dir.join("bin").display().to_string(),
    );

    // Set linker flags
    let linker_path = osxcross_dir.join("bin").join(format!("{tool_prefix}-ld"));
    env.add_ldflag(format!("-fuse-ld={}", linker_path.display()));
    env.add_link_arg(format!("-fuse-ld={}", linker_path.display()));

    // The SDK comes with the toolchain package, which was taken for the
    // release asked for. The package holds one SDK, in a directory whose name
    // begins with MacOSX: it is named, so that a package of another release
    // shows.
    let sdk_dir = osxcross_dir.join("SDK");
    let mut sdk_taken = None;
    if let Ok(mut entries) = tokio::fs::read_dir(&sdk_dir).await {
        while let Ok(Some(entry)) = entries.next_entry().await {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with("MacOSX") {
                let sdk_path = entry.path();
                sdk_taken = Some(sdk_path.clone());
                env.set_sdkroot(&sdk_path);
                set_bindgen_sdkroot(&mut env, rust_target, &sdk_path);
                env.add_link_arg(format!("--sysroot={}", sdk_path.display()));
                break;
            }
        }
    }
    match sdk_taken {
        Some(path) => color::log_success(&format!(
            "Using macOS SDK at {}",
            color::cyan(&path.display().to_string())
        )),
        None => color::log_warning(&format!(
            "no SDK in {} (SDK {}): the compiler takes the one of the toolchain itself",
            sdk_dir.display(),
            args.macos_sdk_version
        )),
    }

    // Setup CMake generator if specified
    setup_cmake(
        &mut env,
        args.cmake_generator.as_deref(),
        host.is_windows(),
        false,
    );
    setup_generic_cmake_toolchain(&mut env);

    color::log_success(&format!(
        "Configured osxcross toolchain (SDK {}) for {}",
        color::cyan(&args.macos_sdk_version),
        color::yellow(rust_target)
    ));

    Ok(env)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SUPPORTED_MACOS_SDK_VERSIONS;

    #[test]
    fn test_osxcross_release_of_each_sdk_version() {
        for sdk in MACOS_SDKS_OF_EARLIER_RELEASE {
            assert_eq!(osxcross_version(sdk), EARLIER_OSXCROSS_VERSION);
            assert!(SUPPORTED_MACOS_SDK_VERSIONS.contains(sdk));
        }
        let current: Vec<_> = SUPPORTED_MACOS_SDK_VERSIONS
            .iter()
            .filter(|sdk| !MACOS_SDKS_OF_EARLIER_RELEASE.contains(sdk))
            .collect();
        assert!(current.contains(&&"26.5"));
        assert!(current.contains(&&"27.0"));
        assert!(current.contains(&&"27.2"));
        for sdk in current {
            assert_eq!(osxcross_version(sdk), OSXCROSS_VERSION);
        }
    }
}
