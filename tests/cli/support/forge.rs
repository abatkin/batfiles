//! A loopback forge with GitHub's release API, serving one repository, `owner/tool`, and its
//! release `v1.0`, whose assets a test replaces between runs, recording what it is asked.

use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use super::sha256;

/// The repository's API path, under the API base `/api/v3`.
const REPOSITORY: &str = "/api/v3/repos/owner/tool";

/// One asset of the release.
#[derive(Debug, Clone)]
pub(crate) struct ForgeAsset {
    pub(crate) id: u64,
    pub(crate) name: String,
    /// What the listing describes: its size, and, unless `digest` says otherwise, its digest.
    pub(crate) bytes: Vec<u8>,
    /// The listing's `digest`, if any.
    pub(crate) digest: Option<String>,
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
            served: None,
        }
    }
}

/// What the forge serves.
struct State {
    assets: Vec<ForgeAsset>,
    /// The token every request must carry as `Authorization: Bearer <token>`, if any.
    token: Option<String>,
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
    http: Option<(Arc<tiny_http::Server>, JoinHandle<()>)>,
}

impl ForgeServer {
    /// A forge over plain HTTP, serving `assets`, answering anyone.
    pub(crate) fn http(assets: Vec<ForgeAsset>) -> Self {
        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").expect("a local HTTP server"));
        let origin = format!("http://{}", server.server_addr());
        let state = Arc::new(Mutex::new(State {
            assets,
            token: None,
        }));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let worker = {
            let (server, state, asked) =
                (Arc::clone(&server), Arc::clone(&state), Arc::clone(&asked));
            std::thread::spawn(move || {
                for request in server.incoming_requests() {
                    let authorization = request
                        .headers()
                        .iter()
                        .find(|header| header.field.equiv("authorization"))
                        .map(|header| header.value.as_str().to_owned());
                    let (status, body) =
                        answer(&state, &asked, request.url(), authorization.as_deref());
                    let _ = request
                        .respond(tiny_http::Response::from_data(body).with_status_code(status));
                }
            })
        };
        Self {
            origin,
            state,
            asked,
            http: Some((server, worker)),
        }
    }

    /// A forge over HTTPS, with a certificate `authority` issues, serving `assets` only to
    /// requests carrying `token`.
    #[cfg(target_os = "linux")]
    pub(crate) fn https(
        authority: &super::Authority,
        assets: Vec<ForgeAsset>,
        token: &str,
    ) -> Self {
        let state = Arc::new(Mutex::new(State {
            assets,
            token: Some(token.to_owned()),
        }));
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

    /// Change the release's assets.
    pub(crate) fn update(&self, change: impl FnOnce(&mut Vec<ForgeAsset>)) {
        change(&mut self.state.lock().expect("the release").assets);
    }

    /// Every request received, in order.
    pub(crate) fn asked(&self) -> Vec<Asked> {
        self.asked.lock().expect("the requests").clone()
    }

    /// Whether the asset `id`'s bytes were asked for.
    pub(crate) fn downloaded(&self, id: u64) -> bool {
        let path = format!("{REPOSITORY}/releases/assets/{id}");
        self.asked().iter().any(|asked| asked.target == path)
    }

    /// Forget the requests received so far.
    pub(crate) fn forget(&self) {
        self.asked.lock().expect("the requests").clear();
    }

    /// Stop answering: an HTTP forge's port refuses connections from now on.
    pub(crate) fn stop(mut self) {
        if let Some((server, worker)) = self.http.take() {
            server.unblock();
            let _ = worker.join();
        }
    }
}

impl Drop for ForgeServer {
    fn drop(&mut self) {
        if let Some((server, worker)) = self.http.take() {
            server.unblock();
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
    let state = state.lock().expect("the release");
    let not_found = (404, b"{\"message\":\"Not Found\"}".to_vec());
    if let Some(token) = &state.token
        && authorization != Some(&*format!("Bearer {token}"))
    {
        return not_found;
    }
    let Some(path) = target.strip_prefix(REPOSITORY) else {
        return not_found;
    };
    let json = |body: String| (200, body.into_bytes());
    match path {
        "" => json("{\"id\":42,\"full_name\":\"owner/tool\"}".to_owned()),
        "/releases/tags/v1.0" | "/releases/latest" => {
            json("{\"id\":7,\"tag_name\":\"v1.0\"}".to_owned())
        }
        "/releases/7/assets?per_page=100" => {
            let listed: Vec<String> = state
                .assets
                .iter()
                .map(|asset| {
                    let digest = asset
                        .digest
                        .as_ref()
                        .map(|digest| format!(",\"digest\":\"{digest}\""))
                        .unwrap_or_default();
                    format!(
                        "{{\"id\":{},\"name\":\"{}\",\"size\":{},\"browser_download_url\":\
                         \"https://dl.example.com/{}\"{digest}}}",
                        asset.id,
                        asset.name,
                        asset.bytes.len(),
                        asset.name
                    )
                })
                .collect();
            json(format!("[{}]", listed.join(",")))
        }
        _ => path
            .strip_prefix("/releases/assets/")
            .and_then(|id| state.assets.iter().find(|asset| asset.id.to_string() == id))
            .map_or(not_found, |asset| {
                (
                    200,
                    asset.served.clone().unwrap_or_else(|| asset.bytes.clone()),
                )
            }),
    }
}
