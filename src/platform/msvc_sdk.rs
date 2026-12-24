//! MSVC CRT and Windows SDK for the MSVC targets on a host that is not
//! Windows: downloaded from Microsoft with the xwin library and laid out as
//! `xwin splat` lays them out

use crate::cli::Args;
use crate::color;
use crate::error::{CrossError, Result};
use std::io::{BufRead, IsTerminal};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use xwin::util::ProgressTarget;

/// License of the Windows SDK and the MSVC CRT
const LICENSE_URL: &str = "https://go.microsoft.com/fwlink/?LinkId=2086102";

/// The manifest that xwin reads by default
const MANIFEST_VERSION: u8 = 17;
const MANIFEST_CHANNEL: &str = "release";

/// x86_64 and aarch64, the two MSVC targets that cross-make has the builtins for
const ARCHES: u32 = xwin::Arch::X86_64 as u32 | xwin::Arch::Aarch64 as u32;

/// Directory under the cross-compiler directory that holds the download
/// cache, the unpacked packages and the splat of the SDK
#[must_use]
pub fn sdk_dir(args: &Args) -> PathBuf {
    args.cross_compiler_dir.join("msvc-sdk")
}

/// The splat: `crt` and `sdk` with the headers and the libraries of both targets
#[must_use]
pub fn splat_dir(args: &Args) -> PathBuf {
    sdk_dir(args).join("splat")
}

/// Download and lay out the MSVC CRT and the Windows SDK for x86_64 and
/// aarch64 unless they are already there
pub async fn setup(args: &Args) -> Result<()> {
    let sdk_dir = sdk_dir(args);
    let ready = sdk_dir.join("splat.ready");
    if ready.is_file() {
        return Ok(());
    }

    // The license is only at stake while the packages still have to be downloaded
    ensure_license_accepted(args)?;

    // A run that was interrupted may have left the packages half unpacked or
    // half splatted; the downloads stay and are used again
    for dir in ["unpack", "splat"] {
        let _ = tokio::fs::remove_dir_all(sdk_dir.join(dir)).await;
    }

    let work_dir = utf8(sdk_dir)?;
    let splat = utf8(splat_dir(args))?;
    let versions = tokio::task::spawn_blocking(move || provision(work_dir, splat))
        .await
        .map_err(|e| CrossError::Other(format!("The SDK download did not finish: {e}")))?
        .map_err(|e| {
            CrossError::Other(format!(
                "Failed to provision the MSVC CRT and the Windows SDK: {e:?}"
            ))
        })?;

    tokio::fs::write(ready, format!("crt {versions}\n")).await?;
    Ok(())
}

fn utf8(path: std::path::PathBuf) -> Result<xwin::PathBuf> {
    xwin::PathBuf::from_path_buf(path).map_err(|_| {
        CrossError::Other("The directory of the cross compilers is not valid UTF-8".to_string())
    })
}

/// Download and splat the packages; xwin works on its own threads, so this
/// blocks and belongs in `spawn_blocking`. Returns the versions of the CRT
/// and the SDK.
fn provision(
    work_dir: xwin::PathBuf,
    splat: xwin::PathBuf,
) -> std::result::Result<String, Box<dyn std::error::Error + Send + Sync>> {
    let mut builder = xwin::ureq::config::Config::builder();
    builder = builder.timeout_recv_body(Some(Duration::from_secs(300)));
    if let Some(proxy) = https_proxy() {
        builder = builder.proxy(Some(xwin::ureq::Proxy::new(&proxy)?));
    }
    let tls = xwin::ureq::tls::TlsConfig::builder()
        .root_certs(xwin::ureq::tls::RootCerts::PlatformVerifier)
        .build();
    builder = builder.tls_config(tls);
    let client = builder.build().new_agent();

    let ctx = Arc::new(xwin::Ctx::with_dir(
        work_dir,
        ProgressTarget::Hidden,
        client,
        3,
    )?);
    let progress = indicatif::ProgressBar::with_draw_target(Some(0), ProgressTarget::Hidden.into());
    let manifest =
        xwin::manifest::get_manifest(&ctx, MANIFEST_VERSION, MANIFEST_CHANNEL, progress.clone())?;
    let packages = xwin::manifest::get_package_manifest(&ctx, &manifest, progress.clone())?;
    let variants = xwin::Variant::Desktop as u32;
    let pruned = xwin::prune_pkg_list(&packages, ARCHES, variants, false, false, None, None)?;
    let items = pruned
        .payloads
        .into_iter()
        .map(|payload| xwin::WorkItem {
            payload: Arc::new(payload),
            progress: progress.clone(),
        })
        .collect();

    ctx.execute(
        packages.packages,
        items,
        pruned.crt_version.clone(),
        pruned.sdk_version.clone(),
        pruned.vcr_version,
        ARCHES,
        variants,
        xwin::Ops::Splat(xwin::SplatConfig {
            include_debug_libs: false,
            include_debug_symbols: false,
            enable_symlinks: true,
            preserve_ms_arch_notation: false,
            use_winsysroot_style: false,
            copy: false,
            map: None,
            output: splat,
        }),
    )?;

    Ok(format!(
        "{}, sdk {}",
        pruned.crt_version, pruned.sdk_version
    ))
}

