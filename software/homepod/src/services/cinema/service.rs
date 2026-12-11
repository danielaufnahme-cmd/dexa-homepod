//! The `CinemaService`: library view, resume state, stop / control commands and delete.
use super::*;

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Stored {
    pub(super) marks: HashMap<String, Mark>,
    /// A movie handed to the Desktop Mode helper: read back after the restart (`reconcile`).
    #[serde(default)]
    pub(super) pending: Option<Pending>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct Pending {
    pub(super) token: String,
    pub(super) id: String,
    pub(super) start_s: f64,
}
pub(super) struct Playing {
    pub(super) gen: u64,
    pub(super) id: String,
    pub(super) tx: tokio::sync::mpsc::UnboundedSender<Value>,
    pub(super) stop: Option<tokio::sync::oneshot::Sender<()>>,
}
pub struct CinemaService {
    pub(super) bus: Bus,
    pub(super) cfg: MoviesConfig,
    pub(super) path: PathBuf,
    pub(super) movies_root: PathBuf,
    pub(super) series_root: PathBuf,
    pub(super) sock: PathBuf,
    pub(super) stored: Mutex<Stored>,
    pub(super) library: Mutex<CinemaLibrary>,
    pub(super) pb: Mutex<CinemaPlayback>,
    pub(super) playing: Mutex<Option<Playing>>,
    pub(super) gen: Mutex<u64>,
    pub(super) rt: tokio::runtime::Handle,
    pub(super) data_dir: PathBuf,
}

/// The player program. `HOMEPOD_MPV` replaces it (tests use a fake player; nothing else sets it).
pub(super) fn mpv_bin() -> String {
    std::env::var("HOMEPOD_MPV")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "mpv".into())
}

/// `path` if it is a file (or a link, which is removed itself, never its target) that lies in one of the library
/// `roots`, checked with every link of its folder resolved. Anything else (a USB drive, a folder, a root) is refused.
pub fn library_file(roots: &[&Path], path: &Path) -> Result<PathBuf> {
    let Some(name) = path.file_name() else {
        bail!("Not a file of the library")
    };
    let meta = std::fs::symlink_metadata(path).context("The file is already gone")?;
    if meta.is_dir() {
        bail!("Not a file of the library");
    }
    let parent = path
        .parent()
        .and_then(|p| p.canonicalize().ok())
        .context("The file is already gone")?;
    let inside = roots
        .iter()
        .any(|r| r.canonicalize().is_ok_and(|rc| parent.starts_with(&rc)));
    if !inside {
        bail!("That file is not in the Movies or Series folder");
    }
    Ok(parent.join(name))
}
/// Remove the folders above a deleted file while they are empty, up to (not including) its library root.
fn remove_empty_parents(roots: &[&Path], file: &Path) {
    let Some(root) = roots
        .iter()
        .filter_map(|r| r.canonicalize().ok())
        .find(|r| file.starts_with(r))
    else {
        return;
    };
    let mut dir = file.parent();
    while let Some(d) = dir {
        if d == root || !d.starts_with(&root) || std::fs::remove_dir(d).is_err() {
            break;
        }
        dir = d.parent();
    }
}

/// The configured folder, or `<data_dir>/<fallback>` when the (default) folder is not there.
pub fn pick_dir(configured: &str, data_dir: &Path, fallback: &str) -> PathBuf {
    let p = PathBuf::from(configured);
    if p.is_dir() || (!configured.is_empty() && !configured.starts_with("/var/lib/homepod/")) {
        p
    } else {
        data_dir.join(fallback)
    }
}

impl CinemaService {
    pub fn new_in(
        bus: Bus,
        config: &crate::config::Config,
        data_dir: &Path,
        rt: tokio::runtime::Handle,
    ) -> Self {
        let cfg: MoviesConfig = config.section("movies");
        let path = data_dir.join("state").join("cinema.json");
        let stored = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let sock_dir = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .unwrap_or_else(std::env::temp_dir);
        Self {
            bus,
            movies_root: pick_dir(&cfg.movies_dir, data_dir, "Movies"),
            series_root: pick_dir(&cfg.series_dir, data_dir, "Series"),
            cfg,
            path,
            sock: sock_dir.join(format!("homepod-mpv-{}.sock", std::process::id())),
            stored: Mutex::new(stored),
            library: Mutex::new(CinemaLibrary::default()),
            pb: Mutex::new(CinemaPlayback {
                state: "stopped".into(),
                volume: 100.0,
                ..Default::default()
            }),
            playing: Mutex::new(None),
            gen: Mutex::new(0),
            rt,
            data_dir: data_dir.to_path_buf(),
        }
    }

    pub fn available(&self) -> bool {
        let bin = mpv_bin();
        // `binary_exists` wants a bare program name; a test's fake player is a path.
        if bin.contains('/') {
            Path::new(&bin).is_file()
        } else {
            crate::services::toolhub::binary_exists(&bin)
        }
    }

