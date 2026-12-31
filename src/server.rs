use crate::{Config, Error, Result, install};
use std::os::unix::fs::PermissionsExt;
use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

pub const INFERENCE: &str = "http://localhost/inference";
pub const TIMEOUT: Duration = Duration::from_secs(300);

pub struct Server {
    child: Child,
    _dir: TempDir,
    pub socket: PathBuf,
}

impl Server {
    pub fn start(config: Config) -> Result<Self> {
        let (executable, model) = install(&config)?;
        // Keep the socket path short even on macOS, where TMPDIR can be very long.
        let dir = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .prefix("fw-")
            .tempdir_in("/tmp")?;
        let socket = dir.path().join("s.sock");
        let child = Command::new(executable)
            .current_dir(dir.path())
            .arg("--model")
            .arg(model)
            .arg("--host")
            .arg(&socket)
            .arg("--language")
            .arg(config.language)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| Error::Server(format!("cannot launch: {e}")))?;
        let mut server = Self {
            child,
            _dir: dir,
            socket,
        };
        let http = server.http(Duration::from_secs(2))?;
        let start = Instant::now();
        loop {
            if let Some(status) = server.child.try_wait()? {
                return Err(Error::Server(format!(
                    "exited during startup ({status}), check the model and server paths"
                )));
            }
            if http
                .get("http://localhost/health")
                .send()
                .is_ok_and(|r| r.status().is_success())
            {
                return Ok(server);
            }
            if start.elapsed() > Duration::from_secs(120) {
                return Err(Error::Server("startup timed out".into()));
            }
            thread::sleep(Duration::from_millis(100));
        }
    }

    pub fn http(&self, timeout: Duration) -> Result<reqwest::blocking::Client> {
        Ok(reqwest::blocking::Client::builder()
            .no_proxy()
            .unix_socket(self.socket.clone())
            .timeout(timeout)
            .build()?)
    }

    pub fn stop(&mut self) -> Result<()> {
        if self.child.try_wait()?.is_none() {
            self.child.kill()?;
        }
        self.child.wait()?;
        Ok(())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
