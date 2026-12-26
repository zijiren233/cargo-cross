//! The rustflags cargo-cross adds to a build, and the way Cargo gets them
//!
//! Cargo takes the extra flags of rustc from four mutually exclusive sources,
//! the first one that applies: `CARGO_ENCODED_RUSTFLAGS`, `RUSTFLAGS`, every
//! `target.<triple>.rustflags` and `target.<cfg>.rustflags` entry of its
//! configuration joined together, then `build.rustflags`. The flags of
//! cargo-cross are link arguments, the directories of the toolchain, the
//! static libgcc, the libraries of an SDK, and they have to reach rustc next
//! to whatever the project and its user configured.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::Path;

use crate::cli::Args;
use crate::config::target_name_for_env;
use crate::env::CrossEnv;
use crate::error::{CrossError, Result};

/// The rustflags cargo-cross adds to a build
#[derive(Debug, PartialEq, Eq)]
pub enum Rustflags {
    /// Nothing to add
    None,
    /// `CARGO_ENCODED_RUSTFLAGS`, the flags of every unit of the build: the
    /// flags the user gave in the environment come first, and Cargo ignores
    /// its configuration
    Encoded(Vec<String>),
    /// Flags of the target, which Cargo joins with the `target` entries of
    /// its configuration
    Target(Vec<String>),
}

/// Decide which rustflags cargo-cross adds to a build and how Cargo gets them
///
/// `vars` is the environment of cargo-cross itself, `cwd` the directory cargo
/// reads its configuration from and `host` the triple of the host.
///
/// A target that is not passed to cargo gets the flags of the environment,
/// which reach every unit of the build, the build scripts and the procedural
/// macros of the host included.
pub fn resolve(
    target: &str,
    args: &Args,
    cross_env: &CrossEnv,
    target_is_passed: bool,
    cwd: &Path,
    host: &str,
    vars: &HashMap<OsString, OsString>,
) -> Result<Rustflags> {
    let added = added_by_cargo_cross(args, cross_env);
    if added.is_empty() {
        return Ok(Rustflags::None);
    }

    // A flag of the environment comes in the place of the configuration
    let encoded = vars.get(OsStr::new("CARGO_ENCODED_RUSTFLAGS"));
    let global = vars.get(OsStr::new("RUSTFLAGS"));
    if !target_is_passed || encoded.is_some() || global.is_some() {
        let user = encoded
            .map(|value| split(value, '\x1f'))
            .or_else(|| global.map(|value| split(value, ' ')))
            .unwrap_or_default();
        return Ok(Rustflags::Encoded([user, added].concat()));
    }

    // A `target` entry is one more source that Cargo joins with the entries
    // of its configuration
    if let Some(value) = vars.get(OsStr::new(&target_var(target, "RUSTFLAGS"))) {
        return Ok(Rustflags::Target([split(value, ' '), added].concat()));
    }

    // Such an entry also ends the fallback to `build.rustflags`, which Cargo
    // takes as long as there is no entry for the target: those flags come
    // along then. Cargo reports a configuration it cannot read itself; the
    // flags of the environment keep their effect for that case.
    let Ok(config) = configuration(cwd, host, vars) else {
        return Ok(Rustflags::Encoded(added));
    };
    if !has_entry_for(target, cwd, host, vars) {
        if let Some(build) = &config.build.rustflags {
            return Ok(Rustflags::Target([build.flags.clone(), added].concat()));
        }
    }
    Ok(Rustflags::Target(added))
}

/// The flags of the platforms and of the options, one flag per entry
fn added_by_cargo_cross(args: &Args, cross_env: &CrossEnv) -> Vec<String> {
    let mut flags = cross_env.rustflags.clone();
    if let Some(crt_static) = args.crt_static {
        let sign = if crt_static { '+' } else { '-' };
        flags.push("-C".to_string());
        flags.push(format!("target-feature={sign}crt-static"));
    }
    if args.panic_immediate_abort {
        flags.extend(["-Zunstable-options", "-Cpanic=immediate-abort"].map(String::from));
    }
    if let Some(fmt_debug) = &args.fmt_debug {
        flags.push(format!("-Zfmt-debug={fmt_debug}"));
    }
    if let Some(location_detail) = &args.location_detail {
        flags.push(format!("-Zlocation-detail={location_detail}"));
    }
    if args.no_strip {
        flags.extend(["-C", "strip=none"].map(String::from));
    }
    for flag in &args.rustflags {
        flags.extend(split(OsStr::new(flag), ' '));
    }
    flags
}

