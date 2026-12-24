//! Releases of cross-make: a version holds the clang packages in the release
//! of the version itself and spreads the toolchains of a host platform over
//! one release per system, named `<version>-<platform>-<system>`

use crate::cli::Args;
use crate::config::HostPlatform;
use crate::download::{download_and_extract, ArchiveFormat};
use crate::error::{CrossError, Result};
use std::path::Path;

/// Repository that holds the releases of cross-make
const RELEASES_REPOSITORY: &str = "zijiren233/cross-make";

fn is_version(part: &str) -> bool {
    part.split_once('.').is_some_and(|(major, minor)| {
        !major.is_empty()
            && !minor.is_empty()
            && major
                .bytes()
                .chain(minor.bytes())
                .all(|b| b.is_ascii_digit())
    })
}

/// The system that names the release of a toolchain target, as cross-make
/// names it in `scripts/release-name.sh`: a toolchain without a glibc version
/// takes the default one and is in the release named `glibc`, one with a
/// version in `glibc-<version>`, and the other systems are named after the
/// part of the target that follows the architecture
pub fn release_system(target: &str) -> Result<String> {
    if let Some(index) = target.find("-linux-gnu") {
        let suffix = &target[index + "-linux-gnu".len()..];
        if let Some((abi, version)) = suffix.rsplit_once('-') {
            let alnum = abi
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
            if alnum && is_version(version) {
                return Ok(format!("glibc-{version}"));
            }
        }
        return Ok("glibc".to_string());
    }

    for (marker, system) in [
        ("-linux-musl", "musl"),
        ("-mingw", "mingw"),
        ("-freebsd", "freebsd"),
        ("-netbsd", "netbsd"),
    ] {
        if target.contains(marker) {
            return Ok(system.to_string());
        }
    }

    Err(CrossError::Other(format!(
        "{target} names no system that the releases of cross-make know"
    )))
}

/// URL of the archive of a toolchain target on a host platform, in the
/// release of its system
pub fn toolchain_url(
    version: &str,
    platform: &str,
    toolchain: &str,
    extension: &str,
) -> Result<String> {
    let target = toolchain.strip_suffix("-cross").unwrap_or(toolchain);
    let tag = format!("{version}-{platform}-{}", release_system(target)?);

    Ok(format!(
        "https://github.com/{RELEASES_REPOSITORY}/releases/download/{tag}/{toolchain}{extension}"
    ))
}

/// The archive of a toolchain as the host gets it: a zip on Windows, a
/// tarball elsewhere
#[must_use]
pub fn archive(host: &HostPlatform) -> (&'static str, Option<ArchiveFormat>) {
    if host.is_windows() {
        (".zip", Some(ArchiveFormat::Zip))
    } else {
        (".tgz", Some(ArchiveFormat::TarGz))
    }
}

/// URL of the clang package of a host platform, `clang-<platform>` in the
/// release of the version itself; on Windows it is a zip named `clang-win-<arch>`
#[must_use]
pub fn clang_url(version: &str, platform: &str, extension: &str) -> String {
    let package = match platform.strip_prefix("windows-") {
        Some(arch) => format!("clang-win-{arch}"),
        None => format!("clang-{platform}"),
    };
    format!(
        "https://github.com/{RELEASES_REPOSITORY}/releases/download/{version}/{package}{extension}"
    )
}

/// Download the clang toolchain of the cross-make version into `compiler_dir`
pub async fn download_clang(args: &Args, host: &HostPlatform, compiler_dir: &Path) -> Result<()> {
    let (extension, _) = archive(host);
    let url = clang_url(
        &args.cross_make_version,
        &host.download_platform(),
        extension,
    );
    crate::download::download_cross_compiler(compiler_dir, &url, args.github_proxy.as_deref()).await
}

