//! Runner setup for cross-compiled binaries

use crate::cli::Args;
use crate::color;
use crate::config::{Arch, HostPlatform};
use crate::download::download_and_extract;
use crate::env::CrossEnv;
use crate::error::Result;
use crate::platform::should_setup_runner;
use std::path::{Path, PathBuf};
use tokio::{fs, process::Command};

/// The releases of QEMU up to this one have an archive for a host of ARMv7
const LAST_RELEASE_WITH_ARMV7: &str = "v10.2.0";

/// The release of QEMU that has the archive of a host: the one of the option,
/// unless the host is of ARMv7, for which the releases after the last one
/// with its archive build nothing
fn qemu_release<'a>(version: &'a str, host_arch: &str) -> &'a str {
    if host_arch != "armv7" || version_number(version) <= version_number(LAST_RELEASE_WITH_ARMV7) {
        version
    } else {
        LAST_RELEASE_WITH_ARMV7
    }
}

/// The numbers of a version, `v11.1.3` to `11.1.3`, which order the releases
fn version_number(version: &str) -> Vec<u32> {
    version
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .map(|part| part.parse().unwrap_or(0))
        .collect()
}

/// The address of the archive of QEMU for a release and the platform of a
/// host, `linux-x86_64`: the programs of the musl variant of the archive run
/// on every Linux of that processor
fn qemu_archive_url(release: &str, platform: &str) -> String {
    format!(
        "https://github.com/zijiren233/qemu-user-static/releases/download/{release}/qemu-user-static-{platform}-musl.tgz"
    )
}

/// The directories under a root that hold the libraries of the target
const LIBRARY_DIRS: [&str; 5] = ["lib64", "libx32", "lib32", "lib", "usr/lib"];

/// The program the binaries of the target name as their interpreter, by the
/// path the linker gives them: the option `-dynamic-linker` of its command
/// line
fn interpreter_of(linker_output: &str) -> Option<PathBuf> {
    linker_output
        .split_whitespace()
        .collect::<Vec<_>>()
        .windows(2)
        .find(|pair| pair[0] == "-dynamic-linker")
        .map(|pair| PathBuf::from(pair[1]))
}

/// The root QEMU finds the files of the target under, with `-L`, which takes
/// one directory. cross-make puts the loader of x86_64 Linux into `lib` of
/// the sysroot while the binaries name `/lib64/ld-linux-x86-64.so.2` as
/// their interpreter: such a sysroot gets a directory of its own beside the
/// toolchain, with the interpreter under the path the binaries name and the
/// libraries of the sysroot linked in. Returns nothing for a toolchain
/// without libraries.
async fn qemu_root(gcc: &Path, sysroot: &Path, toolchain_dir: &Path) -> Option<PathBuf> {
    if !sysroot.join("lib").exists() {
        return None;
    }
    let output = Command::new(gcc)
        .args(["-###", "-o", "/dev/null", "-x", "c", "/dev/null"])
        .output()
        .await
        .ok()?;
    let interpreter = interpreter_of(&String::from_utf8_lossy(&output.stderr))?;
    let relative = interpreter.strip_prefix("/").ok()?;
    if sysroot.join(relative).exists() {
        return Some(sysroot.to_path_buf());
    }
    let name = relative.file_name()?;
    let loader = LIBRARY_DIRS
        .iter()
        .map(|lib| sysroot.join(lib).join(name))
        .find(|candidate| candidate.is_file())?;
    let root = toolchain_dir.with_file_name(format!(
        "qemu-root-{}",
        toolchain_dir.file_name()?.to_str()?
    ));
    // The directory is written anew: the toolchain may be
    let _ = fs::remove_dir_all(&root).await;
    for lib in LIBRARY_DIRS {
        link_files(&sysroot.join(lib), &root.join(lib)).await;
    }
    let path = root.join(relative);
    fs::create_dir_all(path.parent()?).await.ok()?;
    link_file(&loader, &path).await.ok()?;
    Some(root)
}

/// The files of one directory in another, as files of their own
async fn link_files(from: &Path, to: &Path) {
    let Ok(mut entries) = fs::read_dir(from).await else {
        return;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        if entry.file_type().await.is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        if fs::create_dir_all(to).await.is_err() {
            return;
        }
        let target = to.join(entry.file_name());
        let _ = fs::remove_file(&target).await;
        let _ = link_file(&entry.path(), &target).await;
    }
}

