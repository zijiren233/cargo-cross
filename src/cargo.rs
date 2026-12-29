//! Cargo command builder and executor

use crate::cli::Args;
use crate::color;
use crate::config::{
    get_target_config, is_custom_target_path, target_name_for_env, HostPlatform, Os,
};
use crate::env::{get_build_std_config, CMakeToolchain, CrossEnv};
use crate::error::{run_command, run_command_output, CrossError, Result};
use crate::platform::{
    cmake_toolchain_env_key, has_preconfigured_cmake_toolchain, prepare_cmake_toolchain_file,
};
use crate::rustflags::{self, Rustflags};
use std::collections::HashMap;
use std::ffi::OsString;
use std::process::ExitStatus;
use tokio::process::Command as TokioCommand;

/// Build and execute cargo command for a target
/// If `skip_target_arg` is true, don't pass --target to cargo (for host builds)
pub async fn execute_cargo(
    target: &str,
    args: &Args,
    cross_env: &CrossEnv,
    host: &HostPlatform,
    skip_target_arg: bool,
) -> Result<ExitStatus> {
    // Build environment variables
    let mut build_env = build_cargo_env(target, args, cross_env, host, skip_target_arg)?;

    // The rustflags of cargo-cross
    let passed = target_is_passed(args, skip_target_arg);
    let rustflags = resolve_rustflags(target, args, cross_env, host, passed)?;
    let config = rustflags.apply_env(target, &mut build_env);

    // The runner too goes through the configuration when one of its words
    // has a space in it; then its variable stays out of the environment
    let runner_config = cross_env.runner_config(target);

    // Build cargo command
    let mut cmd = build_cargo_command(
        target,
        args,
        cross_env,
        skip_target_arg,
        [config.as_deref(), runner_config.as_deref()]
            .into_iter()
            .flatten(),
    );
    if config.is_some() {
        // The value of the variable is part of the entry of the configuration
        cmd.env_remove(rustflags::target_var(target, "RUSTFLAGS"));
    }

    // Set environment variables
    cmd.envs(&build_env);

    // Print debug info
    print_env_vars(&build_env);
    color::print_run_header();
    println!("{}", color::format_command(&format_command_from_cmd(&cmd)));

    // Execute
    let status = run_command(&mut cmd, "cargo").await?;
    Ok(status)
}

/// Format command string from `TokioCommand`
fn format_command_from_cmd(cmd: &TokioCommand) -> String {
    let std_cmd = cmd.as_std();
    let mut parts = vec![std_cmd.get_program().to_string_lossy().into_owned()];
    for arg in std_cmd.get_args() {
        parts.push(arg.to_string_lossy().into_owned());
    }
    parts.join(" ")
}

/// Build environment variables for cargo execution
pub fn build_cargo_env(
    target: &str,
    args: &Args,
    cross_env: &CrossEnv,
    host: &HostPlatform,
    skip_target_arg: bool,
) -> Result<HashMap<String, String>> {
    let target_lower = target_name_for_env(target).replace('-', "_");
    let shell_escaped = shell_escaped_flags(args, cross_env);
    let mut env = cross_env.build_env(target, host, shell_escaped);

    maybe_add_cmake_toolchain_env(&mut env, target, args, cross_env, host, skip_target_arg)?;

    // Handle host config for same-target builds (only when --target is explicitly passed)
    // When skip_target_arg is true, we don't pass --target to cargo, so these aren't needed
    if !skip_target_arg && !args.no_cargo_target && target == host.triple {
        add_host_config_env(&mut env);
    }

    // Add the configured rustc wrapper
    add_wrapper_env(&mut env, args);

    // Add CC crate environment
    add_cc_crate_env(&mut env, args, shell_escaped);

    // Add user-provided compiler flags
    add_compiler_flags_env(&mut env, args, &target_lower);

    // Add other environment variables
    if let Some(ref trim_paths) = args.cargo_trim_paths {
        env.insert("CARGO_TRIM_PATHS".to_string(), trim_paths.clone());
    }
    if let Some(ref bootstrap) = args.rustc_bootstrap {
        env.insert("RUSTC_BOOTSTRAP".to_string(), bootstrap.clone());
    }

    Ok(env)
}

/// The rustflags cargo-cross adds, for a command that takes no `--config`
pub fn add_rustflags(
    target: &str,
    args: &Args,
    cross_env: &CrossEnv,
    host: &HostPlatform,
    skip_target_arg: bool,
    env: &mut HashMap<String, String>,
) -> Result<()> {
    let passed = target_is_passed(args, skip_target_arg);
    let rustflags = resolve_rustflags(target, args, cross_env, host, passed)?;
    rustflags.apply_env_without_config(target, env);
    Ok(())
}

fn maybe_add_cmake_toolchain_env(
    env: &mut HashMap<String, String>,
    target: &str,
    args: &Args,
    cross_env: &CrossEnv,
    host: &HostPlatform,
    skip_target_arg: bool,
) -> Result<()> {
    if skip_target_arg || target == host.triple {
        return Ok(());
    }

    let Some(target_config) = get_target_config(target) else {
        return Ok(());
    };

    if has_preconfigured_cmake_toolchain(env, target) {
        return Ok(());
    }

    let effective_toolchain = cross_env
        .cmake_toolchain
        .clone()
        .or_else(|| infer_generic_cmake_toolchain(target_config.os, cross_env));
    let mut cmake_env = cross_env.clone();
    cmake_env.cmake_toolchain = effective_toolchain;

    // The C code of a target of the MSVC ABI takes the runtime library rustc
    // links: the one inside the binary when the rustflags ask for it
    if cmake_env.cmake_msvc_runtime_library.is_some() {
        let passed = target_is_passed(args, skip_target_arg);
        let rustflags = resolve_rustflags(target, args, cross_env, host, passed)?;
        if rustflags.crt_static() {
            cmake_env.cmake_msvc_runtime_library = Some("MultiThreaded".to_string());
        }
    }

    if let Some(toolchain_path) = prepare_cmake_toolchain_file(args, target_config, &cmake_env)? {
        env.insert(
            cmake_toolchain_env_key(target),
            crate::platform::to_cmake_path(&toolchain_path),
        );
    }

    Ok(())
}

fn infer_generic_cmake_toolchain(os: Os, cross_env: &CrossEnv) -> Option<CMakeToolchain> {
    if os == Os::Android {
        return None;
    }

    let _ = cross_env;
    Some(CMakeToolchain::Generic)
}

/// Whether cargo-cross passes the target to cargo
fn target_is_passed(args: &Args, skip_target_arg: bool) -> bool {
    !skip_target_arg && !args.no_cargo_target
}

/// The rustflags cargo-cross adds to a build, decided from the environment
/// and from the configuration of cargo in the working directory of cargo
pub fn resolve_rustflags(
    target: &str,
    args: &Args,
    cross_env: &CrossEnv,
    host: &HostPlatform,
    target_is_passed: bool,
) -> Result<Rustflags> {
    let cwd = rustflags::config_dir(args.cargo_cwd.as_deref())?;
    let vars: HashMap<OsString, OsString> = std::env::vars_os().collect();
    rustflags::resolve(
        target,
        args,
        cross_env,
        target_is_passed,
        &cwd,
        &host.triple,
        &vars,
    )
}

/// Add host config environment variables for same-target builds
/// These are needed when explicitly passing --target that matches the host
fn add_host_config_env(env: &mut HashMap<String, String>) {
    env.insert("CARGO_UNSTABLE_HOST_CONFIG".to_string(), "true".to_string());
    env.insert(
        "CARGO_UNSTABLE_TARGET_APPLIES_TO_HOST".to_string(),
        "true".to_string(),
    );
    env.insert(
        "CARGO_TARGET_APPLIES_TO_HOST".to_string(),
        "false".to_string(),
    );
}

