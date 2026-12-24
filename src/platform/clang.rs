//! Clang toolchain of cross-make: the LLVM tools in `clang/bin`, a driver
//! and the llvm tools under the name of each target in `bin`, and the
//! runtimes and sysroots of the targets next to them

use crate::cli::Args;
use crate::config::HostPlatform;
use crate::error::Result;
use std::path::PathBuf;

/// Directory of the clang toolchain of the cross-make version
#[must_use]
pub fn clang_dir(args: &Args, host: &HostPlatform) -> PathBuf {
    args.cross_compiler_dir.join(format!(
        "clang-{}-{}",
        args.cross_make_version,
        host.download_platform()
    ))
}

/// Download the clang toolchain unless it is there, and return its directory
pub async fn setup(args: &Args, host: &HostPlatform) -> Result<PathBuf> {
    let dir = clang_dir(args, host);
    crate::cross_make::download_clang(args, host, &dir).await?;
    Ok(dir)
}