/// A file under another name: a hard link on one file system, a copy
/// elsewhere. A symbolic link gives the file it points at, which a copy of
/// the directory into a container keeps where the link would not be.
async fn link_file(from: &Path, to: &Path) -> std::io::Result<()> {
    let from = fs::canonicalize(from).await?;
    if fs::hard_link(&from, to).await.is_err() {
        fs::copy(&from, to).await?;
    }
    Ok(())
}

/// The path the loader of the target looks its libraries up in first: those
/// of the toolchain, not those of the host or of the container of the runner
/// that happen to be of the same architecture
fn library_path(root: &Path, as_seen: &Path) -> String {
    LIBRARY_DIRS
        .iter()
        .filter(|lib| root.join(lib).is_dir())
        .map(|lib| as_seen.join(lib).display().to_string())
        .collect::<Vec<_>>()
        .join(":")
}

/// Setup QEMU runner for cross-compiled Linux binaries
pub async fn setup_qemu_runner(
    env: &mut CrossEnv,
    arch: Arch,
    bin_prefix: &str,
    compiler_dir: &Path,
    args: &Args,
    host: &HostPlatform,
) -> Result<()> {
    let Some(qemu_binary) = arch.qemu_binary_name() else {
        color::log_warning(&format!(
            "No QEMU for {} on {}: test and run get no runner",
            color::yellow(arch.as_str()),
            color::yellow(host.os)
        ));
        return Ok(());
    };

    let release = qemu_release(&args.qemu_version, host.arch);
    let qemu_dir = args
        .cross_compiler_dir
        .join(format!("qemu-user-static-{release}"));

    let qemu_path = qemu_dir.join(qemu_binary);

    // Download QEMU if not present
    if !qemu_path.exists() {
        let download_url = qemu_archive_url(release, &host.download_platform());
        download_and_extract(&download_url, &qemu_dir, None, args.github_proxy.as_deref()).await?;
    }

    if !qemu_path.exists() {
        color::log_warning(&format!(
            "{} not found after the download: test and run get no runner",
            color::yellow(qemu_binary)
        ));
        return Ok(());
    }

    // Add QEMU directory to PATH
    env.add_path(&qemu_dir);

    // Set the runner as its words: the program, found on the PATH, and the
    // root of the files of the target with the libraries of the target first
    let root = qemu_root_of(compiler_dir, bin_prefix).await;
    let mut words = vec![qemu_binary.to_string()];
    if let Some(root) = &root {
        words.push("-L".to_string());
        words.push(root.display().to_string());
        words.push("-E".to_string());
        words.push(format!("LD_LIBRARY_PATH={}", library_path(root, root)));
    }
    env.set_runner(words);

    color::log_success(&format!(
        "Configured QEMU runner: {} for {}",
        color::yellow(qemu_binary),
        color::yellow(arch.as_str())
    ));

    Ok(())
}

/// The root of the files of the target of a GCC toolchain
async fn qemu_root_of(compiler_dir: &Path, bin_prefix: &str) -> Option<PathBuf> {
    let gcc = compiler_dir.join("bin").join(format!("{bin_prefix}-gcc"));
    qemu_root(&gcc, &compiler_dir.join(bin_prefix), compiler_dir).await
}

