//! A sandbox for the latency bench: a network namespace with one veth pair to the host (the dev
//! VMs have no `ip`, so the links go through `tools/netlink.py`, rtnetlink from the standard
//! library), and optionally a rootless container around it (a user, mount and pid namespace with
//! the CLI and its libraries as the whole file system, run by `runc`).
//!
//! A sandbox holds the namespace open with a sleeping process; the worker joins it with `nsenter`
//! (or `runc`) and starts the CLI inside, so the CLI sees only the veth and its own loopback.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const NETLINK: &str = include_str!("../../tools/netlink.py");

/// How a worker enters the sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `nsenter` into the network namespace only.
    Netns,
    /// `runc` with a user namespace, no capabilities, a read-only root of just the CLI and the
    /// worker, joined to the network namespace.
    Container,
}

pub struct Sandbox {
    pub index: u32,
    pub kind: Kind,
    holder: Child,
    helper: PathBuf,
    pub host_ip: String,
    host_if: String,
    bundle: Option<PathBuf>,
}

fn run(cmd: &mut Command) -> Result<(), String> {
    let out = cmd.output().map_err(|e| format!("{cmd:?}: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("{cmd:?}: {}", String::from_utf8_lossy(&out.stderr)))
    }
}

/// Whether `unshare`, `nsenter` and python3 are there (a veth needs root).
pub fn available() -> Result<(), String> {
    for tool in ["unshare", "nsenter", "python3"] {
        Command::new(tool)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|_| format!("{tool} is not installed"))?;
    }
    run(Command::new("unshare").args(["-n", "true"])).map_err(|e| format!("cannot create a network namespace: {e}"))
}

impl Sandbox {
    /// Creates sandbox `index` (1 to 250): `10.200.<index>.1` on the host, `.2` inside.
    pub fn create(index: u32, kind: Kind, work: &Path) -> Result<Sandbox, String> {
        let helper = work.join("netlink.py");
        std::fs::write(&helper, NETLINK).map_err(|e| e.to_string())?;
        let holder = Command::new("unshare")
            .args(["-n", "sleep", "100000"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("unshare: {e}"))?;
        std::thread::sleep(Duration::from_millis(100));
        let pid = holder.id().to_string();
        let (host_if, peer_if) = (format!("amh{index}"), format!("amp{index}"));
        let (host_ip, peer_ip) = (format!("10.200.{index}.1"), format!("10.200.{index}.2"));
        let py = |args: &[&str]| {
            let mut c = Command::new("python3");
            c.arg("-I").arg(&helper).args(args);
            c
        };
        let _ = run(&mut py(&["del", &host_if]));
        run(&mut py(&["veth", &host_if, &peer_if, &pid]))?;
        run(&mut py(&["addr", &host_if, &format!("{host_ip}/30")]))?;
        run(&mut py(&["up", &host_if]))?;
        let inside = |args: &[&str]| {
            let mut c = Command::new("nsenter");
            c.args(["-t", &pid, "-n", "python3", "-I"]).arg(&helper).args(args);
            c
        };
        run(&mut inside(&["addr", &peer_if, &format!("{peer_ip}/30")]))?;
        run(&mut inside(&["up", &peer_if]))?;
        run(&mut inside(&["up", "lo"]))?;
        Ok(Sandbox {
            index,
            kind,
            holder,
            helper,
            host_ip,
            host_if,
            bundle: None,
        })
    }

    fn pid(&self) -> String {
        self.holder.id().to_string()
    }

    /// The command that runs `argv` inside the sandbox.
    pub fn command(&mut self, work: &Path, files: &[&Path], argv: &[&str]) -> Result<Command, String> {
        match self.kind {
            Kind::Netns => {
                let mut c = Command::new("nsenter");
                c.args(["-t", &self.pid(), "-n", "--"]).args(argv);
                Ok(c)
            }
            Kind::Container => self.container_command(work, files, argv),
        }
    }

    fn container_command(&mut self, work: &Path, files: &[&Path], argv: &[&str]) -> Result<Command, String> {
        let bundle = work.join(format!("bundle{}", self.index));
        let rootfs = bundle.join("rootfs");
        let _ = std::fs::remove_dir_all(&bundle);
        std::fs::create_dir_all(&rootfs).map_err(|e| e.to_string())?;
        // The root file system is just what the worker and the CLI need: their binaries, the
        // libraries `ldd` names, and the spec files, copied in.
        let mut copied = std::collections::BTreeSet::new();
        let mut want: Vec<PathBuf> = files.iter().map(|p| p.to_path_buf()).collect();
        want.push(PathBuf::from(argv[0]));
        for bin in want.clone() {
            if let Ok(out) = Command::new("ldd").arg(&bin).output() {
                for l in String::from_utf8_lossy(&out.stdout).lines() {
                    for w in l.split_whitespace() {
                        if w.starts_with('/') && Path::new(w).exists() {
                            want.push(PathBuf::from(w));
                        }
                    }
                }
            }
        }
        for src in want {
            if !copied.insert(src.clone()) || !src.is_file() {
                continue;
            }
            let dest = rootfs.join(src.strip_prefix("/").unwrap_or(&src));
            std::fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
            std::fs::copy(&src, &dest).map_err(|e| format!("{}: {e}", src.display()))?;
        }
        for d in ["proc", "run", "dev"] {
            std::fs::create_dir_all(rootfs.join(d)).map_err(|e| e.to_string())?;
        }
        let config = serde_json::json!({
            "ociVersion": "1.0.2",
            "process": {
                "terminal": false,
                "user": {"uid": 0, "gid": 0},
                "args": argv,
                "env": ["PATH=/usr/bin"],
                "cwd": "/",
                "noNewPrivileges": true,
                "capabilities": {"bounding": [], "effective": [], "permitted": [], "inheritable": []}
            },
            "root": {"path": "rootfs", "readonly": true},
            "hostname": "sandbox",
            "mounts": [
                {"destination": "/proc", "type": "proc", "source": "proc"},
                {"destination": "/dev", "type": "tmpfs", "source": "tmpfs", "options": ["nosuid", "mode=755", "size=1m"]},
                {"destination": "/run", "type": "tmpfs", "source": "tmpfs", "options": ["nosuid", "size=64m"]}
            ],
            "linux": {
                "namespaces": [
                    {"type": "pid"}, {"type": "mount"}, {"type": "ipc"}, {"type": "uts"}, {"type": "user"},
                    {"type": "network", "path": format!("/proc/{}/ns/net", self.pid())}
                ],
                "uidMappings": [{"containerID": 0, "hostID": 100000, "size": 65536}],
                "gidMappings": [{"containerID": 0, "hostID": 100000, "size": 65536}]
            }
        });
        std::fs::write(bundle.join("config.json"), config.to_string()).map_err(|e| e.to_string())?;
        self.bundle = Some(bundle.clone());
        let id = format!("amsb{}-{}", self.index, std::process::id());
        let mut c = Command::new("runc");
        c.args(["--root", &work.join("runc").to_string_lossy(), "run", "--bundle"])
            .arg(&bundle)
            .arg(id);
        Ok(c)
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = self.holder.kill();
        let _ = self.holder.wait();
        let _ = Command::new("python3")
            .arg("-I")
            .arg(&self.helper)
            .args(["del", &self.host_if])
            .output();
        if let Some(b) = &self.bundle {
            let _ = std::fs::remove_dir_all(b);
        }
    }
}