/// Add the configured rustc wrapper environment.
fn add_wrapper_env(env: &mut HashMap<String, String>, args: &Args) {
    if let Some(ref wrapper) = args.rustc_wrapper {
        env.insert("RUSTC_WRAPPER".to_string(), wrapper.display().to_string());
    }
}

/// Whether the cc crate reads the flags the way a shell does: the user
/// asked for it, or one of the flags has a space in it. Without it the cc
/// crate splits a line of flags on every whitespace, and the path of the SDK
/// in a directory with a space in its name arrives in two pieces, the second
/// of which clang-cl takes for a file to compile: cannot specify '-Fo…' when
/// compiling multiple input files.
fn shell_escaped_flags(args: &Args, cross_env: &CrossEnv) -> bool {
    args.cc_shell_escaped_flags
        || [&cross_env.cflags, &cross_env.cxxflags]
            .into_iter()
            .flatten()
            .any(|flag| flag.contains(' '))
}

/// Add CC crate environment variables
fn add_cc_crate_env(env: &mut HashMap<String, String>, args: &Args, shell_escaped_flags: bool) {
    if args.cc_no_defaults {
        env.insert("CRATE_CC_NO_DEFAULTS".to_string(), "1".to_string());
    }
    if shell_escaped_flags {
        env.insert("CC_SHELL_ESCAPED_FLAGS".to_string(), "1".to_string());
    }
    if args.cc_enable_debug || args.verbose_level > 0 {
        env.insert("CC_ENABLE_DEBUG_OUTPUT".to_string(), "1".to_string());
    }

    // Pass through additional CC crate environment variables
    let passthrough_vars = ["CC_FORCE_DISABLE", "CC_KNOWN_WRAPPER_CUSTOM"];
    for var in passthrough_vars {
        if let Ok(val) = std::env::var(var) {
            if !val.is_empty() {
                env.insert(var.to_string(), val);
            }
        }
    }
}

/// Add user-provided compiler flags
fn add_compiler_flags_env(env: &mut HashMap<String, String>, args: &Args, target_lower: &str) {
    if let Some(ref cflags) = args.cflags {
        let existing = env
            .get(&format!("CFLAGS_{target_lower}"))
            .cloned()
            .unwrap_or_default();
        let new_flags = if existing.is_empty() {
            cflags.clone()
        } else {
            format!("{existing} {cflags}")
        };
        env.insert(format!("CFLAGS_{target_lower}"), new_flags.clone());
        env.insert("CFLAGS".to_string(), new_flags);
    }

    if let Some(ref cxxflags) = args.cxxflags {
        let existing = env
            .get(&format!("CXXFLAGS_{target_lower}"))
            .cloned()
            .unwrap_or_default();
        let new_flags = if existing.is_empty() {
            cxxflags.clone()
        } else {
            format!("{existing} {cxxflags}")
        };
        env.insert(format!("CXXFLAGS_{target_lower}"), new_flags.clone());
        env.insert("CXXFLAGS".to_string(), new_flags);
    }

    if let Some(ref ldflags) = args.ldflags {
        let existing = env
            .get(&format!("LDFLAGS_{target_lower}"))
            .cloned()
            .unwrap_or_default();
        let new_flags = if existing.is_empty() {
            ldflags.clone()
        } else {
            format!("{existing} {ldflags}")
        };
        env.insert(format!("LDFLAGS_{target_lower}"), new_flags.clone());
        env.insert("LDFLAGS".to_string(), new_flags);
    }

    if let Some(ref cxxstdlib) = args.cxxstdlib {
        env.insert(format!("CXXSTDLIB_{target_lower}"), cxxstdlib.clone());
        env.insert("CXXSTDLIB".to_string(), cxxstdlib.clone());
    }
}

/// Build the cargo command with all arguments; `configs` are the `--config`
/// arguments cargo-cross adds next to those of the user: the rustflags of the
/// target and its runner, each when it cannot travel as a variable
fn build_cargo_command(
    target: &str,
    args: &Args,
    cross_env: &CrossEnv,
    skip_target_arg: bool,
    configs: impl IntoIterator<Item = impl AsRef<str>>,
) -> TokioCommand {
    let mut cmd = TokioCommand::new("cargo");

    // Toolchain
    if let Some(ref toolchain) = args.toolchain {
        cmd.arg(format!("+{toolchain}"));
    }

    // Working directory
    if let Some(ref cwd) = args.cargo_cwd {
        cmd.arg("-C").arg(cwd);
    }

    // Command
    cmd.arg(args.command.as_str());

    // -Z flags
    for flag in &args.cargo_z_flags {
        cmd.arg("-Z").arg(flag);
    }

    // --config flags
    for config in &args.cargo_config {
        cmd.arg("--config").arg(config);
    }
    for config in configs {
        cmd.arg("--config").arg(config.as_ref());
    }

    // Target (skip for host-tuple builds)
    if !skip_target_arg && !args.no_cargo_target {
        cmd.arg("--target").arg(target);
    }

    // Profile
    add_profile_args(&mut cmd, args);

    // Features
    add_feature_args(&mut cmd, args);

    // Package and target selection
    add_package_args(&mut cmd, args);

    // Build-std
    add_build_std_args(&mut cmd, args, cross_env);

    // Verbosity
    add_verbosity_args(&mut cmd, args);

    // Output options
    add_output_args(&mut cmd, args);

    // Dependency options
    add_dependency_args(&mut cmd, args);

    // Build configuration
    add_build_config_args(&mut cmd, args);

    // Additional cargo args
    for arg in &args.cargo_args {
        cmd.arg(arg);
    }

    // Passthrough arguments
    if !args.passthrough_args.is_empty() {
        cmd.arg("--");
        for arg in &args.passthrough_args {
            cmd.arg(arg);
        }
    }

    cmd
}

/// Add profile arguments
fn add_profile_args(cmd: &mut TokioCommand, args: &Args) {
    if let Some(profile) = &args.profile {
        if profile == "release" {
            cmd.arg("--release");
        } else {
            cmd.arg("--profile").arg(profile);
        }
    }
}

/// Add feature arguments
fn add_feature_args(cmd: &mut TokioCommand, args: &Args) {
    for features in &args.features {
        cmd.arg("--features").arg(features);
    }
    if args.no_default_features {
        cmd.arg("--no-default-features");
    }
    if args.all_features {
        cmd.arg("--all-features");
    }
}

/// Add package and target selection arguments
fn add_package_args(cmd: &mut TokioCommand, args: &Args) {
    for package in &args.package {
        cmd.arg("--package").arg(package);
    }
    if args.workspace {
        cmd.arg("--workspace");
    }
    for exclude in &args.exclude {
        cmd.arg("--exclude").arg(exclude);
    }
    for bin in &args.bin_target {
        cmd.arg("--bin").arg(bin);
    }
    if args.build_bins {
        cmd.arg("--bins");
    }
    if args.build_lib {
        cmd.arg("--lib");
    }
    for example in &args.example_target {
        cmd.arg("--example").arg(example);
    }
    if args.build_examples {
        cmd.arg("--examples");
    }
    for test in &args.test_target {
        cmd.arg("--test").arg(test);
    }
    if args.build_tests {
        cmd.arg("--tests");
    }
    for bench in &args.bench_target {
        cmd.arg("--bench").arg(bench);
    }
    if args.build_benches {
        cmd.arg("--benches");
    }
    if args.build_all_targets {
        cmd.arg("--all-targets");
    }
    if let Some(ref manifest) = args.manifest_path {
        cmd.arg("--manifest-path").arg(manifest);
    }
}