/// Setup Docker QEMU runner for cross-compiled Linux binaries (for macOS host)
pub async fn setup_docker_qemu_runner(
    env: &mut CrossEnv,
    arch: Arch,
    bin_prefix: &str,
    compiler_dir: &Path,
    libc: &str,
    args: &Args,
    host: &HostPlatform,
) -> Result<()> {
    // Check if Docker is available
    if which::which("docker").is_err() {
        color::log_warning("Docker not found, skipping Docker QEMU runner setup");
        return Ok(());
    }

    let Some(qemu_binary) = arch.qemu_binary_name() else {
        return Ok(());
    };

    // Download QEMU for Linux (to run inside Docker container)
    let release = qemu_release(&args.qemu_version, host.arch);
    let qemu_dir = args
        .cross_compiler_dir
        .join(format!("qemu-user-static-{release}-linux-{}", host.arch));

    let qemu_path = qemu_dir.join(qemu_binary);

    if !qemu_path.exists() {
        let download_url = qemu_archive_url(release, &format!("linux-{}", host.arch));
        download_and_extract(&download_url, &qemu_dir, None, args.github_proxy.as_deref()).await?;
    }

    if !qemu_path.exists() {
        return Ok(());
    }

    // Select Docker image based on libc type
    let docker_image = if libc == "musl" {
        "alpine:latest"
    } else {
        "ubuntu:latest"
    };

    // Create runner script
    let runner_script =
        args.cross_compiler_dir
            .join(format!("docker-qemu-runner-{}-{}.sh", arch.as_str(), libc));

    // The root of the files of the target, as the container has it: QEMU
    // takes one root with `-L`, and the loader looks the libraries up under
    // it first, before those of the container that may be of the same
    // architecture
    let root = qemu_root_of(compiler_dir, bin_prefix).await;
    let library_dirs: Vec<&str> = root
        .as_ref()
        .map(|root| {
            LIBRARY_DIRS
                .iter()
                .copied()
                .filter(|lib| root.join(lib).is_dir())
                .collect()
        })
        .unwrap_or_default();
    let (root_line, libs_line, options_line) = match &root {
        Some(root) => (
            format!("ROOT=\"{}\"", root.display()),
            format!("LIBS=\"{}\"", library_dirs.join(" ")),
            format!(
                "QEMU_OPTIONS=\"-L /sysroot -E LD_LIBRARY_PATH={}\"",
                library_dirs
                    .iter()
                    .map(|lib| format!("/sysroot/{lib}"))
                    .collect::<Vec<_>>()
                    .join(":")
            ),
        ),
        None => (
            "ROOT=\"\"".to_string(),
            "LIBS=\"\"".to_string(),
            "QEMU_OPTIONS=\"\"".to_string(),
        ),
    };

    let script_content = format!(
        r#"#!/bin/bash
set -e

# Docker QEMU Runner Script
QEMU_PATH="{qemu_path}"
QEMU_BINARY="{qemu_binary}"
DOCKER_IMAGE="{docker_image}"
{root_line}
{libs_line}
{options_line}

if [[ $# -lt 1 ]]; then
    echo "Usage: $0 <binary> [args...]" >&2
    exit 1
fi

BINARY="$1"
shift

if [[ ! -f "$BINARY" ]]; then
    echo "Error: Binary not found: $BINARY" >&2
    exit 1
fi

BINARY_NAME=$(basename "$BINARY")

# Create container
CONTAINER_ID=$(docker create --rm -i "$DOCKER_IMAGE" /bin/sh -c "sleep infinity")

cleanup() {{
    docker rm -f "$CONTAINER_ID" >/dev/null 2>&1 || true
}}
trap cleanup EXIT

# Start the container
docker start "$CONTAINER_ID" >/dev/null

# Copy QEMU binary to container
docker cp "$QEMU_PATH" "$CONTAINER_ID:/usr/bin/$QEMU_BINARY" >/dev/null
docker exec "$CONTAINER_ID" chmod +x "/usr/bin/$QEMU_BINARY"

# Copy the libraries of the target to the container
for lib in $LIBS; do
    docker exec "$CONTAINER_ID" mkdir -p "/sysroot/$(dirname "$lib")"
    docker cp "$ROOT/$lib" "$CONTAINER_ID:/sysroot/$lib" >/dev/null
done

# Copy the binary to execute
docker cp "$BINARY" "$CONTAINER_ID:/tmp/$BINARY_NAME" >/dev/null
docker exec "$CONTAINER_ID" chmod +x "/tmp/$BINARY_NAME"

# Run the binary with QEMU
docker exec "$CONTAINER_ID" /usr/bin/$QEMU_BINARY $QEMU_OPTIONS /tmp/$BINARY_NAME "$@"
"#,
        qemu_path = qemu_path.display(),
        qemu_binary = qemu_binary,
        docker_image = docker_image,
        root_line = root_line,
        libs_line = libs_line,
        options_line = options_line,
    );

    fs::write(&runner_script, &script_content).await?;

    // Make executable
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&runner_script).await?.permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&runner_script, perms).await?;
    }

    env.set_runner([runner_script.display().to_string()]);

    color::log_success(&format!(
        "Configured Docker QEMU runner: {} for {} (image: {})",
        color::yellow(qemu_binary),
        color::yellow(arch.as_str()),
        color::cyan(docker_image)
    ));

    Ok(())
}