/// The configuration of cargo, resolved as cargo resolves it
fn configuration(
    cwd: &Path,
    host: &str,
    vars: &HashMap<OsString, OsString>,
) -> std::result::Result<cargo_config2::Config, cargo_config2::Error> {
    cargo_config2::Config::load_with_options(
        cwd,
        cargo_config2::ResolveOptions::default()
            .env(vars.clone())
            .host_triple(host.to_string()),
    )
}

/// The directory cargo reads its configuration from: the one chosen with `-C`,
/// else the directory of the process. It has to be absolute: a walk through
/// the parents of a relative path ends in an empty one, which is the starting
/// point again, and the file there counts twice.
pub fn config_dir(cwd: Option<&Path>) -> Result<std::path::PathBuf> {
    let dir = match cwd {
        Some(dir) => std::path::absolute(dir),
        None => std::env::current_dir(),
    };
    dir.map_err(|source| CrossError::IoError {
        message: "failed to get the current directory".to_string(),
        source,
    })
}

/// Whether cargo holds flags for the target of its own: a `target` entry of
/// the configuration files
fn has_entry_for(target: &str, cwd: &Path, host: &str, vars: &HashMap<OsString, OsString>) -> bool {
    // An empty `build.rustflags` takes away the fallback to it, so that only
    // the flags of the target remain
    let mut vars = vars.clone();
    vars.insert("CARGO_BUILD_RUSTFLAGS".into(), "".into());
    configuration(cwd, host, &vars)
        .and_then(|config| config.rustflags(target))
        .ok()
        .flatten()
        .is_some_and(|flags| !flags.flags.is_empty())
}

/// The environment variable of cargo that holds a value for the target
pub fn target_var(target: &str, name: &str) -> String {
    format!(
        "CARGO_TARGET_{}_{name}",
        target_name_for_env(target).to_uppercase().replace('-', "_")
    )
}

/// The entries of a value of the environment, separated as cargo separates it
fn split(value: &OsStr, separator: char) -> Vec<String> {
    value
        .to_string_lossy()
        .split(separator)
        .filter(|flag| !flag.is_empty())
        .map(String::from)
        .collect()
}

impl Rustflags {
    /// Hand the flags to a command through its environment. Returns the
    /// argument for `--config` when the flags cannot travel that way; the
    /// variable of the target is replaced then, and cargo takes its value
    /// from the returned argument.
    pub fn apply_env(&self, target: &str, env: &mut HashMap<String, String>) -> Option<String> {
        match self {
            Self::None => None,
            Self::Encoded(flags) => {
                env.insert("CARGO_ENCODED_RUSTFLAGS".to_string(), flags.join("\x1f"));
                None
            }
            Self::Target(flags) => {
                let key = target_var(target, "RUSTFLAGS");
                if flags.iter().all(|flag| !flag.contains(' ')) {
                    env.insert(key, flags.join(" "));
                    return None;
                }
                // A flag with a space does not survive the variable, which
                // cargo splits on spaces: an array as one more `target` entry
                // of the configuration instead
                env.remove(&key);
                let name = toml::Value::String(target_name_for_env(target).to_string());
                let array =
                    toml::Value::Array(flags.iter().cloned().map(toml::Value::String).collect());
                Some(format!("target.{name}.rustflags={array}"))
            }
        }
    }

    /// Hand the flags to a command that takes no `--config`: as the flags of
    /// the whole build when they do not fit the variable of the target
    pub fn apply_env_without_config(&self, target: &str, env: &mut HashMap<String, String>) {
        if let (Some(_), Self::Target(flags)) = (self.apply_env(target, env), self) {
            env.insert("CARGO_ENCODED_RUSTFLAGS".to_string(), flags.join("\x1f"));
        }
    }