/// Download the toolchain of a target into `compiler_dir`
pub async fn download_toolchain(
    args: &Args,
    host: &HostPlatform,
    toolchain: &str,
    compiler_dir: &Path,
) -> Result<()> {
    let (extension, format) = archive(host);
    let url = toolchain_url(
        &args.cross_make_version,
        &host.download_platform(),
        toolchain,
        extension,
    )?;
    download_and_extract(&url, compiler_dir, format, args.github_proxy.as_deref()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_system_names_the_releases_of_cross_make() {
        assert_eq!(release_system("aarch64-linux-gnu").unwrap(), "glibc");
        assert_eq!(release_system("arm-linux-gnueabihf").unwrap(), "glibc");
        assert_eq!(
            release_system("aarch64-linux-gnu-2.31").unwrap(),
            "glibc-2.31"
        );
        assert_eq!(
            release_system("armv7-linux-gnueabihf-2.17").unwrap(),
            "glibc-2.17"
        );
        assert_eq!(
            release_system("x86_64-linux-gnux32-2.17").unwrap(),
            "glibc-2.17"
        );
        assert_eq!(
            release_system("mips-linux-gnusf-2.28").unwrap(),
            "glibc-2.28"
        );
        assert_eq!(release_system("aarch64-linux-musl").unwrap(), "musl");
        assert_eq!(release_system("arm-linux-musleabihf").unwrap(), "musl");
        assert_eq!(release_system("x86_64-w64-mingw32").unwrap(), "mingw");
        assert_eq!(
            release_system("x86_64-unknown-freebsd14").unwrap(),
            "freebsd"
        );
        assert_eq!(release_system("x86_64-unknown-netbsd").unwrap(), "netbsd");
        assert_eq!(release_system("i686-unknown-netbsdelf").unwrap(), "netbsd");
    }

    #[test]
    fn release_system_rejects_a_target_without_a_system() {
        assert!(release_system("riscv64-unknown-elf").is_err());
    }

    #[test]
    fn toolchains_are_in_the_release_of_their_system() {
        let url = |toolchain: &str, extension: &str| {
            toolchain_url("v0.8.2", "linux-x86_64", toolchain, extension).unwrap()
        };
        let base = "https://github.com/zijiren233/cross-make/releases/download/";
        assert_eq!(
            url("x86_64-linux-musl-cross", ".tgz"),
            format!("{base}v0.8.2-linux-x86_64-musl/x86_64-linux-musl-cross.tgz")
        );
        assert_eq!(
            url("x86_64-linux-gnu-cross", ".tgz"),
            format!("{base}v0.8.2-linux-x86_64-glibc/x86_64-linux-gnu-cross.tgz")
        );
        assert_eq!(
            url("x86_64-linux-gnu-2.31-cross", ".tgz"),
            format!("{base}v0.8.2-linux-x86_64-glibc-2.31/x86_64-linux-gnu-2.31-cross.tgz")
        );
        assert_eq!(
            url("x86_64-w64-mingw32-cross", ".tgz"),
            format!("{base}v0.8.2-linux-x86_64-mingw/x86_64-w64-mingw32-cross.tgz")
        );
        assert_eq!(
            url("x86_64-unknown-freebsd13-cross", ".tgz"),
            format!("{base}v0.8.2-linux-x86_64-freebsd/x86_64-unknown-freebsd13-cross.tgz")
        );
        assert_eq!(
            url("i686-unknown-netbsdelf-cross", ".tgz"),
            format!("{base}v0.8.2-linux-x86_64-netbsd/i686-unknown-netbsdelf-cross.tgz")
        );
    }

    #[test]
    fn windows_hosts_get_a_zip() {
        let url =
            toolchain_url("v0.8.2", "windows-x86_64", "i686-w64-mingw32-cross", ".zip").unwrap();
        assert_eq!(
            url,
            "https://github.com/zijiren233/cross-make/releases/download/v0.8.2-windows-x86_64-mingw/i686-w64-mingw32-cross.zip"
        );
    }

    #[test]
    fn clang_packages_are_in_the_release_of_the_version() {
        let base = "https://github.com/zijiren233/cross-make/releases/download/v0.8.2/";
        assert_eq!(
            clang_url("v0.8.2", "linux-x86_64", ".tgz"),
            format!("{base}clang-linux-x86_64.tgz")
        );
        assert_eq!(
            clang_url("v0.8.2", "darwin-aarch64", ".tgz"),
            format!("{base}clang-darwin-aarch64.tgz")
        );
        assert_eq!(
            clang_url("v0.8.2", "windows-x86_64", ".zip"),
            format!("{base}clang-win-x86_64.zip")
        );
        assert_eq!(
            clang_url("v0.8.2", "windows-aarch64", ".zip"),
            format!("{base}clang-win-aarch64.zip")
        );
    }
}
