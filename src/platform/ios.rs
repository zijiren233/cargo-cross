//! iOS cross-compilation setup

use crate::cli::Args;
use crate::color;
use crate::config::{Arch, HostPlatform, Os, TargetConfig};
use crate::download::download_and_extract;
use crate::env::CrossEnv;
use crate::error::{CrossError, Result};
use crate::platform::{set_bindgen_sdkroot, setup_cmake, setup_generic_cmake_toolchain};

/// Setup iOS cross-compilation environment
pub async fn setup(
    target_config: &TargetConfig,
    args: &Args,
    host: &HostPlatform,
) -> Result<CrossEnv> {
    let arch = target_config.arch;
    let rust_target = target_config.target;
    let is_simulator = matches!(target_config.os, Os::IosSim) || arch == Arch::X86_64;

    if host.is_darwin() {
        setup_native(rust_target, args, host, is_simulator).await
    } else if host.is_linux() {
        setup_ioscross(arch, rust_target, args, host, is_simulator).await
    } else {
        Err(CrossError::CrossCompilationNotSupported {
            target_os: "ios".to_string(),
            host_os: host.os.to_string(),
        })
    }
}

/// Setup native iOS compilation (on macOS host)
async fn setup_native(
    rust_target: &str,
    args: &Args,
    host: &HostPlatform,
    is_simulator: bool,
) -> Result<CrossEnv> {
    let mut env = CrossEnv::new();

    let sdk_type = if is_simulator {
        super::AppleSdkType::IPhoneSimulator
    } else {
        super::AppleSdkType::IPhoneOS
    };

    // Check custom SDK path first
    let custom_path = if is_simulator {
        args.iphone_simulator_sdk_path.as_ref()
    } else {
        args.iphone_sdk_path.as_ref()
    };
    let (sdk_path, asked_for) = if let Some(path) = custom_path {
        if !path.exists() {
            return Err(CrossError::SdkPathNotExist { path: path.clone() });
        }
        (Some(path.clone()), None)
    } else {
        match super::apple_sdk_or_system(sdk_type, &args.iphone_sdk_version).await {
            Some(found) => (Some(found.0), found.1),
            // Asked for a release that is not there and nothing to fall back to
            None => {
                return Err(CrossError::SdkVersionNotFound {
                    version: args.iphone_sdk_version.clone(),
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
                "Using iPhone SDK at {}",
                color::cyan(&sdk.display().to_string())
            )),
        }
    }

    // The minimum version of Rust for the C code as well, so that both agree
    // on the symbols the system has, as ___chkstk_darwin. One variable serves
    // the device and the simulator: it is the one rustc, the cc crate and
    // clang read, and rustc follows a value of the user.
    env.set_default_env("IPHONEOS_DEPLOYMENT_TARGET", "12.0");

    // Setup CMake generator if specified
    setup_cmake(
        &mut env,
        args.cmake_generator.as_deref(),
        host.is_windows(),
        false,
    );
    setup_generic_cmake_toolchain(&mut env);

    color::log_success(&format!(
        "Using native macOS toolchain for {}",
        color::yellow(rust_target)
    ));
    crate::runner::warn_for_ios(&env, args, rust_target, is_simulator, host);

    Ok(env)
}

/// Release of cctools-port that holds the packages of the current SDK versions
const CCTOOLS_VERSION: &str = "v0.1.11";

/// Release before it, the last one with the iOS 17 SDKs
const EARLIER_CCTOOLS_VERSION: &str = "v0.1.10";

/// iPhone SDK versions that only the earlier release has
const IPHONE_SDKS_OF_EARLIER_RELEASE: &[&str] = &["17.0", "17.2", "17.4", "17.5"];

/// The release of cctools-port that holds the package of an SDK version
fn cctools_version(iphone_sdk_version: &str) -> &'static str {
    if IPHONE_SDKS_OF_EARLIER_RELEASE.contains(&iphone_sdk_version) {
        EARLIER_CCTOOLS_VERSION
    } else {
        CCTOOLS_VERSION
    }
}

