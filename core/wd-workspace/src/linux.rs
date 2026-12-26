use super::*;
use std::{io, path::Path, process::Command};
pub struct Native {
    name: String,
    p: VideoProfile,
    backend: DisplayBackend,
    uid: Option<u32>,
    running: bool,
}
fn checked(cmd: &mut Command) -> io::Result<()> {
    if cmd.status()?.success() {
        Ok(())
    } else {
        Err(io::Error::other("seat command rejected"))
    }
}
impl Native {
    pub fn create(backend: DisplayBackend, p: VideoProfile, name: String) -> io::Result<Self> {
        if backend == DisplayBackend::IddCx {
            return Err(io::ErrorKind::Unsupported.into());
        }
        Ok(Self {
            name,
            p,
            backend,
            uid: None,
            running: false,
        })
    }
    pub fn source(&self) -> io::Result<u64> {
        let out = Command::new("pw-cli").args(["info", &self.name]).output()?;
        if !out.status.success() {
            return Err(io::ErrorKind::NotFound.into());
        }
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .find_map(|s| s.trim().strip_prefix("id:")?.trim().parse().ok())
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }
    pub fn isolate(&mut self, sandbox: GuestSandbox) -> io::Result<()> {
        let GuestSandbox::LinuxNamespace { uid, slice } = sandbox else {
            return Err(io::ErrorKind::Unsupported.into());
        };
        let entry = Command::new("getent")
            .args(["passwd", &uid.to_string()])
            .output()?;
        let passwd = String::from_utf8_lossy(&entry.stdout);
        let user = passwd.split(':').next().unwrap_or_default();
        let owner = Command::new("id").arg("-u").output()?;
        if uid == 0
            || !entry.status.success()
            || !owner.status.success()
            || String::from_utf8_lossy(&owner.stdout).trim() == uid.to_string()
            || slice != "worlddesktop.slice"
            || !user.starts_with("wd-seat-")
            || !passwd.trim().ends_with("/nologin")
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.uid = Some(uid);
        Ok(())
    }
    fn command(&self, app: &Path) -> io::Result<Command> {
        let uid = self.uid.ok_or(io::ErrorKind::PermissionDenied)?;
        let mut cmd = Command::new("systemd-run");
        cmd.args([
            "--collect",
            "--service-type=exec",
            "--slice=worlddesktop.slice",
            "--unit",
            &self.name,
            "--uid",
            &uid.to_string(),
        ]);
        for property in [
            "PrivateUsers=yes",
            "PrivateTmp=yes",
            "PrivateNetwork=yes",
            "PrivateDevices=yes",
            "ProtectHome=yes",
            "ProtectSystem=strict",
            "ProtectProc=invisible",
            "ProtectKernelTunables=yes",
            "ProtectControlGroups=yes",
            "NoNewPrivileges=yes",
            "RestrictSUIDSGID=yes",
            "CapabilityBoundingSet=",
            "RestrictAddressFamilies=AF_UNIX",
            "UMask=0077",
            "RuntimeDirectoryMode=0700",
            "InaccessiblePaths=-/run/user -/run/dbus -/run/systemd/private -/run/docker.sock",
        ] {
            cmd.arg(format!("--property={property}"));
        }
        cmd.args([
            format!("--property=RuntimeDirectory={}", self.name),
            format!("--setenv=XDG_RUNTIME_DIR=/run/{}", self.name),
            format!("--setenv=HOME=/run/{}", self.name),
            "--setenv=LIBGL_ALWAYS_SOFTWARE=1".into(),
        ]);
        let p = &self.p;
        if self.backend == DisplayBackend::Gamescope {
            cmd.args([
                "--",
                "/usr/bin/gamescope",
                "--backend",
                "headless",
                "-W",
                &p.width.to_string(),
                "-H",
                &p.height.to_string(),
                "-r",
                &p.fps.to_string(),
                "--",
            ])
            .arg(app);
        } else {
            cmd.args([
                "--",
                "/usr/bin/weston",
                "--backend=headless-backend.so",
                "--use-pixman",
                &format!("--width={}", p.width),
                &format!("--height={}", p.height),
                "--no-config",
                "--idle-time=0",
                "--",
            ])
            .arg(app);
        }
        Ok(cmd)
    }
    pub fn launch(&mut self, app: &Path) -> io::Result<()> {
        if self.running {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        checked(&mut self.command(app)?)?;
        self.running = true;
        Ok(())
    }
    pub fn stop(&mut self) -> io::Result<()> {
        if self.running {
            checked(Command::new("systemctl").args(["stop", &self.name]))?;
            self.running = false
        }
        Ok(())
    }
    pub fn move_window(&mut self, _: u64) -> io::Result<()> {
        Err(io::ErrorKind::PermissionDenied.into())
    }
}
impl Drop for Native {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
