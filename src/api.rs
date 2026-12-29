use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Instance {
    pub name: String,
    pub url: String,
    pub user: String,
    pub pass: String,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct Torrent {
    pub name: String,
    pub size: i64,
    pub progress: f64,
    pub state: String,
    pub num_seeds: i64,
    pub num_leechs: i64,
    pub dlspeed: i64,
    pub upspeed: i64,
    pub eta: i64,
    pub uploaded: i64,
    pub ratio: f64,
    pub added_on: i64,
    pub category: String,
    pub tags: String,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct Server {
    pub dl_info_speed: i64,
    pub up_info_speed: i64,
    pub dl_rate_limit: i64,
    pub up_rate_limit: i64,
    pub alltime_dl: i64,
    pub alltime_ul: i64,
    pub free_space_on_disk: i64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Snapshot {
    pub torrents: HashMap<String, Torrent>,
    pub server_state: Server,
    #[serde(skip)]
    pub error: Option<String>,
    #[serde(skip)]
    pub loaded: bool,
}

pub enum Cmd {
    Action(&'static str, Vec<String>),
    Delete(Vec<String>, bool),
    Limit(bool, i64),
}

pub struct Worker {
    pub tx: mpsc::Sender<Cmd>,
    pub state: Arc<Mutex<Arc<Snapshot>>>,
}

struct Client {
    agent: ureq::Agent,
    inst: Instance,
    base: String,
}

impl Client {
    fn post(&self, path: &str, form: &[(&str, &str)]) -> Result<ureq::Response, ureq::Error> {
        self.agent
            .post(&format!("{}/api/v2/{path}", self.base))
            .set("Referer", &self.base)
            .send_form(form)
    }

    fn login(&self) -> Result<(), String> {
        if self.inst.user.is_empty() && self.inst.pass.is_empty() {
            return Ok(());
        }
        let body = self
            .post("auth/login", &[("username", &self.inst.user), ("password", &self.inst.pass)])
            .map_err(|e| e.to_string())?
            .into_string()
            .map_err(|e| e.to_string())?;
        if body.trim() == "Fails." {
            return Err("Wrong username or password".into());
        }
        Ok(())
    }

    fn fetch(&self) -> Result<Snapshot, String> {
        let url = format!("{}/api/v2/sync/maindata", self.base);
        let get = || self.agent.get(&url).set("Referer", &self.base).call();
        let res = match get() {
            Err(ureq::Error::Status(401 | 403, _)) => {
                self.login()?;
                get()
            }
            r => r,
        };
        let v: Value = res.map_err(|e| e.to_string())?.into_json().map_err(|e| e.to_string())?;
        let mut s: Snapshot = serde_json::from_value(v).map_err(|e| e.to_string())?;
        s.loaded = true;
        Ok(s)
    }

    fn run(&self, cmd: Cmd) -> Result<(), ureq::Error> {
        match cmd {
            Cmd::Action(action, hashes) => {
                let h = hashes.join("|");
                let form = [("hashes", h.as_str())];
                let res = self.post(&format!("torrents/{action}"), &form);
                // qBittorrent 4.x uses pause/resume instead of stop/start
                let old = match action {
                    "stop" => Some("torrents/pause"),
                    "start" => Some("torrents/resume"),
                    _ => None,
                };
                match (res, old) {
                    (Err(ureq::Error::Status(404, _)), Some(p)) => self.post(p, &form)?,
                    (r, _) => r?,
                };
            }
            Cmd::Delete(hashes, files) => {
                let h = hashes.join("|");
                let f = files.to_string();
                self.post("torrents/delete", &[("hashes", &h), ("deleteFiles", &f)])?;
            }
            Cmd::Limit(download, bytes) => {
                let p = if download { "transfer/setDownloadLimit" } else { "transfer/setUploadLimit" };
                self.post(p, &[("limit", &bytes.to_string())])?;
            }
        }
        Ok(())
    }
}

pub fn spawn(inst: Instance, interval: Duration, repaint: impl Fn() + Send + 'static) -> Worker {
    let (tx, rx) = mpsc::channel();
    let state = Arc::new(Mutex::new(Arc::new(Snapshot::default())));
    let shared = state.clone();
    std::thread::spawn(move || {
        let base = inst.url.trim().trim_end_matches('/').to_string();
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(15)).build();
        let c = Client { agent, inst, base };
        let mut failed = c.login().err();
        loop {
            let mut snap = c.fetch().unwrap_or_else(|e| Snapshot {
                error: Some(e),
                loaded: true,
                ..Default::default()
            });
            if let Some(e) = failed.take() {
                snap.error = Some(e);
            }
            *shared.lock().unwrap() = Arc::new(snap);
            repaint();
            match rx.recv_timeout(interval) {
                Ok(cmd) => failed = c.run(cmd).err().map(|e| e.to_string()),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    Worker { tx, state }
}