/// Setup ioscross for cross-compilation from Linux
async fn setup_ioscross(
    arch: Arch,
    rust_target: &str,
    args: &Args,
    host: &HostPlatform,
    is_simulator: bool,
) -> Result<CrossEnv> {
    // Map architecture
    let arch_prefix = match arch {
        Arch::Aarch64 => "arm64",
        Arch::X86_64 => "x86_64",
        _ => {
            return Err(CrossError::UnsupportedArchitecture {
                arch: arch.as_str().to_string(),
                os: "ios".to_string(),
            });
        }
    };

    let cctools_version = cctools_version(&args.iphone_sdk_version);
    let iphone_sdk_suffix = args.iphone_sdk_version.replace('.', "-");

    let mut cross_compiler_name = format!("ios-{arch_prefix}-cross");
    if is_simulator {
        cross_compiler_name.push_str("-simulator");
    }
    cross_compiler_name.push_str(&format!("-{cctools_version}-{iphone_sdk_suffix}"));

    let clang_name = format!("{arch_prefix}-apple-darwin11-clang");
    let compiler_dir = args.cross_compiler_dir.join(&cross_compiler_name);

    // Download compiler if not present
    if !compiler_dir.join("bin").join(&clang_name).exists() {
        let host_platform = host.download_platform();
        let ubuntu_version = super::package_release_of_the_host().await;

        let ios_sdk_type = if is_simulator {
            "iPhoneSimulator"
        } else {
            "iPhoneOS"
        };

        let download_url = format!(
            "https://github.com/zijiren233/cctools-port/releases/download/{cctools_version}/ioscross-{ios_sdk_type}{iphone_sdk_suffix}-{arch_prefix}-{host_platform}-gnu-ubuntu-{ubuntu_version}.tar.gz"
        );

        download_and_extract(
            &download_url,
            &compiler_dir,
            None,
            args.github_proxy.as_deref(),
        )
        .await?;
    }

    let mut env = CrossEnv::new();

    // Setup library path for linker to find its shared libraries
    super::setup_darwin_linker_library_path(&mut env, &compiler_dir);

    // Set compiler paths
    env.set_cc(format!("{arch_prefix}-apple-darwin11-clang"));
    env.set_cxx(format!("{arch_prefix}-apple-darwin11-clang++"));
    env.set_ar(format!("{arch_prefix}-apple-darwin11-ar"));
    env.set_ranlib(format!("{arch_prefix}-apple-darwin11-ranlib"));
    env.set_linker(format!("{arch_prefix}-apple-darwin11-clang"));
    env.add_path(compiler_dir.join("bin"));
    env.add_path(compiler_dir.join("clang/bin"));

    // Set linker flags
    let linker_path = compiler_dir
        .join("bin")
        .join(format!("{arch_prefix}-apple-darwin11-ld"));
    env.add_ldflag(format!("-fuse-ld={}", linker_path.display()));
    env.add_link_arg(format!("-fuse-ld={}", linker_path.display()));

    // The SDK comes with the toolchain package, which was taken for the
    // release asked for. The package holds one SDK: its directory is named,
    // so that a package of another release shows.
    let sdk_dir = compiler_dir.join("SDK");
    let mut sdk_taken = None;
    if let Ok(mut entries) = tokio::fs::read_dir(&sdk_dir).await {
        while let Ok(Some(entry)) = entries.next_entry().await {
            let path = entry.path();
            if path.is_dir() {
                sdk_taken = Some(path.clone());
                env.set_sdkroot(&path);
                set_bindgen_sdkroot(&mut env, rust_target, &path);
                break;
            }
        }
    }
    match sdk_taken {
        Some(path) => color::log_success(&format!(
            "Using iPhone SDK at {}",
            color::cyan(&path.display().to_string())
        )),
        None => color::log_warning(&format!(
            "no SDK in {} (SDK {}): the compiler takes the one of the toolchain itself",
            sdk_dir.display(),
            args.iphone_sdk_version
        )),
    }

    // The minimum version of Rust for the C code as well, as in the native setup
    env.set_default_env("IPHONEOS_DEPLOYMENT_TARGET", "12.0");

    // Setup CMake generator if specified
    setup_cmake(
        &mut env,
        args.cmake_generator.as_deref(),
        host.is_windows(),
        false,
    );
    setup_generic_cmake_toolchain(&mut env);

    color::log_success(&format!(
        "Configured iOS toolchain for {}",
        color::yellow(rust_target)
    ));
    crate::runner::warn_for_ios(&env, args, rust_target, is_simulator, host);

    Ok(env)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SUPPORTED_IPHONE_SDK_VERSIONS;

    #[test]
    fn test_cctools_release_of_each_sdk_version() {
        for sdk in IPHONE_SDKS_OF_EARLIER_RELEASE {
            assert_eq!(cctools_version(sdk), EARLIER_CCTOOLS_VERSION);
            assert!(SUPPORTED_IPHONE_SDK_VERSIONS.contains(sdk));
        }
        let current: Vec<_> = SUPPORTED_IPHONE_SDK_VERSIONS
            .iter()
            .filter(|sdk| !IPHONE_SDKS_OF_EARLIER_RELEASE.contains(sdk))
            .collect();
        assert!(current.contains(&&"26.5"));
        assert!(current.contains(&&"27.0"));
        assert!(current.contains(&&"27.1"));
        assert!(current.contains(&&"27.2"));
        for sdk in current {
            assert_eq!(cctools_version(sdk), CCTOOLS_VERSION);
        }
    }
}