    /// Whether the flags put the runtime library into the binary, read the way
    /// the cc crate reads them: the last word on `crt-static` wins
    #[must_use]
    pub fn crt_static(&self) -> bool {
        let flags = match self {
            Self::None => return false,
            Self::Encoded(flags) | Self::Target(flags) => flags,
        };
        let mut inside = false;
        let mut flags = flags.iter();
        while let Some(flag) = flags.next() {
            // `-C target-feature=...` is two flags, or one without the space
            let features = if flag == "-C" {
                flags
                    .next()
                    .and_then(|next| next.strip_prefix("target-feature="))
            } else {
                flag.strip_prefix("target-feature=")
                    .or_else(|| flag.strip_prefix("-Ctarget-feature="))
            };
            match features {
                Some(features) => {
                    for feature in features.split(',') {
                        inside = match feature {
                            "+crt-static" => true,
                            "-crt-static" => false,
                            _ => inside,
                        };
                    }
                }
                None if flag == "+crt-static" => inside = true,
                None if flag == "-crt-static" => inside = false,
                None => {}
            }
        }
        inside
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{BuildArgs, Command};

    const TARGET: &str = "x86_64-unknown-linux-musl";
    const HOST: &str = "aarch64-apple-darwin";
    const ADDED: [&str; 3] = ["-L", "/toolchains/musl/lib", "-Clink-arg=-lgcc"];

    /// A project with a `.cargo/config.toml`, closed off from the cargo
    /// directory of the user
    fn project_with(config: &str) -> (tempfile_for_test::Dir, HashMap<OsString, OsString>) {
        let dir = tempfile_for_test::Dir::new();
        std::fs::create_dir_all(dir.path().join(".cargo")).unwrap();
        std::fs::write(dir.path().join(".cargo/config.toml"), config).unwrap();
        let mut vars = HashMap::new();
        vars.insert(
            "CARGO_HOME".into(),
            dir.path().join("home").into_os_string(),
        );
        (dir, vars)
    }

    mod tempfile_for_test {
        use std::path::{Path, PathBuf};

        pub struct Dir(PathBuf);

        impl Dir {
            pub fn new() -> Self {
                let path = std::env::temp_dir().join(format!(
                    "cargo-cross-rustflags-{}-{}",
                    std::process::id(),
                    nanos()
                ));
                let _ = std::fs::remove_dir_all(&path);
                std::fs::create_dir_all(&path).unwrap();
                Self(path)
            }

            pub fn path(&self) -> &Path {
                &self.0
            }
        }

        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        fn nanos() -> u128 {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        }
    }

    fn cross_env() -> CrossEnv {
        let mut env = CrossEnv::new();
        env.rustflags = ADDED.iter().map(|flag| flag.to_string()).collect();
        env
    }

    fn args() -> Args {
        Args {
            toolchain: None,
            command: Command::build(),
            targets: vec![TARGET.to_string()],
            no_cargo_target: false,
            init_runner: false,
            cross_make_version: "test".to_string(),
            cross_compiler_dir: std::env::temp_dir(),
            build: BuildArgs::default(),
        }
    }

    fn resolve_in(
        project: &tempfile_for_test::Dir,
        vars: &HashMap<OsString, OsString>,
        target_is_passed: bool,
    ) -> Rustflags {
        resolve(
            TARGET,
            &args(),
            &cross_env(),
            target_is_passed,
            project.path(),
            HOST,
            vars,
        )
        .unwrap()
    }

    fn target(flags: &[&str]) -> Rustflags {
        let mut flags = flags
            .iter()
            .map(|flag| flag.to_string())
            .collect::<Vec<_>>();
        flags.extend(ADDED.iter().map(|flag| flag.to_string()));
        Rustflags::Target(flags)
    }

    fn encoded(flags: &[&str]) -> Rustflags {
        let mut flags = flags
            .iter()
            .map(|flag| flag.to_string())
            .collect::<Vec<_>>();
        flags.extend(ADDED.iter().map(|flag| flag.to_string()));
        Rustflags::Encoded(flags)
    }

    #[test]
    fn test_nothing_is_added_without_flags() {
        let mut env = CrossEnv::new();
        env.set_cc("x86_64-linux-musl-gcc");
        let (project, vars) = project_with("");
        assert_eq!(
            resolve(TARGET, &args(), &env, true, project.path(), HOST, &vars).unwrap(),
            Rustflags::None
        );
    }

    #[test]
    fn test_the_flags_of_the_environment_come_first() {
        let (project, mut vars) = project_with("");
        vars.insert("RUSTFLAGS".into(), "--cfg from_rustflags".into());
        assert_eq!(
            resolve_in(&project, &vars, true),
            encoded(&["--cfg", "from_rustflags"])
        );

        vars.remove(OsStr::new("RUSTFLAGS"));
        vars.insert("CARGO_ENCODED_RUSTFLAGS".into(), "-C\x1fopt-level=1".into());
        assert_eq!(
            resolve_in(&project, &vars, true),
            encoded(&["-C", "opt-level=1"])
        );

        // Without a target every unit of the build gets the flags
        let (project, vars) = project_with("");
        assert_eq!(resolve_in(&project, &vars, false), encoded(&[]));
    }

    #[test]
    fn test_the_flags_join_the_entries_of_the_configuration() {
        // The entry of the target is in use already: build.rustflags is not
        // what cargo takes
        let (project, vars) = project_with(
            "[target.'cfg(target_os = \"linux\")']
rustflags = [\"--cfg\", \"from_cfg\"]
",
        );
        assert_eq!(resolve_in(&project, &vars, true), target(&[]));
    }

    #[test]
    fn test_the_flags_of_the_build_table_come_along() {
        // A target entry ends the fallback of cargo to build.rustflags
        let (project, vars) = project_with("[build]\nrustflags = [\"-C\", \"opt-level=3\"]\n");
        assert_eq!(
            resolve_in(&project, &vars, true),
            target(&["-C", "opt-level=3"])
        );

        let (project, vars) = project_with("[build]\nrustflags = \"-C codegen-units=1\"\n");
        assert_eq!(
            resolve_in(&project, &vars, true),
            target(&["-C", "codegen-units=1"])
        );

        // An entry for another target leaves the fallback in place
        let (project, vars) = project_with(
            "[build]
rustflags = [\"-C\", \"opt-level=3\"]

[target.'cfg(target_os = \"windows\")']
rustflags = [\"--cfg\", \"windows\"]
",
        );
        assert_eq!(
            resolve_in(&project, &vars, true),
            target(&["-C", "opt-level=3"])
        );

        // The entry of the target takes the place of the table
        let (project, vars) = project_with(
            "[build]
rustflags = [\"-C\", \"opt-level=3\"]

[target.x86_64-unknown-linux-musl]
rustflags = [\"--cfg\", \"musl\"]
",
        );
        assert_eq!(resolve_in(&project, &vars, true), target(&[]));
    }

    #[test]
    fn test_the_flags_of_the_variable_of_the_target_come_along() {
        let (project, mut vars) = project_with("");
        vars.insert(
            target_var(TARGET, "RUSTFLAGS").into(),
            "--cfg from_variable".into(),
        );
        assert_eq!(
            resolve_in(&project, &vars, true),
            target(&["--cfg", "from_variable"])
        );
    }

    #[test]
    fn test_a_configuration_cargo_cannot_read_keeps_the_environment() {
        let (project, vars) = project_with("[build]\nrustflags = [\n");
        assert_eq!(resolve_in(&project, &vars, true), encoded(&[]));
    }

    #[test]
    fn test_the_directory_of_the_configuration_is_absolute() {
        let current = std::env::current_dir().unwrap();
        assert_eq!(config_dir(None).unwrap(), current);
        assert_eq!(config_dir(Some(&current)).unwrap(), current);
        let dir = config_dir(Some(Path::new("project"))).unwrap();
        assert!(dir.is_absolute());
        assert!(dir.ends_with("project"));
    }

    #[test]
    fn test_the_runtime_library_inside_the_binary_is_the_last_word_on_it() {
        for (flags, expected) in [
            (vec![], false),
            (vec!["-C", "target-feature=+crt-static"], true),
            (vec!["-Ctarget-feature=+crt-static,+sse2"], true),
            (vec!["+crt-static"], true),
            (
                vec!["+crt-static", "-C", "target-feature=-crt-static"],
                false,
            ),
            (
                vec!["-C", "target-feature=+crt-static", "-crt-static"],
                false,
            ),
            (vec!["-C", "panic=abort"], false),
        ] {
            let flags: Vec<String> = flags.into_iter().map(String::from).collect();
            assert_eq!(Rustflags::Target(flags).crt_static(), expected);
            assert!(!Rustflags::None.crt_static());
        }
    }

    #[test]
    fn test_the_options_add_flags() {
        let mut args = args();
        args.crt_static = Some(true);
        args.rustflags = vec!["-C debuginfo=0 -C strip=symbols".to_string()];
        let (project, vars) = project_with("");
        let expected = [
            ADDED.as_slice(),
            &[
                "-C",
                "target-feature=+crt-static",
                "-C",
                "debuginfo=0",
                "-C",
                "strip=symbols",
            ],
        ]
        .concat()
        .iter()
        .map(|flag| flag.to_string())
        .collect();
        assert_eq!(
            resolve(
                TARGET,
                &args,
                &cross_env(),
                true,
                project.path(),
                HOST,
                &vars
            )
            .unwrap(),
            Rustflags::Target(expected)
        );
    }

    #[test]
    fn test_no_strip_keeps_the_symbols_that_a_release_build_loses_otherwise() {
        let mut args = args();
        args.no_strip = true;
        let (project, vars) = project_with("");
        let expected = [ADDED.as_slice(), &["-C", "strip=none"]]
            .concat()
            .iter()
            .map(|flag| flag.to_string())
            .collect();
        assert_eq!(
            resolve(
                TARGET,
                &args,
                &cross_env(),
                true,
                project.path(),
                HOST,
                &vars
            )
            .unwrap(),
            Rustflags::Target(expected)
        );
    }

    #[test]
    fn test_the_flags_travel_as_the_variable_of_the_target() {
        let mut env = HashMap::new();
        assert_eq!(target(&["--cfg", "musl"]).apply_env(TARGET, &mut env), None);
        assert_eq!(
            env.get(&target_var(TARGET, "RUSTFLAGS")).unwrap(),
            "--cfg musl -L /toolchains/musl/lib -Clink-arg=-lgcc"
        );

        let mut env = HashMap::new();
        assert_eq!(encoded(&["--cfg", "x"]).apply_env(TARGET, &mut env), None);
        assert_eq!(
            env.get("CARGO_ENCODED_RUSTFLAGS").unwrap(),
            "--cfg\x1fx\x1f-L\x1f/toolchains/musl/lib\x1f-Clink-arg=-lgcc"
        );
    }

    #[test]
    fn test_a_flag_with_a_space_becomes_an_entry_of_the_configuration() {
        let mut cross_env = CrossEnv::new();
        cross_env.add_library_search("/cross compilers/musl/lib");
        cross_env.add_link_arg("/LIBPATH:C:\\Program Files\\sdk\\lib");
        let (project, vars) = project_with("");
        let flags = resolve(
            TARGET,
            &args(),
            &cross_env,
            true,
            project.path(),
            HOST,
            &vars,
        )
        .unwrap();
        let mut env = HashMap::new();
        env.insert(target_var(TARGET, "RUSTFLAGS"), "--cfg musl".into());
        let config = flags.apply_env(TARGET, &mut env).unwrap();
        // The entry is what cargo parses, in the form of its configuration
        let entry: toml::Value = toml::from_str(&config).unwrap();
        let expected: toml::Value = toml::from_str(
            r#"[target."x86_64-unknown-linux-musl"]
rustflags = [
    "-L",
    "/cross compilers/musl/lib",
    "-C",
    'link-arg=/LIBPATH:C:\Program Files\sdk\lib',
]
"#,
        )
        .unwrap();
        assert_eq!(entry, expected);
        // The variable gives way to the entry
        assert!(!env.contains_key(&target_var(TARGET, "RUSTFLAGS")));
        assert!(!flags.crt_static());

        // A command without --config gets them as the flags of the whole build
        let mut env = HashMap::new();
        flags.apply_env_without_config(TARGET, &mut env);
        assert_eq!(
            env.get("CARGO_ENCODED_RUSTFLAGS").unwrap(),
            "-L\x1f/cross compilers/musl/lib\x1f-C\x1flink-arg=/LIBPATH:C:\\Program Files\\sdk\\lib"
        );
    }
}