/// Say so when a command that executes the binaries of the target gets no
/// runner: cargo would try to start them on the host and fail its own way
pub fn warn_without_runner(env: &CrossEnv, args: &Args, rust_target: &str, reason: &str) {
    if should_setup_runner(args) && env.runner.is_none() {
        color::log_warning(&format!(
            "No runner for {}: test and run cannot execute its binaries here, {}",
            color::yellow(rust_target),
            reason
        ));
    }
}

/// The executables of an iOS target run on the host alone when it is a
/// simulator target of the architecture of the host
pub fn warn_for_ios(
    env: &CrossEnv,
    args: &Args,
    rust_target: &str,
    is_simulator: bool,
    host: &HostPlatform,
) {
    let simulator_of_the_host = is_simulator && rust_target.split('-').next() == Some(host.arch);
    if !simulator_of_the_host {
        warn_without_runner(env, args, rust_target, "they need a device or a simulator");
    }
}

/// Setup Wine runner for Windows targets on the other hosts
pub fn setup_wine_runner(
    env: &mut CrossEnv,
    arch: Arch,
    rust_target: &str,
    host: &HostPlatform,
    args: &Args,
) {
    // Wine translates the calls of a system, the processor of the host runs
    // the code itself
    if !host.can_run_natively(arch) {
        warn_without_runner(
            env,
            args,
            rust_target,
            "wine cannot run its architecture here",
        );
        return;
    }
    if which::which("wine").is_err() {
        warn_without_runner(env, args, rust_target, "wine is not installed");
        return;
    }
    // Wine reports every call of the system otherwise
    env.set_default_env("WINEDEBUG", "-all");
    env.set_runner(["wine"]);
    color::log_success(&format!(
        "Configured Wine runner for {}",
        color::yellow(rust_target)
    ));
}

