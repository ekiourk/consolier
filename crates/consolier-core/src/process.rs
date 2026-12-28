use std::ops::{Deref, DerefMut};

use tokio::process::Child;

/// A child process that is stopped together with everything it started, when
/// dropped or on request.
///
/// Children stay in our process group on purpose. In a group of their own,
/// `sudo` and `ssh` could not ask for a password on the terminal, and Ctrl-C
/// would not reach them. So the tree is found through parent ids instead. A
/// process whose parent has already exited is no longer part of the tree and
/// is left alone, as is one that runs as another user, such as under `sudo`.
pub struct ProcessTree(Child);

impl ProcessTree {
    pub fn new(child: Child) -> Self {
        ProcessTree(child)
    }

    /// Stop the whole tree and wait for the child itself to end.
    pub async fn stop(&mut self) {
        self.kill_all();
        let _ = self.0.kill().await;
    }

    fn kill_all(&mut self) {
        // `None` once the child has been waited for: from then on its id may
        // belong to an unrelated process.
        #[cfg(unix)]
        if let Some(pid) = self.0.id() {
            unix::kill_tree(pid as i32);
        }
        let _ = self.0.start_kill();
    }
}

impl Drop for ProcessTree {
    fn drop(&mut self) {
        self.kill_all();
    }
}

impl Deref for ProcessTree {
    type Target = Child;
    fn deref(&self) -> &Child {
        &self.0
    }
}

impl DerefMut for ProcessTree {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

#[cfg(unix)]
mod unix {
    use nix::sys::signal::{Signal, kill};
    use nix::unistd::Pid;

    /// Each process is paused before its children are looked up, so it can
    /// neither start more nor free a child's id for reuse in between.
    pub fn kill_tree(root: i32) {
        let mut tree = Vec::new();
        let mut level = vec![root];
        while !level.is_empty() {
            for pid in &level {
                let _ = kill(Pid::from_raw(*pid), Signal::SIGSTOP);
            }
            let processes = processes();
            let children = processes
                .iter()
                .filter(|(pid, parent)| level.contains(parent) && !tree.contains(pid))
                .map(|(pid, _)| *pid)
                .collect();
            tree.append(&mut level);
            level = children;
        }
        for pid in tree {
            let _ = kill(Pid::from_raw(pid), Signal::SIGKILL);
        }
    }

    /// `(pid, parent pid)` of every process.
    #[cfg(target_os = "linux")]
    pub fn processes() -> Vec<(i32, i32)> {
        let Ok(entries) = std::fs::read_dir("/proc") else {
            return vec![];
        };
        entries
            .flatten()
            .filter_map(|entry| {
                let pid = entry.file_name().to_str()?.parse().ok()?;
                // "pid (name) state parent …"; the name may hold anything.
                let stat = std::fs::read(entry.path().join("stat")).ok()?;
                let stat = String::from_utf8_lossy(&stat);
                let parent = stat.rsplit_once(')')?.1.split_whitespace().nth(1)?;
                Some((pid, parent.parse().ok()?))
            })
            .collect()
    }

    #[cfg(not(target_os = "linux"))]
    pub fn processes() -> Vec<(i32, i32)> {
        processes_from_ps()
    }

    #[cfg(any(test, not(target_os = "linux")))]
    pub fn processes_from_ps() -> Vec<(i32, i32)> {
        let Ok(out) = std::process::Command::new("ps")
            .args(["-A", "-o", "pid=,ppid="])
            .output()
        else {
            return vec![];
        };
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| {
                let mut ids = line.split_whitespace().map(|id| id.parse().ok());
                Some((ids.next()??, ids.next()??))
            })
            .collect()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn this_process() -> (i32, i32) {
            (
                std::process::id() as i32,
                std::os::unix::process::parent_id() as i32,
            )
        }

        #[test]
        fn process_list_has_this_process_and_its_parent() {
            assert!(processes().contains(&this_process()));
        }

        #[test]
        fn process_list_from_ps_has_this_process_and_its_parent() {
            assert!(processes_from_ps().contains(&this_process()));
        }
    }
}