/// The HTTPS proxy of the environment, which the library does not read itself
fn https_proxy() -> Option<String> {
    std::env::var("HTTPS_PROXY")
        .or_else(|_| std::env::var("https_proxy"))
        .ok()
        .filter(|proxy| !proxy.is_empty())
}

/// Get the license accepted before the packages are downloaded
pub fn ensure_license_accepted(args: &Args) -> Result<()> {
    ensure_license_accepted_with(
        args.accept_license,
        std::env::var("XWIN_ACCEPT_LICENSE").ok().as_deref(),
        std::env::var_os("CI").is_some(),
        std::io::stdin().is_terminal(),
        std::io::stdin().lock(),
    )
}

/// The order is: the flag or its environment variables end the matter
/// silently; a terminal is prompted unless `CI` is set; anything else,
/// which cannot answer a prompt, continues with a notice
fn ensure_license_accepted_with(
    accept: bool,
    xwin_accept: Option<&str>,
    ci: bool,
    stdin_is_terminal: bool,
    mut answer: impl BufRead,
) -> Result<()> {
    let flag = accept
        || xwin_accept.is_some_and(|value| {
            matches!(value.to_ascii_lowercase().as_str(), "1" | "true" | "yes")
        });
    if flag {
        return Ok(());
    }

    if ci || !stdin_is_terminal {
        color::log_warning(&format!(
            "The msvc targets download the Windows SDK and MSVC CRT from Microsoft, whose license is thereby accepted: {LICENSE_URL} (pass --accept-license or set ACCEPT_LICENSE=1 to say so)"
        ));
        return Ok(());
    }

    eprintln!("cargo-cross will download the MSVC CRT and the Windows SDK from Microsoft.");
    eprintln!("License: {LICENSE_URL}");
    eprint!("Accept? [y/N] ");
    let mut reply = String::new();
    answer.read_line(&mut reply)?;
    if matches!(reply.trim(), "y" | "yes") {
        return Ok(());
    }

    Err(CrossError::LicenseNotAccepted {
        url: LICENSE_URL.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Prompt {
        accept: bool,
        xwin_accept: Option<&'static str>,
        ci: bool,
        terminal: bool,
        reply: &'static str,
    }

    fn decide(prompt: Prompt) -> Result<()> {
        ensure_license_accepted_with(
            prompt.accept,
            prompt.xwin_accept,
            prompt.ci,
            prompt.terminal,
            prompt.reply.as_bytes(),
        )
    }

    #[test]
    fn test_the_flag_accepts_without_a_prompt() {
        assert!(decide(Prompt {
            accept: true,
            xwin_accept: None,
            ci: false,
            terminal: true,
            reply: "n",
        })
        .is_ok());
    }

    #[test]
    fn test_the_environment_variable_accepts() {
        for value in ["1", "true", "YES", "yes"] {
            assert!(decide(Prompt {
                accept: false,
                xwin_accept: Some(value),
                ci: false,
                terminal: true,
                reply: "n",
            })
            .is_ok());
        }
        assert!(decide(Prompt {
            accept: false,
            xwin_accept: Some("0"),
            ci: false,
            terminal: true,
            reply: "n",
        })
        .is_err());
    }

    #[test]
    fn test_a_terminal_is_prompted() {
        let yes = decide(Prompt {
            accept: false,
            xwin_accept: None,
            ci: false,
            terminal: true,
            reply: "y\n",
        });
        assert!(yes.is_ok());

        let no = decide(Prompt {
            accept: false,
            xwin_accept: None,
            ci: false,
            terminal: true,
            reply: "n\n",
        });
        assert!(matches!(no, Err(CrossError::LicenseNotAccepted { .. })));
        assert!(no.unwrap_err().to_string().contains("--accept-license"));
    }

    #[test]
    fn test_a_run_that_cannot_answer_continues() {
        for prompt in [
            Prompt {
                accept: false,
                xwin_accept: None,
                ci: true,
                terminal: true,
                reply: "",
            },
            Prompt {
                accept: false,
                xwin_accept: None,
                ci: false,
                terminal: false,
                reply: "",
            },
        ] {
            assert!(decide(prompt).is_ok());
        }
    }

    #[test]
    fn test_the_directories_sit_under_the_cross_compilers() {
        let dir = std::env::temp_dir();
        let args = Args {
            toolchain: None,
            command: crate::cli::Command::build(),
            targets: vec!["x86_64-pc-windows-msvc".to_string()],
            no_cargo_target: false,
            init_runner: false,
            cross_make_version: "v0.8.2".to_string(),
            cross_compiler_dir: dir.clone(),
            build: crate::cli::BuildArgs::default(),
        };
        assert_eq!(sdk_dir(&args), dir.join("msvc-sdk"));
        assert_eq!(splat_dir(&args), dir.join("msvc-sdk").join("splat"));
    }
}