/// Add build-std arguments
fn add_build_std_args(cmd: &mut TokioCommand, args: &Args, cross_env: &CrossEnv) {
    let build_std_value = args
        .build_std
        .as_ref()
        .or(cross_env.build_std.as_ref())
        .map(|s| {
            if s == "true" {
                get_build_std_config().to_string()
            } else {
                s.clone()
            }
        });

    if let Some(ref crates) = build_std_value {
        cmd.arg(format!("-Zbuild-std={crates}"));
    }

    if let Some(ref features) = args.build_std_features {
        cmd.arg(format!("-Zbuild-std-features={features}"));
    }
}

/// Add verbosity arguments
fn add_verbosity_args(cmd: &mut TokioCommand, args: &Args) {
    if args.verbose_level > 0 {
        let v_flag = format!("-{}", "v".repeat(args.verbose_level as usize));
        cmd.arg(&v_flag);
    }
    if args.quiet {
        cmd.arg("--quiet");
    }
}

/// Add output option arguments
fn add_output_args(cmd: &mut TokioCommand, args: &Args) {
    if let Some(ref format) = args.message_format {
        cmd.arg("--message-format").arg(format);
    }
    if let Some(ref color) = args.color {
        cmd.arg("--color").arg(color);
    }
    if args.unit_graph {
        cmd.arg("--unit-graph");
    }
    if let Some(ref timings) = args.timings {
        if timings == "true" {
            cmd.arg("--timings");
        } else {
            cmd.arg(format!("--timings={timings}"));
        }
    }
}

/// Add dependency option arguments
fn add_dependency_args(cmd: &mut TokioCommand, args: &Args) {
    if args.ignore_rust_version {
        cmd.arg("--ignore-rust-version");
    }
    if args.locked {
        cmd.arg("--locked");
    }
    if args.offline {
        cmd.arg("--offline");
    }
    if args.frozen {
        cmd.arg("--frozen");
    }
    if let Some(ref lockfile) = args.lockfile_path {
        cmd.arg("--lockfile-path").arg(lockfile);
    }
}

/// Add build configuration arguments
fn add_build_config_args(cmd: &mut TokioCommand, args: &Args) {
    if let Some(ref jobs) = args.jobs {
        cmd.arg("--jobs").arg(jobs);
    }
    if args.keep_going {
        cmd.arg("--keep-going");
    }
    if args.future_incompat_report {
        cmd.arg("--future-incompat-report");
    }
    if args.no_embed_metadata {
        cmd.arg("-Zno-embed-metadata");
    }
    if let Some(ref target_dir) = args.cargo_target_dir {
        cmd.arg("--target-dir").arg(target_dir);
    }
    if let Some(ref artifact_dir) = args.artifact_dir {
        cmd.arg("--artifact-dir").arg(artifact_dir);
    }
    if args.no_run {
        cmd.arg("--no-run");
    }
    if args.no_fail_fast {
        cmd.arg("--no-fail-fast");
    }
    if args.doc_tests {
        cmd.arg("--doc");
    }
}

/// Print environment variables
fn print_env_vars(env: &HashMap<String, String>) {
    if env.is_empty() {
        return;
    }

    color::print_env_header();
    let mut keys: Vec<_> = env.keys().collect();
    keys.sort();

    for key in keys {
        if let Some(value) = env.get(key) {
            println!("{}", color::format_env(key, value));
        }
    }
}

/// Install Rust target if needed
/// Returns Ok(true) if build-std is required, Ok(false) otherwise
pub async fn ensure_target_installed(target: &str, toolchain: Option<&str>) -> Result<bool> {
    if is_custom_target_path(target) {
        return Ok(false);
    }

    // Check if target is installed
    let mut cmd = TokioCommand::new("rustup");
    cmd.arg("target").arg("list").arg("--installed");

    if let Some(tc) = toolchain {
        cmd.arg("--toolchain").arg(tc);
    }

    let output = run_command_output(&mut cmd, "rustup").await?;
    let installed = String::from_utf8_lossy(&output.stdout);

    if installed.lines().any(|line| line.trim() == target) {
        return Ok(false);
    }

    // Check if target is available
    let mut cmd = TokioCommand::new("rustup");
    cmd.arg("target").arg("list");

    if let Some(tc) = toolchain {
        cmd.arg("--toolchain").arg(tc);
    }

    let output = run_command_output(&mut cmd, "rustup").await?;
    let available = String::from_utf8_lossy(&output.stdout);

    // A line names a target and may add "(installed)"
    if available
        .lines()
        .any(|line| line.split_whitespace().next() == Some(target))
    {
        // Install target
        color::log_info(&format!(
            "Installing Rust target: {}",
            color::yellow(target)
        ));

        let mut cmd = TokioCommand::new("rustup");
        cmd.arg("target").arg("add").arg(target);

        if let Some(tc) = toolchain {
            cmd.arg("--toolchain").arg(tc);
        }

        let status = run_command(&mut cmd, "rustup").await?;
        if !status.success() {
            return Err(CrossError::TargetInstallFailed {
                target: target.to_string(),
            });
        }
        return Ok(false);
    }

    // Check if target exists in rustc (requires build-std)
    let mut cmd = TokioCommand::new("rustc");
    cmd.args(["--print=target-list"]);
    if let Some(tc) = toolchain {
        // The variable reaches the proxy of rustup and leaves a rustc of
        // another source alone: the list has to come from the toolchain
        // cargo runs with, which may know other targets than the default one
        cmd.env("RUSTUP_TOOLCHAIN", tc);
    }
    let output = run_command_output(&mut cmd, "rustc").await?;

    let targets = String::from_utf8_lossy(&output.stdout);
    if targets.lines().any(|line| line.trim() == target) {
        color::log_info(&format!(
            "Target {} not available in rustup but exists in rustc, using build-std",
            color::yellow(target)
        ));
        return Ok(true);
    }

    // A name rustup and rustc both do not know: misspelt, most of the time
    Err(CrossError::UnknownTarget {
        target: target.to_string(),
    })
}

/// Whether the user passes `-Z build-std` on to cargo
pub fn z_flag_build_std(args: &Args) -> bool {
    args.cargo_z_flags
        .iter()
        .any(|flag| flag.starts_with("build-std"))
}

/// Whether the build goes through `-Z build-std`, which needs the sources
/// of the standard library: through the options of cargo-cross or through a
/// `-Z` flag passed on to cargo
pub fn wants_build_std(args: &Args, cross_env: &CrossEnv) -> bool {
    z_flag_build_std(args)
        || args.build_std.is_some()
        || args.panic_immediate_abort
        || cross_env.build_std.is_some()
}

