//! A loopback forge with GitHub's release API, serving the releases a test publishes, whose
//! assets it may replace between runs, and recording what it is asked.

use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use super::sha256;

/// Where repositories' API paths start, under the API base `/api/v3`.
const REPOSITORIES: &str = "/api/v3/repos/";

/// The ID of the first repository published; later ones count up from it.
const FIRST_REPOSITORY_ID: u64 = 42;

/// The ID of the first release published; later ones count up from it.
const FIRST_RELEASE_ID: u64 = 7;

/// One asset of the release.
#[derive(Debug, Clone)]
pub(crate) struct ForgeAsset {
    pub(crate) id: u64,
    pub(crate) name: String,
    /// What the listing describes: its size, and, unless `digest` says otherwise, its digest.
    pub(crate) bytes: Vec<u8>,
    /// The listing's `digest`, if any.
    pub(crate) digest: Option<String>,
    /// Optional browser link in the asset listing.
    pub(crate) browser_url: Option<&'static str>,
    /// What a download receives, when it is not `bytes`.
    pub(crate) served: Option<Vec<u8>>,
}

impl ForgeAsset {
    /// The asset `id`, named `name`, holding `bytes`, which the forge's digest describes.
    pub(crate) fn new(id: u64, name: &str, bytes: &[u8]) -> Self {
        Self {
            id,
            name: name.to_owned(),
            bytes: bytes.to_vec(),
            digest: Some(format!("sha256:{}", sha256(bytes))),
            browser_url: None,
            served: None,
        }
    }
}

/// One release a forge serves: its repository as `OWNER/REPO`, its tag, and its assets.
#[derive(Debug, Clone)]
pub(crate) struct ForgeRelease {
    pub(crate) repository: String,
    pub(crate) tag: String,
    pub(crate) assets: Vec<ForgeAsset>,
}

impl ForgeRelease {
    pub(crate) fn new(repository: &str, tag: &str, assets: Vec<ForgeAsset>) -> Self {
        Self {
            repository: repository.to_owned(),
            tag: tag.to_owned(),
            assets,
        }
    }
}

/// A published release, with the IDs the forge gave it and its repository.
struct Published {
    repository_id: u64,
    id: u64,
    release: ForgeRelease,
}

/// How the HTTP listener handles new connections.
#[derive(Clone, Copy)]
enum Availability {
    Online,
    Offline,
    Stopped,
}

/// What the forge serves.
struct State {
    availability: Availability,
    /// In publication order: a repository's latest release is the last published for it.
    releases: Vec<Published>,
    /// The token every request must carry as `Authorization: Bearer <token>`, if any.
    token: Option<String>,
}

impl State {
    fn new(releases: Vec<ForgeRelease>, token: Option<String>) -> Self {
        let mut state = Self {
            availability: Availability::Online,
            releases: Vec::new(),
            token,
        };
        releases
            .into_iter()
            .for_each(|release| state.publish(release));
        state
    }

    /// Publish `release` as its repository's latest, giving it the next release ID and, for a
    /// repository not seen before, the next repository ID.
    fn publish(&mut self, release: ForgeRelease) {
        let known = self
            .releases
            .iter()
            .find(|published| published.release.repository == release.repository)
            .map(|published| published.repository_id);
        let repositories = self
            .releases
            .iter()
            .map(|published| published.repository_id)
            .max()
            .map_or(FIRST_REPOSITORY_ID, |id| id + 1);
        let id = self
            .releases
            .iter()
            .map(|published| published.id)
            .max()
            .map_or(FIRST_RELEASE_ID, |id| id + 1);
        self.releases.push(Published {
            repository_id: known.unwrap_or(repositories),
            id,
            release,
        });
    }
}

/// One request the forge received: its target, and its `Authorization` header.
#[derive(Debug, Clone)]
pub(crate) struct Asked {
    pub(crate) target: String,
    pub(crate) authorization: Option<String>,
}

/// A loopback forge.
pub(crate) struct ForgeServer {
    origin: String,
    state: Arc<Mutex<State>>,
    asked: Arc<Mutex<Vec<Asked>>>,
    /// The HTTP server, unblocked and joined when the forge stops.
    http: Option<(SocketAddr, JoinHandle<()>)>,
}

