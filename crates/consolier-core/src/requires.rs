//! What a deck or procedure `requires` of this machine.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// Where `sudo` finds commands that the PATH of a user often leaves out.
const SBIN: [&str; 3] = ["/usr/local/sbin", "/usr/sbin", "/sbin"];

/// What is missing, each such as `the command "smartctl", which was not
/// found`. Nothing is run, and no value of a variable is in the text.
pub fn missing_requirements(
    commands: &[String],
    env: &[String],
    plugins: &[String],
    has_plugin: impl Fn(&str) -> bool,
) -> Vec<String> {
    // As for a command that runs without a PATH.
    let path = std::env::var_os("PATH").unwrap_or_else(|| "/usr/local/bin:/bin:/usr/bin".into());
    let dirs = std::env::split_paths(&path).chain(SBIN.map(PathBuf::from));
    let dirs: Vec<PathBuf> = dirs.collect();
    missing(
        commands,
        env,
        plugins,
        &dirs,
        |name| std::env::var_os(name),
        has_plugin,
    )
}

fn missing(
    commands: &[String],
    env: &[String],
    plugins: &[String],
    dirs: &[PathBuf],
    var: impl Fn(&OsStr) -> Option<OsString>,
    has_plugin: impl Fn(&str) -> bool,
) -> Vec<String> {
    let has_command = |name: &str| match name.contains('/') {
        true => is_program(Path::new(name)),
        false => !name.is_empty() && dirs.iter().any(|dir| is_program(&dir.join(name))),
    };
    let has_value = |name: &str| var(OsStr::new(name)).is_some_and(|value| !value.is_empty());
    let commands = commands.iter().filter(|name| !has_command(name));
    let commands = commands.map(|name| format!("the command {name:?}, which was not found"));
    let env = env.iter().filter(|name| !has_value(name));
    let env = env.map(|name| format!("the variable {name:?}, which is not set"));
    let plugins = plugins.iter().filter(|name| !has_plugin(name));
    let plugins = plugins.map(|name| {
        format!("the plugin {name:?}, which is not installed (`consolier plugin install {name}`)")
    });
    commands.chain(env).chain(plugins).collect()
}

fn is_program(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|file| file.is_file()) && is_executable(path)
}

/// For this user.
#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    nix::unistd::access(path, nix::unistd::AccessFlags::X_OK).is_ok()
}

#[cfg(not(unix))]
fn is_executable(_path: &Path) -> bool {
    true
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// Two folders: `bin` with a program, a plain file and a folder, and `sbin`
    /// with another program.
    struct Machine(PathBuf);

    impl Machine {
        fn new(name: &str) -> Machine {
            let id = std::process::id();
            let root = std::env::temp_dir().join(format!("consolier-requires-{name}-{id}"));
            let _ = std::fs::remove_dir_all(&root);
            let machine = Machine(root);
            for (file, mode) in [
                ("bin/tool", 0o755),
                ("bin/notes", 0o644),
                ("sbin/disk", 0o755),
            ] {
                let file = machine.0.join(file);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(&file, "").unwrap();
                std::fs::set_permissions(&file, PermissionsExt::from_mode(mode)).unwrap();
            }
            std::fs::create_dir(machine.0.join("bin/folder")).unwrap();
            machine
        }

        fn missing(&self, commands: &[&str], env: &[&str], plugins: &[&str]) -> Vec<String> {
            let owned = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
            let dirs = [self.0.join("bin"), self.0.join("gone"), self.0.join("sbin")];
            let var = |name: &OsStr| match name.to_str() {
                Some("SET") => Some("hunter2".into()),
                Some("EMPTY") => Some("".into()),
                _ => None,
            };
            let has_plugin = |name: &str| name == "echo";
            missing(
                &owned(commands),
                &owned(env),
                &owned(plugins),
                &dirs,
                var,
                has_plugin,
            )
        }
    }

    impl Drop for Machine {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn what_is_there_is_not_missing() {
        let machine = Machine::new("there");
        let path = machine.0.join("bin/tool");
        let commands = ["tool", "disk", path.to_str().unwrap()];
        assert_eq!(machine.missing(&commands, &["SET"], &["echo"]), [""; 0]);
    }

    #[test]
    fn only_a_program_counts_as_a_command() {
        let machine = Machine::new("program");
        let folder = machine.0.join("bin/folder");
        for command in ["nothing", "notes", "folder", "", folder.to_str().unwrap()] {
            let expected = format!("the command {command:?}, which was not found");
            assert_eq!(machine.missing(&[command], &[], &[]), [expected]);
        }
    }

    #[test]
    fn program_that_this_user_cannot_run_is_missing() {
        let machine = Machine::new("denied");
        // For others only. Nobody is refused to root, who may run the tests.
        let tool = machine.0.join("bin/tool");
        std::fs::set_permissions(&tool, PermissionsExt::from_mode(0o011)).unwrap();
        let run = std::process::Command::new(&tool).output();
        let denied = run.is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied);
        assert_eq!(!machine.missing(&["tool"], &[], &[]).is_empty(), denied);
    }

    #[test]
    fn empty_variable_is_missing() {
        let machine = Machine::new("variable");
        let expected = [
            "the variable \"EMPTY\", which is not set",
            "the variable \"UNSET\", which is not set",
        ];
        assert_eq!(
            machine.missing(&[], &["EMPTY", "SET", "UNSET"], &[]),
            expected
        );
    }

    #[test]
    fn everything_missing_is_named_at_once() {
        let machine = Machine::new("all");
        let expected = [
            "the command \"a\", which was not found",
            "the command \"b\", which was not found",
            "the variable \"UNSET\", which is not set",
            "the plugin \"nope\", which is not installed (`consolier plugin install nope`)",
        ];
        assert_eq!(
            machine.missing(&["a", "b"], &["UNSET"], &["nope"]),
            expected
        );
    }
}