    pub(super) fn save(&self) {
        if let Some(d) = self.path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let tmp = self.path.with_extension("json.tmp");
        if let Ok(text) = serde_json::to_string(&*self.stored.lock().unwrap()) {
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, &self.path);
            }
        }
    }

    /// Re-read both folders (blocking file system walk).
    pub fn scan(&self) {
        let lib = build_library(&self.movies_root, &self.series_root);
        *self.library.lock().unwrap() = lib;
        self.emit_library();
    }
    /// The library with resume marks applied.
    pub fn library_view(&self) -> CinemaLibrary {
        let mut lib = self.library.lock().unwrap().clone();
        lib.available = self.available();
        let marks = &self.stored.lock().unwrap().marks;
        let apply = |i: &mut CinemaItem| {
            if let Some(m) = marks.get(&i.id) {
                i.position_s = m.position_s;
                i.duration_s = m.duration_s;
                i.watched = m.watched;
            }
        };
        lib.movies.iter_mut().for_each(apply);
        lib.shows
            .iter_mut()
            .flat_map(|s| s.seasons.iter_mut())
            .flat_map(|s| s.episodes.iter_mut())
            .for_each(apply);
        lib
    }
    pub fn emit_library(&self) {
        self.bus.emit(Event::CinemaLibrary(self.library_view()));
    }

    pub fn emit_playback(&self) {
        self.bus
            .emit(Event::CinemaPlayback(self.pb.lock().unwrap().clone()));
    }
    pub fn find_item(&self, id: &str) -> Option<CinemaItem> {
        let lib = self.library_view();
        lib.movies.iter().find(|m| m.id == id).cloned().or_else(|| {
            lib.shows
                .iter()
                .flat_map(|s| s.seasons.iter())
                .flat_map(|s| s.episodes.iter())
                .find(|e| e.id == id)
                .cloned()
        })
    }

    pub fn set_watched(&self, id: &str, watched: bool) {
        if self.find_item(id).is_none() {
            return;
        }
        {
            let mut g = self.stored.lock().unwrap();
            let m = g.marks.entry(id.to_owned()).or_default();
            m.watched = watched;
            if watched || !watched {
                m.position_s = 0.0;
            }
        }
        self.save();
        self.emit_library();
    }

    pub fn stop(&self) {
        let tx = self
            .playing
            .lock()
            .unwrap()
            .as_mut()
            .and_then(|p| p.stop.take());
        if let Some(tx) = tx {
            let _ = tx.send(());
        }
    }

    pub fn ctl(&self, action: &str, value: f64) -> Result<()> {
        let g = self.playing.lock().unwrap();
        let Some(p) = g.as_ref() else {
            bail!("Nothing is playing")
        };
        let Some(cmd) = ctl_to_mpv(action, value) else {
            bail!("Unknown or out-of-range control")
        };
        let _ = p.tx.send(cmd);
        Ok(())
    }

    pub fn playback(&self) -> CinemaPlayback {
        self.pb.lock().unwrap().clone()
    }

    /// The movies folder and the series folder in use.
    pub fn roots(&self) -> (PathBuf, PathBuf) {
        (self.movies_root.clone(), self.series_root.clone())
    }

    /// Delete a movie or episode (item id) or every episode of a series (`show:<name>`) from the library folders, with
    /// the resume marks. Stops it first when it plays. Returns the name for the message.
    pub fn delete(&self, id: &str) -> Result<String> {
        let lib = self.library_view();
        let (name, items): (String, Vec<CinemaItem>) = if let Some(show) = id.strip_prefix("show:")
        {
            let Some(s) = lib.shows.iter().find(|s| s.name == show) else {
                bail!("That series is not in the library")
            };
            (
                s.name.clone(),
                s.seasons
                    .iter()
                    .flat_map(|x| x.episodes.iter().cloned())
                    .collect(),
            )
        } else {
            let Some(item) = self.find_item(id) else {
                bail!("That title is not in the library")
            };
            let name = if item.kind == "episode" && !item.show.is_empty() {
                format!("{} S{}E{}", item.show, item.season, item.episode)
            } else {
                item.title.clone()
            };
            (name, vec![item])
        };
        let playing = self.playing.lock().unwrap().as_ref().map(|p| p.id.clone());
        if playing.is_some_and(|p| items.iter().any(|i| i.id == p)) {
            self.stop();
        }
        let roots = [self.movies_root.as_path(), self.series_root.as_path()];
        let mut first_err = None;
        for item in &items {
            let res = library_file(&roots, Path::new(&item.path)).and_then(|p| {
                std::fs::remove_file(&p).with_context(|| format!("delete {}", item.title))?;
                remove_empty_parents(&roots, &p);
                Ok(())
            });
            match res {
                Ok(()) => {
                    self.stored.lock().unwrap().marks.remove(&item.id);
                }
                Err(e) => {
                    first_err.get_or_insert(e);
                }
            }
        }
        self.save();
        self.scan();
        match first_err {
            Some(e) => Err(e),
            None => Ok(name),
        }
    }

    pub fn next(self: &Arc<Self>) -> Result<()> {
        let id = self.playing.lock().unwrap().as_ref().map(|p| p.id.clone());
        let Some(id) = id else {
            bail!("Nothing is playing")
        };
        let Some(n) = next_episode(&self.library_view(), &id) else {
            bail!("There is no next episode")
        };
        self.play(&n.id)
    }
}