impl ForgeServer {
    /// A forge over plain HTTP, serving `assets` as release `v1.0` of `owner/tool`, answering
    /// anyone.
    pub(crate) fn http(assets: Vec<ForgeAsset>) -> Self {
        Self::http_releases(vec![ForgeRelease::new("owner/tool", "v1.0", assets)])
    }

    /// A forge over plain HTTP, serving `releases`, published in order, answering anyone.
    pub(crate) fn http_releases(releases: Vec<ForgeRelease>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a local HTTP server");
        let address = listener.local_addr().expect("the forge address");
        let state = Arc::new(Mutex::new(State::new(releases, None)));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let worker = {
            let (state, asked) = (Arc::clone(&state), Arc::clone(&asked));
            std::thread::spawn(move || {
                for mut socket in listener.incoming().flatten() {
                    match state.lock().expect("the releases").availability {
                        Availability::Stopped => break,
                        Availability::Offline => continue,
                        Availability::Online => {}
                    }
                    let idle = Some(std::time::Duration::from_secs(10));
                    let _ = socket.set_read_timeout(idle);
                    let _ = socket.set_write_timeout(idle);
                    super::http::respond(&mut socket, &|r| {
                        answer(&state, &asked, &r.target, r.header("authorization"))
                    });
                }
            })
        };
        Self {
            origin: format!("http://{address}"),
            state,
            asked,
            http: Some((address, worker)),
        }
    }

    /// Drop connections without answering during the check, keeping the port reserved.
    pub(crate) fn offline(&self, check: impl FnOnce()) {
        assert!(self.http.is_some(), "offline requires a plain HTTP forge");
        self.state.lock().expect("the releases").availability = Availability::Offline;
        check();
        self.state.lock().expect("the releases").availability = Availability::Online;
    }

    /// A forge over HTTPS, with a certificate `authority` issues, serving `assets` as release
    /// `v1.0` of `owner/tool` only to requests carrying `token`.
    #[cfg(target_os = "linux")]
    pub(crate) fn https(
        authority: &super::Authority,
        assets: Vec<ForgeAsset>,
        token: &str,
    ) -> Self {
        Self::https_releases(
            authority,
            vec![ForgeRelease::new("owner/tool", "v1.0", assets)],
            token,
        )
    }

    /// A forge over HTTPS, with a certificate `authority` issues, serving `releases`, published
    /// in order, only to requests carrying `token`.
    #[cfg(target_os = "linux")]
    pub(crate) fn https_releases(
        authority: &super::Authority,
        releases: Vec<ForgeRelease>,
        token: &str,
    ) -> Self {
        let state = Arc::new(Mutex::new(State::new(releases, Some(token.to_owned()))));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let server = {
            let (state, asked) = (Arc::clone(&state), Arc::clone(&asked));
            super::HttpsServer::answering(authority, super::Groups::HybridAndClassical, move |r| {
                answer(&state, &asked, &r.target, r.header("authorization"))
            })
        };
        Self {
            origin: server.address().to_owned(),
            state,
            asked,
            http: None,
        }
    }

    /// The `[forges.corp]` declaration of this forge, with `credentials`.
    pub(crate) fn declaration(&self, credentials: &str) -> String {
        format!(
            "[forges.corp]\norigin = \"{origin}\"\napi = \"{origin}/api/v3\"\n\
             credentials = \"{credentials}\"\n",
            origin = self.origin
        )
    }

    /// Change the first release's assets.
    pub(crate) fn update(&self, change: impl FnOnce(&mut Vec<ForgeAsset>)) {
        let mut state = self.state.lock().expect("the releases");
        change(&mut state.releases[0].release.assets);
    }

    /// Publish `release` as its repository's latest.
    pub(crate) fn publish(&self, release: ForgeRelease) {
        self.state.lock().expect("the releases").publish(release);
    }

    /// Every request received, in order.
    pub(crate) fn asked(&self) -> Vec<Asked> {
        self.asked.lock().expect("the requests").clone()
    }