/// Setup Rosetta runner for `x86_64` Darwin binaries on ARM Darwin hosts
pub fn setup_rosetta_runner(
    env: &mut CrossEnv,
    arch: Arch,
    rust_target: &str,
    host: &HostPlatform,
) {
    // Only setup Rosetta on Darwin hosts
    if !host.is_darwin() {
        return;
    }

    // Only for x86_64 Darwin targets
    if arch != Arch::X86_64 {
        return;
    }

    if !rust_target.contains("-apple-darwin") {
        return;
    }

    // Check if host is ARM
    if host.arch != "aarch64" {
        return;
    }

    env.set_runner(["arch", "-x86_64"]);
    color::log_success(&format!(
        "Configured Rosetta runner for {}",
        color::yellow(rust_target)
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{BuildArgs, Command};

    #[test]
    fn test_the_armv7_host_takes_the_last_release_with_its_archive() {
        for (version, host, expected) in [
            ("v11.1.3", "x86_64", "v11.1.3"),
            ("v11.1.3", "aarch64", "v11.1.3"),
            ("v11.1.3", "armv7", "v10.2.0"),
            ("v10.2.0", "armv7", "v10.2.0"),
            ("v10.1.3", "armv7", "v10.1.3"),
            ("v12.0.0-rc1", "armv7", "v10.2.0"),
        ] {
            assert_eq!(qemu_release(version, host), expected, "{version} on {host}");
        }
        assert!(version_number("v11.1.3") > version_number("v10.2.0"));
        assert!(version_number("v10.2.0") > version_number("v10.1.3"));
        assert!(version_number("v10.10.0") > version_number("v10.9.0"));
    }

    #[test]
    fn test_the_interpreter_is_read_from_the_command_line_of_the_linker() {
        let output = "Using built-in specs.\nCOLLECT_GCC=gcc\n /toolchain/bin/ld -plugin -pie \
                      -o /dev/null /tmp/cc.o -dynamic-linker /lib64/ld-linux-x86-64.so.2 \
                      -L/usr/lib\n";
        assert_eq!(
            interpreter_of(output),
            Some(PathBuf::from("/lib64/ld-linux-x86-64.so.2"))
        );
        assert_eq!(interpreter_of("collect2 -o out /ld -m elf_x86_64"), None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn test_a_sysroot_without_the_interpreter_in_its_place_gets_a_root_of_its_own() {
        use std::os::unix::fs::PermissionsExt;
        let dir =
            std::env::temp_dir().join(format!("cargo-cross-qemu-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let toolchain = dir.join("x86_64-linux-gnu-cross-v0");
        let sysroot = toolchain.join("x86_64-linux-gnu");
        std::fs::create_dir_all(toolchain.join("bin")).unwrap();
        // A toolchain without libraries gets no root
        assert!(qemu_root_of(&toolchain, "x86_64-linux-gnu").await.is_none());

        std::fs::create_dir_all(sysroot.join("lib")).unwrap();
        std::fs::write(sysroot.join("lib").join("libc-2.28.so"), "libc").unwrap();
        std::os::unix::fs::symlink("libc-2.28.so", sysroot.join("lib").join("libc.so.6")).unwrap();
        std::fs::write(sysroot.join("lib").join("ld-2.28.so"), "loader").unwrap();
        std::os::unix::fs::symlink(
            "ld-2.28.so",
            sysroot.join("lib").join("ld-linux-x86-64.so.2"),
        )
        .unwrap();
        // The linker names the interpreter under lib64; the sysroot keeps it
        // in lib
        let gcc = toolchain.join("bin").join("x86_64-linux-gnu-gcc");
        std::fs::write(
            &gcc,
            "#!/bin/sh\necho ' -dynamic-linker /lib64/ld-linux-x86-64.so.2 ' >&2\n",
        )
        .unwrap();
        std::fs::set_permissions(&gcc, std::fs::Permissions::from_mode(0o755)).unwrap();

        let root = qemu_root_of(&toolchain, "x86_64-linux-gnu").await.unwrap();
        let own = dir.join("qemu-root-x86_64-linux-gnu-cross-v0");
        assert_eq!(root, own);
        // The interpreter under the path the binaries name
        assert_eq!(
            std::fs::read(own.join("lib64").join("ld-linux-x86-64.so.2")).unwrap(),
            b"loader"
        );
        // The libraries of the sysroot as files of their own: a link to the
        // toolchain would not survive a copy of the directory into a container
        for (name, content) in [
            ("libc.so.6", "libc"),
            ("libc-2.28.so", "libc"),
            ("ld-linux-x86-64.so.2", "loader"),
        ] {
            let path = own.join("lib").join(name);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), content);
            assert!(!path.symlink_metadata().unwrap().file_type().is_symlink());
        }
        // The directories of the libraries, in the path of the loader
        assert_eq!(
            library_path(&root, Path::new("/sysroot")),
            "/sysroot/lib64:/sysroot/lib"
        );

        // A sysroot that has the interpreter where the binaries name it is the
        // root itself
        std::fs::create_dir_all(sysroot.join("lib64")).unwrap();
        std::fs::write(sysroot.join("lib64").join("ld-linux-x86-64.so.2"), "loader").unwrap();
        assert_eq!(
            qemu_root_of(&toolchain, "x86_64-linux-gnu").await,
            Some(sysroot)
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn args(needs_runner: bool) -> Args {
        Args {
            toolchain: None,
            command: if needs_runner {
                Command::test()
            } else {
                Command::build()
            },
            targets: vec!["x86_64-pc-windows-gnu".to_string()],
            no_cargo_target: false,
            init_runner: false,
            cross_make_version: "test".to_string(),
            cross_compiler_dir: std::env::temp_dir(),
            build: BuildArgs::default(),
        }
    }

    #[test]
    fn test_wine_runs_what_the_processor_of_the_host_runs() {
        let host = HostPlatform::detect();
        for arch in [Arch::X86_64, Arch::Aarch64, Arch::I686] {
            let mut env = CrossEnv::new();
            setup_wine_runner(&mut env, arch, "x86_64-pc-windows-gnu", &host, &args(true));
            if !host.can_run_natively(arch) {
                assert!(env.runner.is_none(), "{arch:?}");
                assert!(!env.extra_env.contains_key("WINEDEBUG"));
            } else if which::which("wine").is_ok() {
                assert_eq!(
                    env.runner.as_deref(),
                    Some(["wine"].map(String::from).as_slice()),
                    "{arch:?}"
                );
                assert_eq!(env.extra_env.get("WINEDEBUG"), Some(&"-all".to_string()));
            }
        }
    }
}
