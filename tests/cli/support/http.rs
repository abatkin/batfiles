//! Loopback HTTP servers and transfer-failure fixtures.

use std::io::{BufRead as _, BufReader, Cursor, Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::JoinHandle;

/// What the local server answers one path with.
#[derive(Debug, Clone)]
pub(crate) enum Reply {
    /// The file itself.
    Body(&'static str),
    /// An owned binary response body.
    Bytes(Vec<u8>),
    /// A path the server does not have, answered 404.
    Missing,
    /// A response that is not a complete file, such as HTTP 204 or 206.
    NotAWholeFile { status: u16, body: &'static str },
    /// A permanent redirect to another path on the same server.
    RedirectTo(&'static str),
}

/// A loopback HTTP server with configurable responses and request counting.
pub(crate) struct Server {
    server: Arc<tiny_http::Server>,
    address: String,
    requests: Arc<AtomicUsize>,
    worker: Option<JoinHandle<()>>,
}

impl Server {
    /// Start a server answering each named path with the reply beside it.
    pub(crate) fn new(routes: &[(&'static str, Reply)]) -> Self {
        Self::serving(
            routes
                .iter()
                .map(|(path, reply)| ((*path).to_owned(), reply.clone()))
                .collect(),
        )
    }

    /// Start a server answering each path, built at run time, with the reply beside it.
    pub(crate) fn serving(routes: Vec<(String, Reply)>) -> Self {
        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").expect("a local HTTP server"));
        let address = format!("http://{}", server.server_addr());
        let requests = Arc::new(AtomicUsize::new(0));

        let worker = {
            let server = Arc::clone(&server);
            let requests = Arc::clone(&requests);
            std::thread::spawn(move || {
                // `Drop` unblocks the server so the request thread can exit.
                for request in server.incoming_requests() {
                    requests.fetch_add(1, Ordering::SeqCst);
                    // The first matching route wins.
                    let reply = routes
                        .iter()
                        .find(|(path, _)| *path == request.url())
                        .map_or(Reply::Missing, |(_, reply)| reply.clone());
                    let _ = request.respond(response(reply));
                }
            })
        };

        Self {
            server,
            address,
            requests,
            worker: Some(worker),
        }
    }

    /// Where the server is, as a manifest writes it: `http://127.0.0.1:<port>`.
    pub(crate) fn address(&self) -> &str {
        &self.address
    }

    /// How many requests have reached it.
    pub(crate) fn requests(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.server.unblock();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// One reply, as tiny_http sends it.
fn response(reply: Reply) -> tiny_http::Response<Cursor<Vec<u8>>> {
    match reply {
        Reply::Body(body) => tiny_http::Response::from_string(body),
        Reply::Bytes(body) => tiny_http::Response::from_data(body),
        Reply::Missing => tiny_http::Response::from_string("no such file\n").with_status_code(404),
        Reply::NotAWholeFile { status, body } => {
            tiny_http::Response::from_string(body).with_status_code(status)
        }
        Reply::RedirectTo(path) => tiny_http::Response::from_string("moved\n")
            .with_status_code(301)
            .with_header(
                tiny_http::Header::from_bytes("Location", path).expect("a location header"),
            ),
    }
}

/// Serve `body` with an overstated content length, then close the connection. Return the server
/// URL.
pub(crate) fn server_that_hangs_up(body: &'static str, promised: usize) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a local socket");
    let address = format!("http://{}", listener.local_addr().expect("its address"));
    std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().expect("a connection");
        let _ = socket.read(&mut [0u8; 1024]);
        let _ = write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Length: {promised}\r\nConnection: close\r\n\r\n{body}"
        );
        let _ = socket.flush();
    });
    address
}

/// One request a loopback HTTP server received: its target and its headers, names in
/// lowercase.
pub(crate) struct Request {
    pub(crate) target: String,
    #[cfg(unix)]
    headers: Vec<(String, String)>,
}

#[cfg(unix)]
impl Request {
    /// The value of the header `name`, given in lowercase.
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(seen, _)| seen == name)
            .map(|(_, value)| value.as_str())
    }
}

/// What a loopback HTTP server answers a request with: a status and a body.
pub(crate) type Answer = (u16, Vec<u8>);

/// Read one request and write its response on a plain or TLS connection.
pub(super) fn respond(socket: &mut (impl Read + Write), answer: &impl Fn(&Request) -> Answer) {
    let mut stream = BufReader::new(socket);
    let mut line = String::new();
    if stream.read_line(&mut line).is_err() {
        return;
    }
    let mut headers = Vec::new();
    loop {
        let mut header = String::new();
        match stream.read_line(&mut header) {
            Ok(0) | Err(_) => return,
            Ok(_) if header == "\r\n" => break,
            Ok(_) => {
                if let Some((name, value)) = header.split_once(':') {
                    headers.push((name.to_ascii_lowercase(), value.trim().to_owned()));
                }
            }
        }
    }
    #[cfg(not(unix))]
    drop(headers);
    let request = Request {
        target: line.split(' ').nth(1).unwrap_or_default().to_owned(),
        #[cfg(unix)]
        headers,
    };
    let (status, body) = answer(&request);
    let stream = stream.get_mut();
    let _ = write!(
        stream,
        "HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(&body);
}