    /// Whether the asset `id`'s bytes were asked for.
    pub(crate) fn downloaded(&self, id: u64) -> bool {
        let path = format!("/releases/assets/{id}");
        self.asked()
            .iter()
            .any(|asked| asked.target.starts_with(REPOSITORIES) && asked.target.ends_with(&path))
    }

    /// Forget the requests received so far.
    pub(crate) fn forget(&self) {
        self.asked.lock().expect("the requests").clear();
    }

    /// Stop answering: an HTTP forge's port refuses connections from now on.
    pub(crate) fn stop(self) {
        drop(self);
    }
}

impl Drop for ForgeServer {
    fn drop(&mut self) {
        if let Some((address, worker)) = self.http.take() {
            self.state.lock().expect("the releases").availability = Availability::Stopped;
            // Wake the listener so the worker can exit.
            let _ = TcpStream::connect(address);
            let _ = worker.join();
        }
    }
}

/// What the forge answers `target` with, given `authorization`, recording the request.
fn answer(
    state: &Mutex<State>,
    asked: &Mutex<Vec<Asked>>,
    target: &str,
    authorization: Option<&str>,
) -> (u16, Vec<u8>) {
    asked.lock().expect("the requests").push(Asked {
        target: target.to_owned(),
        authorization: authorization.map(str::to_owned),
    });
    let state = state.lock().expect("the releases");
    let not_found = (404, b"{\"message\":\"Not Found\"}".to_vec());
    if let Some(token) = &state.token
        && authorization != Some(&*format!("Bearer {token}"))
    {
        return not_found;
    }
    let Some((repository, path)) = target.strip_prefix(REPOSITORIES).and_then(|rest| {
        let owner = rest.find('/')?;
        let end = rest[owner + 1..]
            .find('/')
            .map_or(rest.len(), |at| owner + 1 + at);
        Some(rest.split_at(end))
    }) else {
        return not_found;
    };
    let releases: Vec<&Published> = state
        .releases
        .iter()
        .filter(|published| published.release.repository == repository)
        .collect();
    let Some(latest) = releases.last() else {
        return not_found;
    };
    let json = |body: String| (200, body.into_bytes());
    let release = |published: &Published| {
        json(format!(
            "{{\"id\":{},\"tag_name\":\"{}\"}}",
            published.id, published.release.tag
        ))
    };
    if path.is_empty() {
        return json(format!(
            "{{\"id\":{},\"full_name\":\"{repository}\"}}",
            latest.repository_id
        ));
    }
    if path == "/releases/latest" {
        return release(latest);
    }
    if let Some(tag) = path.strip_prefix("/releases/tags/") {
        return releases
            .iter()
            .find(|published| published.release.tag == tag)
            .map_or(not_found, |published| release(published));
    }
    if let Some(id) = path.strip_prefix("/releases/assets/") {
        return releases
            .iter()
            .flat_map(|published| &published.release.assets)
            .find(|asset| asset.id.to_string() == id)
            .map_or(not_found, |asset| {
                (
                    200,
                    asset.served.clone().unwrap_or_else(|| asset.bytes.clone()),
                )
            });
    }
    let listing = path
        .strip_prefix("/releases/")
        .and_then(|rest| rest.strip_suffix("/assets?per_page=100"));
    let Some(published) = listing.and_then(|id| {
        releases
            .iter()
            .find(|published| published.id.to_string() == id)
    }) else {
        return not_found;
    };
    let listed: Vec<String> = published
        .release
        .assets
        .iter()
        .map(|asset| {
            let digest = asset
                .digest
                .as_ref()
                .map(|digest| format!(",\"digest\":\"{digest}\""))
                .unwrap_or_default();
            let browser = asset
                .browser_url
                .map(|url| format!(",\"browser_download_url\":\"{url}\""))
                .unwrap_or_default();
            format!(
                "{{\"id\":{},\"name\":\"{}\",\"size\":{}{browser}{digest}}}",
                asset.id,
                asset.name,
                asset.bytes.len()
            )
        })
        .collect();
    json(format!("[{}]", listed.join(",")))
}