/// Add rust-src component if needed for build-std
pub async fn ensure_rust_src(target: &str, toolchain: Option<&str>) -> Result<()> {
    let toolchain_info = toolchain
        .map(|t| format!(" and toolchain: {}", color::yellow(t)))
        .unwrap_or_default();
    color::log_info(&format!(
        "Adding rust-src component for target: {}{}",
        color::yellow(target),
        toolchain_info
    ));

    let mut cmd = TokioCommand::new("rustup");
    cmd.arg("component").arg("add").arg("rust-src");

    if !is_custom_target_path(target) {
        cmd.arg("--target").arg(target);
    }

    if let Some(tc) = toolchain {
        cmd.arg("--toolchain").arg(tc);
    }

    let status = run_command(&mut cmd, "rustup").await?;
    if !status.success() {
        color::log_warning("Failed to add rust-src component, build-std may not work");
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{Args, BuildArgs, Command};
    use crate::config::get_target_config;
    use crate::env::CrossEnv;
    use crate::platform::render_cmake_toolchain_file;
    use std::path::{Path, PathBuf};

    fn rendered_cargo_command(command: Command, build: BuildArgs) -> String {
        let args = Args {
            toolchain: None,
            command,
            targets: vec!["x86_64-unknown-linux-gnu".to_string()],
            no_cargo_target: true,
            init_runner: false,
            cross_make_version: "test".to_string(),
            cross_compiler_dir: std::env::temp_dir(),
            build,
        };
        let command = build_cargo_command(
            "x86_64-unknown-linux-gnu",
            &args,
            &CrossEnv::new(),
            true,
            std::iter::empty::<&str>(),
        );
        format_command_from_cmd(&command)
    }

    #[test]
    fn test_build_std_through_a_z_flag_needs_the_sources_too() {
        let with = |build| Args {
            toolchain: None,
            command: Command::build(),
            targets: vec!["x86_64-unknown-linux-gnu".to_string()],
            no_cargo_target: true,
            init_runner: false,
            cross_make_version: "test".to_string(),
            cross_compiler_dir: std::env::temp_dir(),
            build,
        };
        let plain = with(BuildArgs::default_for_host());
        assert!(!wants_build_std(&plain, &CrossEnv::new()));

        // A `-Z` flag of another kind leaves the standard library alone
        let mut build = BuildArgs::default_for_host();
        build.cargo_z_flags = vec!["unstable-options".to_string()];
        assert!(!wants_build_std(&with(build), &CrossEnv::new()));

        let mut build = BuildArgs::default_for_host();
        build.cargo_z_flags = vec!["build-std=core,alloc".to_string()];
        assert!(wants_build_std(&with(build), &CrossEnv::new()));

        let mut cross_env = CrossEnv::new();
        cross_env.set_build_std("std");
        assert!(wants_build_std(&plain, &cross_env));
    }

    #[test]
    fn test_default_profile_is_left_to_cargo() {
        for command in [Command::build(), Command::test(), Command::bench()] {
            let rendered = rendered_cargo_command(command, BuildArgs::default_for_host());
            assert!(!rendered.contains("--profile"));
            assert!(!rendered.contains("--release"));
        }
    }

    #[test]
    fn test_explicit_profile_is_forwarded() {
        let rendered = rendered_cargo_command(
            Command::test(),
            BuildArgs {
                profile: Some("custom".to_string()),
                ..BuildArgs::default_for_host()
            },
        );
        assert!(rendered.contains("--profile custom"));
    }

    #[test]
    fn test_cargo_directory_precedes_subcommand() {
        let rendered = rendered_cargo_command(
            Command::build(),
            BuildArgs {
                cargo_cwd: Some(PathBuf::from("workspace")),
                ..BuildArgs::default_for_host()
            },
        );

        assert!(rendered.starts_with("cargo -C workspace build"));
    }

    #[test]
    fn test_repeatable_selection_options_are_forwarded() {
        let rendered = rendered_cargo_command(
            Command::build(),
            BuildArgs {
                package: vec!["first".to_string(), "second".to_string()],
                features: vec!["serde".to_string(), "json".to_string()],
                bin_target: vec!["one".to_string(), "two".to_string()],
                ..BuildArgs::default_for_host()
            },
        );
        assert!(rendered.contains("--package first --package second"));
        assert!(rendered.contains("--features serde --features json"));
        assert!(rendered.contains("--bin one --bin two"));
    }

    #[test]
    fn test_test_specific_options_are_forwarded() {
        let rendered = rendered_cargo_command(
            Command::test(),
            BuildArgs {
                no_run: true,
                no_fail_fast: true,
                doc_tests: true,
                unit_graph: true,
                ..BuildArgs::default_for_host()
            },
        );
        assert!(rendered.contains("--unit-graph"));
        assert!(rendered.contains("--no-run"));
        assert!(rendered.contains("--no-fail-fast"));
        assert!(rendered.contains("--doc"));
    }

    #[test]
    fn test_configured_rustc_wrapper_is_added_to_environment() {
        let args = Args {
            toolchain: None,
            command: Command::build(),
            targets: vec!["x86_64-unknown-linux-gnu".to_string()],
            no_cargo_target: true,
            init_runner: false,
            cross_make_version: "test".to_string(),
            cross_compiler_dir: std::env::temp_dir(),
            build: BuildArgs {
                rustc_wrapper: Some(PathBuf::from("/usr/bin/cachepot")),
                ..BuildArgs::default_for_host()
            },
        };
        let mut env = HashMap::new();

        add_wrapper_env(&mut env, &args);

        assert_eq!(
            env.get("RUSTC_WRAPPER").map(String::as_str),
            Some("/usr/bin/cachepot")
        );
    }

    #[test]
    fn test_a_flag_with_a_space_in_it_makes_the_cc_crate_read_the_shell_way() {
        let target = "testflags-unknown-linux-gnu";
        let args = Args {
            toolchain: None,
            command: Command::build(),
            targets: vec![target.to_string()],
            no_cargo_target: false,
            init_runner: false,
            cross_make_version: "test".to_string(),
            cross_compiler_dir: std::env::temp_dir(),
            build: BuildArgs::default_for_host(),
        };
        let environment = |cross_env: &CrossEnv, args: &Args| {
            build_cargo_env(target, args, cross_env, &HostPlatform::detect(), false).unwrap()
        };
        let flag =
            |env: &HashMap<String, String>| env.get("CFLAGS_testflags_unknown_linux_gnu").cloned();

        // The path of the SDK in a directory with a space in its name
        let mut cross_env = CrossEnv::new();
        cross_env.add_cflag("/tmp/tool chains/sdk/include");
        let env = environment(&cross_env, &args);
        assert_eq!(
            flag(&env).as_deref(),
            Some("'/tmp/tool chains/sdk/include'")
        );
        assert_eq!(
            env.get("CC_SHELL_ESCAPED_FLAGS").map(String::as_str),
            Some("1")
        );

        // Without such a flag the cc crate splits on whitespace, as it does
        // by default
        let mut cross_env = CrossEnv::new();
        cross_env.add_cflag("-fPIC");
        let env = environment(&cross_env, &args);
        assert_eq!(flag(&env).as_deref(), Some("-fPIC"));
        assert!(!env.contains_key("CC_SHELL_ESCAPED_FLAGS"));

        // The user asked for the shell way: a backslash is kept as it is then
        let args = Args {
            build: BuildArgs {
                cc_shell_escaped_flags: true,
                ..BuildArgs::default_for_host()
            },
            ..args
        };
        let mut cross_env = CrossEnv::new();
        cross_env.add_cflag(r"-isystemC:\Users\me\sdk\include");
        let env = environment(&cross_env, &args);
        assert_eq!(
            shlex::split(&flag(&env).unwrap()),
            Some(vec![r"-isystemC:\Users\me\sdk\include".to_string()])
        );
    }

    #[test]
    fn test_custom_target_uses_file_stem_for_cargo_environment() {
        let args = Args {
            toolchain: None,
            command: Command::build(),
            targets: vec!["targets/MyBoard.json".to_string()],
            no_cargo_target: false,
            init_runner: false,
            cross_make_version: "test".to_string(),
            cross_compiler_dir: std::env::temp_dir(),
            build: BuildArgs::default_for_host(),
        };
        let mut cross_env = CrossEnv::new();
        cross_env.set_linker("custom-linker");
        let env = build_cargo_env(
            "targets/MyBoard.json",
            &args,
            &cross_env,
            &HostPlatform::detect(),
            false,
        )
        .unwrap();

        assert_eq!(
            env.get("CARGO_TARGET_MYBOARD_LINKER").map(String::as_str),
            Some("custom-linker")
        );
        assert!(!env.keys().any(|key| key.contains(".JSON")));
    }

    #[test]
    fn test_cmake_gets_an_argument_with_a_space_in_it_whole() {
        let target_config = get_target_config("x86_64-pc-windows-msvc").unwrap();
        let include = "/tool chains/msvc-sdk/splat/crt/include";
        let mut env = CrossEnv::new();
        env.set_cc("/tool chains/clang/bin/clang-cl");
        env.add_cflag("--target=x86_64-pc-windows-msvc");
        env.add_cflag(include);
        env.add_cxxflag(include);
        env.add_cxxflag("-Xclang");

        let rendered = render_cmake_toolchain_file(target_config, &env);

        // The argument is looked for behind a space, so that one in quotes
        // already stays as it is
        assert!(rendered.contains(r#"set(_cargo_cross_flags " ${CMAKE_C_FLAGS}")"#));
        assert!(rendered.contains(
            r##"string(REPLACE " /tool chains/msvc-sdk/splat/crt/include" " \"/tool chains/msvc-sdk/splat/crt/include\"" _cargo_cross_flags "${_cargo_cross_flags}")"##
        ));
        assert!(rendered.contains(r#"string(STRIP "${_cargo_cross_flags}" CMAKE_C_FLAGS)"#));
        assert!(rendered.contains(r#"set(_cargo_cross_flags " ${CMAKE_CXX_FLAGS}")"#));
        assert!(rendered.contains(r#"string(STRIP "${_cargo_cross_flags}" CMAKE_CXX_FLAGS)"#));

        // Without an argument with a space in it nothing is rewritten
        let mut env = CrossEnv::new();
        env.set_cc("clang-cl");
        env.add_cflag("--target=x86_64-pc-windows-msvc");
        env.add_cflag("-Xclang");
        let rendered = render_cmake_toolchain_file(target_config, &env);
        assert!(!rendered.contains("_cargo_cross_flags"));
    }

    // A path of Windows has backslashes. In the source of a file of CMake a
    // backslash starts an escape sequence, and `\U` the one of a character of
    // Unicode: written as it is, the line made the toolchain file one CMake
    // refuses to read.
    #[test]
    fn test_the_toolchain_file_doubles_the_backslashes_of_a_path_of_windows() {
        let target_config = get_target_config("x86_64-pc-windows-msvc").unwrap();
        let include = r"C:\tool chains\msvc-sdk\splat\crt\include";
        let mut env = CrossEnv::new();
        env.set_cc("clang-cl");
        env.add_cflag("--target=x86_64-pc-windows-msvc");
        env.add_cflag("-Xclang");
        env.add_cflag(include);

        let rendered = render_cmake_toolchain_file(target_config, &env);

        assert!(rendered.contains(
            r##"string(REPLACE " C:\\tool chains\\msvc-sdk\\splat\\crt\\include" " \"C:\\tool chains\\msvc-sdk\\splat\\crt\\include\"" _cargo_cross_flags "${_cargo_cross_flags}")"##
        ));
    }

    // The test needs CMake; where it is not installed the test says nothing
    #[test]
    fn test_cmake_reads_the_toolchain_file_of_a_host_of_windows() {
        let cmake = |arguments: &[String]| {
            std::process::Command::new("cmake")
                .args(arguments)
                .output()
                .expect("CMake starts")
        };
        if !cmake(&["--version".to_string()]).status.success() {
            return;
        }
        let target_config = get_target_config("x86_64-pc-windows-msvc").unwrap();
        let include = r"C:\tool chains\msvc-sdk\splat\crt\include";
        let mut env = CrossEnv::new();
        env.set_cc("clang-cl");
        env.add_cflag("--target=x86_64-pc-windows-msvc");
        env.add_cflag("-Xclang");
        env.add_cflag(include);
        let mut content = render_cmake_toolchain_file(target_config, &env);
        content.push_str("message(STATUS \"[${CMAKE_C_FLAGS}]\")\n");
        let directory = std::env::temp_dir().join(format!(
            "cargo-cross-toolchain-{}-windows-path",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let file = directory.join("toolchain.cmake");
        std::fs::write(&file, content).unwrap();

        // The flags as the cmake crate hands them over: joined by spaces
        let output = cmake(&[
            format!("-DCMAKE_C_FLAGS=--target=x86_64-pc-windows-msvc -Xclang {include}"),
            "-P".to_string(),
            file.display().to_string(),
        ]);
        let _ = std::fs::remove_dir_all(&directory);

        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{stderr}");
        assert!(
            stdout.contains(&format!(
                "[--target=x86_64-pc-windows-msvc -Xclang \"{include}\"]"
            )),
            "{stdout}"
        );
    }

    // A toolchain file with every part it can have besides the settings of a
    // target of the MSVC ABI, which the test above covers: a path with a space
    // in it, the roots, the flags of the linkers.
    // The tests that compare strings did not see a semicolon behind a command,
    // which CMake refuses to read: so CMake reads the file here, on each host
    // the unit tests run on
    #[test]
    fn test_cmake_reads_a_toolchain_file_with_every_part() {
        let cmake = |arguments: &[String]| {
            std::process::Command::new("cmake")
                .args(arguments)
                .output()
                .expect("CMake starts")
        };
        if !cmake(&["--version".to_string()]).status.success() {
            return;
        }
        let target_config = get_target_config("x86_64-unknown-linux-musl").unwrap();
        let mut env = CrossEnv::new();
        env.set_sysroot(std::path::Path::new("/tool chains/x86_64-linux-musl/cross"));
        env.add_cflag("-O2");
        env.add_cflag("-isystem/tool chains/sdk/include");
        env.add_cxxflag("-isystem/tool chains/sdk/include");
        // The form the MSVC targets give a library directory of the SDK in
        env.add_cmake_link_flag("/libpath:\"/tool chains/sdk/lib\"".to_string());
        let mut content = render_cmake_toolchain_file(target_config, &env);
        content.push_str(
            "message(STATUS \"[${CMAKE_C_FLAGS}][${CMAKE_CXX_FLAGS}][${CMAKE_EXE_LINKER_FLAGS}]\")\n",
        );
        let directory = std::env::temp_dir().join(format!(
            "cargo-cross-toolchain-{}-every-part",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let file = directory.join("toolchain.cmake");
        std::fs::write(&file, content).unwrap();

        // The flags as the cmake crate hands them over
        let output = cmake(&[
            "-DCMAKE_C_FLAGS=-O2 -isystem/tool chains/sdk/include --target=x86_64-pc-windows-gnu"
                .to_string(),
            "-DCMAKE_CXX_FLAGS=-O2 -isystem/tool chains/sdk/include".to_string(),
            "-P".to_string(),
            file.display().to_string(),
        ]);
        let _ = std::fs::remove_dir_all(&directory);

        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{stderr}");
        assert!(
            stdout.contains(
                "[-O2 \"-isystem/tool chains/sdk/include\" --target=x86_64-pc-windows-gnu]"
            ),
            "{stdout}"
        );
        assert!(
            stdout.contains("[-O2 \"-isystem/tool chains/sdk/include\"]"),
            "{stdout}"
        );
        assert!(
            stdout.contains("[ /libpath:\"/tool chains/sdk/lib\"]"),
            "{stdout}"
        );
    }

    // A target of Windows names its resource compiler by name, as the other
    // tools. A bare name is looked up in the directories of the toolchain and
    // written as a path, so that a later build finds it without the
    // environment; found nowhere, it stays a name for the path of the
    // environment. A target that names none leaves the search of CMake alone.
    #[test]
    fn test_the_toolchain_file_names_the_resource_compiler_of_the_target() {
        let target_config = get_target_config("x86_64-pc-windows-gnullvm").unwrap();
        let directory =
            std::env::temp_dir().join(format!("cargo-cross-rc-compiler-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let windres = directory.join("x86_64-w64-mingw32-windres");
        std::fs::write(&windres, "windres").unwrap();
        let mut env = CrossEnv::new();
        env.add_path(&directory);
        env.set_cmake_rc_compiler("x86_64-w64-mingw32-windres");
        let rendered = render_cmake_toolchain_file(target_config, &env);

        assert!(
            rendered.contains(&format!(
                "set(CMAKE_RC_COMPILER \"{}\" CACHE FILEPATH \"RC compiler\" FORCE)",
                // the path as the file writes it: with forward slashes
                windres.display().to_string().replace('\\', "/")
            )),
            "{rendered}"
        );
        let _ = std::fs::remove_dir_all(&directory);

        let rendered = render_cmake_toolchain_file(target_config, &CrossEnv::new());
        assert!(!rendered.contains("CMAKE_RC_COMPILER"), "{rendered}");
    }

    // The cmake crate gives CMake a resource compiler on its command line,
    // named after the C compiler with gcc replaced by windres: for a compiler
    // whose name has no gcc in it that is the compiler itself. The toolchain
    // file overwrites that entry of the cache with the windres of the
    // toolchain: a variable alone would cover it for the project, but the
    // platform information of the compiler would never match the cache, and
    // CMake would configure again without end. CMake reads it so here.
    // The test needs CMake; where it is not installed the test says nothing
    #[test]
    fn test_cmake_takes_the_resource_compiler_of_the_toolchain_file_over_its_command_line() {
        let cmake = |arguments: &[String]| {
            std::process::Command::new("cmake")
                .args(arguments)
                .output()
                .expect("CMake starts")
        };
        if !cmake(&["--version".to_string()]).status.success() {
            return;
        }
        let target_config = get_target_config("x86_64-pc-windows-gnullvm").unwrap();
        let mut env = CrossEnv::new();
        env.set_cmake_rc_compiler("/tool chains/clang/bin/x86_64-w64-mingw32-windres");
        let mut content = render_cmake_toolchain_file(target_config, &env);
        content.push_str("message(STATUS \"[${CMAKE_RC_COMPILER}][$CACHE{CMAKE_RC_COMPILER}]\")\n");
        let directory = std::env::temp_dir().join(format!(
            "cargo-cross-toolchain-{}-resource-compiler-read",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let file = directory.join("toolchain.cmake");
        std::fs::write(&file, content).unwrap();

        // the argument the cmake crate gives for a compiler that is not gcc
        let output = cmake(&[
            "-DCMAKE_RC_COMPILER=/tool chains/clang/bin/x86_64-w64-mingw32-clang".to_string(),
            "-P".to_string(),
            file.display().to_string(),
        ]);
        let _ = std::fs::remove_dir_all(&directory);

        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{stderr}");
        // the entry of the cache is the windres too: the compiler of the
        // command line is gone
        assert!(
            stdout.contains(
                "[/tool chains/clang/bin/x86_64-w64-mingw32-windres][/tool chains/clang/bin/x86_64-w64-mingw32-windres]"
            ),
            "{stdout}"
        );
    }

    // The tools CMake archives a library built with interprocedural
    // optimization with, by name as the archiver and the indexer of the
    // target are: CMake looks for llvm-ar and llvm-ranlib behind the prefix
    // of the compiler, names the toolchain does not have, and takes LTO for
    // unsupported without them. A bare name is written as the path of the
    // tool in the directories of the toolchain. A target that names none
    // leaves the search of CMake alone.
    #[test]
    fn test_the_toolchain_file_names_the_archivers_of_interprocedural_optimization() {
        let target_config = get_target_config("x86_64-pc-windows-gnullvm").unwrap();
        let directory =
            std::env::temp_dir().join(format!("cargo-cross-ipo-archivers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let ar = directory.join("x86_64-w64-mingw32-ar");
        let ranlib = directory.join("x86_64-w64-mingw32-ranlib");
        std::fs::write(&ar, "ar").unwrap();
        std::fs::write(&ranlib, "ranlib").unwrap();
        let mut env = CrossEnv::new();
        env.add_path(&directory);
        env.set_cmake_compiler_ar("x86_64-w64-mingw32-ar");
        env.set_cmake_compiler_ranlib("x86_64-w64-mingw32-ranlib");
        let rendered = render_cmake_toolchain_file(target_config, &env);
        let _ = std::fs::remove_dir_all(&directory);

        for language in ["C", "CXX"] {
            assert!(
                rendered.contains(&format!(
                    "set(CMAKE_{language}_COMPILER_AR \"{}\")",
                    // the path as the file writes it: with forward slashes
                    ar.display().to_string().replace('\\', "/")
                )),
                "{rendered}"
            );
            assert!(
                rendered.contains(&format!(
                    "set(CMAKE_{language}_COMPILER_RANLIB \"{}\")",
                    ranlib.display().to_string().replace('\\', "/")
                )),
                "{rendered}"
            );
        }

        let rendered = render_cmake_toolchain_file(target_config, &CrossEnv::new());
        assert!(!rendered.contains("_COMPILER_AR"), "{rendered}");
        assert!(!rendered.contains("_COMPILER_RANLIB"), "{rendered}");
    }

    // The variables are read for each language of the project. The test needs
    // CMake; where it is not installed the test says nothing
    #[test]
    fn test_cmake_reads_the_archivers_of_interprocedural_optimization() {
        let cmake = |arguments: &[String]| {
            std::process::Command::new("cmake")
                .args(arguments)
                .output()
                .expect("CMake starts")
        };
        if !cmake(&["--version".to_string()]).status.success() {
            return;
        }
        let target_config = get_target_config("x86_64-pc-windows-gnullvm").unwrap();
        let mut env = CrossEnv::new();
        env.set_cmake_compiler_ar("/tool chains/clang/bin/x86_64-w64-mingw32-ar");
        env.set_cmake_compiler_ranlib("/tool chains/clang/bin/x86_64-w64-mingw32-ranlib");
        let mut content = render_cmake_toolchain_file(target_config, &env);
        content.push_str(
            "message(STATUS \"[${CMAKE_C_COMPILER_AR}][${CMAKE_CXX_COMPILER_AR}][${CMAKE_C_COMPILER_RANLIB}][${CMAKE_CXX_COMPILER_RANLIB}]\")\n",
        );
        let directory = std::env::temp_dir().join(format!(
            "cargo-cross-toolchain-{}-archivers-read",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let file = directory.join("toolchain.cmake");
        std::fs::write(&file, content).unwrap();
        let output = cmake(&["-P".to_string(), file.display().to_string()]);
        let _ = std::fs::remove_dir_all(&directory);

        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{stderr}");
        let ar = "/tool chains/clang/bin/x86_64-w64-mingw32-ar";
        let ranlib = "/tool chains/clang/bin/x86_64-w64-mingw32-ranlib";
        assert!(
            stdout.contains(&format!("[{ar}][{ar}][{ranlib}][{ranlib}]")),
            "{stdout}"
        );
    }

    // The tests of CMake build in projects of their own, which get the flags
    // of the cc crate neither from the environment nor from the command line.
    // A target of the MSVC ABI names the target of the compiler, which CMake
    // passes itself, for each language. A target that names none has no such
    // line.
    #[test]
    fn test_the_toolchain_file_names_the_target_of_the_compiler() {
        let target_config = get_target_config("aarch64-pc-windows-msvc").unwrap();
        let mut env = CrossEnv::new();
        env.set_cmake_compiler_target("aarch64-pc-windows-msvc");
        let rendered = render_cmake_toolchain_file(target_config, &env);

        for language in ["C", "CXX"] {
            assert!(
                rendered.contains(&format!(
                    "set(CMAKE_{language}_COMPILER_TARGET \"aarch64-pc-windows-msvc\")"
                )),
                "{rendered}"
            );
        }

        let rendered = render_cmake_toolchain_file(target_config, &CrossEnv::new());
        assert!(!rendered.contains("_COMPILER_TARGET"), "{rendered}");
    }

    // The test needs CMake; where it is not installed the test says nothing
    #[test]
    fn test_cmake_reads_the_target_of_the_compiler() {
        let cmake = |arguments: &[String]| {
            std::process::Command::new("cmake")
                .args(arguments)
                .output()
                .expect("CMake starts")
        };
        if !cmake(&["--version".to_string()]).status.success() {
            return;
        }
        let target_config = get_target_config("aarch64-pc-windows-msvc").unwrap();
        let mut env = CrossEnv::new();
        env.set_cmake_compiler_target("aarch64-pc-windows-msvc");
        let mut content = render_cmake_toolchain_file(target_config, &env);
        content.push_str(
            "message(STATUS \"[${CMAKE_C_COMPILER_TARGET}][${CMAKE_CXX_COMPILER_TARGET}]\")\n",
        );
        let directory = std::env::temp_dir().join(format!(
            "cargo-cross-toolchain-{}-compiler-target-read",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let file = directory.join("toolchain.cmake");
        std::fs::write(&file, content).unwrap();
        let output = cmake(&["-P".to_string(), file.display().to_string()]);
        let _ = std::fs::remove_dir_all(&directory);

        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{stderr}");
        assert!(
            stdout.contains("[aarch64-pc-windows-msvc][aarch64-pc-windows-msvc]"),
            "{stdout}"
        );
    }

    #[test]
    fn test_render_cmake_toolchain_file_for_freebsd() {
        let mut env = CrossEnv::new();
        env.set_cc("C:/toolchains/freebsd/bin/x86_64-unknown-freebsd13-gcc.exe");
        env.set_cxx("C:/toolchains/freebsd/bin/x86_64-unknown-freebsd13-g++.exe");
        env.set_ar("C:/toolchains/freebsd/bin/x86_64-unknown-freebsd13-ar.exe");
        env.set_ranlib("C:/toolchains/freebsd/bin/x86_64-unknown-freebsd13-ranlib.exe");
        env.set_linker("C:/toolchains/freebsd/bin/x86_64-unknown-freebsd13-gcc.exe");
        env.set_sysroot(PathBuf::from(
            "C:/toolchains/freebsd/x86_64-unknown-freebsd13",
        ));

        let target_config = get_target_config("x86_64-unknown-freebsd").unwrap();
        let rendered = render_cmake_toolchain_file(target_config, &env);

        assert!(rendered.contains("set(CMAKE_SYSTEM_NAME \"FreeBSD\")"));
        assert!(rendered.contains("set(CMAKE_SYSTEM_PROCESSOR \"amd64\")"));
        assert!(rendered.contains(
            "set(CMAKE_C_COMPILER \"C:/toolchains/freebsd/bin/x86_64-unknown-freebsd13-gcc.exe\")"
        ));
        assert!(rendered.contains(
            "set(CMAKE_RANLIB \"C:/toolchains/freebsd/bin/x86_64-unknown-freebsd13-ranlib.exe\")"
        ));
        assert!(rendered
            .contains("set(CMAKE_SYSROOT \"C:/toolchains/freebsd/x86_64-unknown-freebsd13\")"));
        assert!(rendered.contains(
            "set(CMAKE_FIND_ROOT_PATH \"C:/toolchains/freebsd/x86_64-unknown-freebsd13\")"
        ));
        assert!(rendered.contains("set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM \"NEVER\")"));
        assert!(rendered.contains("set(CMAKE_FIND_ROOT_PATH_MODE_LIBRARY \"ONLY\")"));
        assert!(rendered.contains("set(CMAKE_FIND_ROOT_PATH_MODE_INCLUDE \"ONLY\")"));
        assert!(rendered.contains("set(CMAKE_FIND_ROOT_PATH_MODE_PACKAGE \"ONLY\")"));
        // The search paths the user names join the roots, from the command
        // line of CMake and from its environment alike. The list of the
        // environment becomes a list of CMake first: a list of paths
        // separated by colons is not one, `.../out:` would be a root that
        // does not exist
        assert!(rendered.contains(concat!(
            "foreach(_cargo_cross_paths CMAKE_PREFIX_PATH CMAKE_INCLUDE_PATH CMAKE_LIBRARY_PATH)\n",
            "    file(TO_CMAKE_PATH \"$ENV{${_cargo_cross_paths}}\" _cargo_cross_from_environment)\n",
            "    string(APPEND CMAKE_FIND_ROOT_PATH \";$CACHE{${_cargo_cross_paths}};${_cargo_cross_from_environment}\")\n",
            "endforeach()\n",
            "unset(_cargo_cross_paths)\n",
            "unset(_cargo_cross_from_environment)",
        )));
        assert!(!rendered.contains("CMAKE_TRY_COMPILE_TARGET_TYPE"));
    }

    #[test]
    fn test_render_cmake_toolchain_file_keeps_the_search_of_the_host_for_a_target_without_sysroot()
    {
        let mut env = CrossEnv::new();
        env.set_cc("/toolchains/clang/bin/clang-cl");
        env.set_cxx("/toolchains/clang/bin/clang-cl");

        let target_config = get_target_config("x86_64-pc-windows-msvc").unwrap();
        let rendered = render_cmake_toolchain_file(target_config, &env);

        // The libraries of the SDK reach the linker by its flags, and the
        // headers of the SDK the compiler by its arguments: nothing is looked
        // up, so the search stays as it is
        assert!(!rendered.contains("CMAKE_SYSROOT"));
        assert!(!rendered.contains("CMAKE_FIND_ROOT_PATH"));
    }

    #[test]
    fn test_render_cmake_toolchain_file_leaves_the_sdk_of_apple_to_cmake() {
        let mut env = CrossEnv::new();
        env.set_cc("/toolchains/osxcross/bin/o64-clang");
        env.set_sdkroot(PathBuf::from("/toolchains/osxcross/SDK"));

        let target_config = get_target_config("x86_64-apple-darwin").unwrap();
        let rendered = render_cmake_toolchain_file(target_config, &env);

        // CMake finds the frameworks and the headers of an Apple system
        // through CMAKE_OSX_SYSROOT on its own
        assert!(rendered.contains("set(CMAKE_OSX_SYSROOT \"/toolchains/osxcross/SDK\")"));
        assert!(!rendered.contains("CMAKE_FIND_ROOT_PATH"));
    }

    #[test]
    fn test_render_cmake_toolchain_file_hands_the_link_flags_to_every_linker() {
        let mut env = CrossEnv::new();
        env.set_cc("/toolchains/clang/bin/clang-cl");
        env.set_ar("/toolchains/clang/bin/llvm-ar");
        env.set_cmake_ar(PathBuf::from("/toolchains/clang/cmake-bin/llvm-lib"));
        env.add_cmake_link_flag("/libpath:\"/sdk/crt/lib/x86_64\"".to_string());
        env.add_cmake_link_flag("/libpath:\"/sdk/sdk/lib/um/x86_64\"".to_string());
        env.set_cmake_try_compile_configuration("Release");
        env.set_cmake_msvc_runtime_library("MultiThreadedDLL");
        env.add_cmake_cxx_flag("/EHsc");

        let target_config = get_target_config("x86_64-pc-windows-msvc").unwrap();
        let rendered = render_cmake_toolchain_file(target_config, &env);

        assert!(rendered.contains("set(CMAKE_AR \"/toolchains/clang/cmake-bin/llvm-lib\")"));
        assert!(!rendered.contains("llvm-ar"));
        assert!(rendered.contains("set(CMAKE_MSVC_RUNTIME_LIBRARY \"MultiThreadedDLL\")"));
        assert!(rendered.contains("set(CMAKE_CXX_FLAGS \"${CMAKE_CXX_FLAGS} /EHsc\")"));
        for kind in ["EXE", "SHARED", "MODULE"] {
            assert!(rendered.contains(&format!(
                "set(CMAKE_{kind}_LINKER_FLAGS \"${{CMAKE_{kind}_LINKER_FLAGS}} ${{_cargo_cross_link_flags}}\")"
            )));
        }
        assert!(rendered.contains(
            "set(_cargo_cross_link_flags \"/libpath:\\\"/sdk/crt/lib/x86_64\\\" /libpath:\\\"/sdk/sdk/lib/um/x86_64\\\"\")"
        ));
        assert!(rendered.contains("unset(_cargo_cross_link_flags)"));
        assert!(rendered.contains("set(CMAKE_TRY_COMPILE_CONFIGURATION \"Release\")"));

        // A toolchain whose compiler knows its libraries gets no such flags
        let rendered = render_cmake_toolchain_file(target_config, &CrossEnv::new());
        assert!(!rendered.contains("_cargo_cross_link_flags"));
        assert!(!rendered.contains("CMAKE_TRY_COMPILE_CONFIGURATION"));
        assert!(!rendered.contains("CMAKE_MSVC_RUNTIME_LIBRARY"));
        assert!(!rendered.contains("CMAKE_CXX_FLAGS"));
    }

    #[test]
    fn test_render_cmake_toolchain_file_for_darwin_sets_osx_values() {
        let mut env = CrossEnv::new();
        env.set_sdkroot(PathBuf::from("/opt/MacOSX.sdk"));

        let target_config = get_target_config("aarch64-apple-darwin").unwrap();
        let rendered = render_cmake_toolchain_file(target_config, &env);

        assert!(rendered.contains("set(CMAKE_SYSTEM_NAME \"Darwin\")"));
        assert!(rendered.contains("set(CMAKE_SYSTEM_PROCESSOR \"arm64\")"));
        assert!(rendered.contains("set(CMAKE_OSX_ARCHITECTURES \"arm64\")"));
        assert!(rendered.contains("set(CMAKE_OSX_SYSROOT \"/opt/MacOSX.sdk\")"));
    }

    #[test]
    fn test_render_cmake_toolchain_file_for_netbsd_matches_cmake_rs_mapping() {
        let target_config = get_target_config("x86_64-unknown-netbsd").unwrap();
        let rendered = render_cmake_toolchain_file(target_config, &CrossEnv::new());

        assert!(rendered.contains("set(CMAKE_SYSTEM_NAME \"NetBSD\")"));
        assert!(rendered.contains("set(CMAKE_SYSTEM_PROCESSOR \"x86_64\")"));
    }

    #[test]
    fn test_render_cmake_toolchain_file_for_ios_does_not_set_osx_architectures() {
        let target_config = get_target_config("aarch64-apple-ios").unwrap();
        let rendered = render_cmake_toolchain_file(target_config, &CrossEnv::new());

        assert!(rendered.contains("set(CMAKE_SYSTEM_NAME \"iOS\")"));
        assert!(rendered.contains("set(CMAKE_SYSTEM_PROCESSOR \"arm64\")"));
        assert!(!rendered.contains("CMAKE_OSX_ARCHITECTURES"));
    }

    #[test]
    fn test_render_cmake_toolchain_file_for_armv7_matches_rust_cfg_mapping() {
        let target_config = get_target_config("armv7-unknown-linux-gnueabihf").unwrap();
        let rendered = render_cmake_toolchain_file(target_config, &CrossEnv::new());

        assert!(rendered.contains("set(CMAKE_SYSTEM_NAME \"Linux\")"));
        assert!(rendered.contains("set(CMAKE_SYSTEM_PROCESSOR \"arm\")"));
    }

    #[test]
    fn test_render_cmake_toolchain_file_for_arm64e_matches_rust_cfg_mapping() {
        let target_config = get_target_config("arm64e-apple-darwin").unwrap();
        let rendered = render_cmake_toolchain_file(target_config, &CrossEnv::new());

        assert!(rendered.contains("set(CMAKE_SYSTEM_NAME \"Darwin\")"));
        assert!(rendered.contains("set(CMAKE_SYSTEM_PROCESSOR \"arm64\")"));
    }

    #[test]
    fn test_build_cargo_env_generates_target_specific_cmake_toolchain_file() {
        let temp_dir = std::env::temp_dir().join(format!(
            "cargo-cross-cmake-toolchain-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);

        let args = Args {
            toolchain: None,
            command: Command::setup(),
            targets: vec!["x86_64-unknown-freebsd".to_string()],
            no_cargo_target: false,
            init_runner: false,
            cross_make_version: "test".to_string(),
            cross_compiler_dir: temp_dir.join("toolchains"),
            build: BuildArgs {
                no_toolchain_setup: true,
                ..BuildArgs::default()
            },
        };

        let mut env = CrossEnv::new();
        env.set_cc("x86_64-unknown-freebsd13-gcc");
        env.set_cxx("x86_64-unknown-freebsd13-g++");
        env.set_ar("x86_64-unknown-freebsd13-ar");
        env.set_linker("x86_64-unknown-freebsd13-gcc");
        env.set_sysroot(temp_dir.join("sysroot"));

        let host = HostPlatform::detect();
        let build_env =
            build_cargo_env("x86_64-unknown-freebsd", &args, &env, &host, false).unwrap();

        let key = "CMAKE_TOOLCHAIN_FILE_x86_64_unknown_freebsd";
        let toolchain_path = Path::new(build_env.get(key).unwrap());
        assert!(toolchain_path.starts_with(temp_dir.join("toolchains").join("cmake")));
        assert!(toolchain_path.ends_with("x86_64-unknown-freebsd.cmake"));
        assert!(toolchain_path.exists());

        let content = std::fs::read_to_string(toolchain_path).unwrap();
        assert!(content.contains("set(CMAKE_SYSTEM_NAME \"FreeBSD\")"));
        assert!(content.contains("set(CMAKE_C_COMPILER"));

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_build_cargo_env_uses_custom_cmake_toolchain_with_target_specific_key() {
        let temp_dir = std::env::temp_dir().join(format!(
            "cargo-cross-custom-cmake-toolchain-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).unwrap();

        let custom_toolchain = temp_dir.join("android-wrapper.cmake");
        std::fs::write(&custom_toolchain, "set(ANDROID_ABI \"arm64-v8a\")\n").unwrap();

        let args = Args {
            toolchain: None,
            command: Command::setup(),
            targets: vec!["aarch64-linux-android".to_string()],
            no_cargo_target: false,
            init_runner: false,
            cross_make_version: "test".to_string(),
            cross_compiler_dir: temp_dir.join("toolchains"),
            build: BuildArgs {
                no_toolchain_setup: true,
                ..BuildArgs::default()
            },
        };

        let mut env = CrossEnv::new();
        env.set_custom_cmake_toolchain(&custom_toolchain);

        let host = HostPlatform::detect();
        let build_env =
            build_cargo_env("aarch64-linux-android", &args, &env, &host, false).unwrap();

        assert_eq!(
            build_env.get("CMAKE_TOOLCHAIN_FILE_aarch64_linux_android"),
            Some(&crate::platform::to_cmake_path(&custom_toolchain))
        );

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    // A name without its vendor, as the targets of Linux are often written,
    // is no target: the answer says that rustup and rustc do not know it,
    // and does not speak of build-std, which cannot help there
    #[tokio::test]
    async fn test_a_target_neither_rustup_nor_rustc_knows_is_said_to_be_unknown() {
        let err = ensure_target_installed("aarch64-linux-gnu", None)
            .await
            .expect_err("aarch64-linux-gnu is no target");

        assert_eq!(
            err.to_string(),
            "Target 'aarch64-linux-gnu' is in the target list of neither rustup nor rustc\n\
             Run 'rustc --print target-list' to see the names a toolchain knows"
        );
    }
}
