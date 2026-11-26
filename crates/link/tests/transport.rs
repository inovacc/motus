//! The link transport end to end, in one process, on loopback (`127.0.0.1`, port 0): a tiny
//! implementation of the `Link` service behind the real TLS listener, and the real client. Each
//! machine has its own identity and peer files in a temp folder; nothing touches the real data
//! folder and nothing binds another address.

use std::net::{IpAddr, SocketAddr, TcpListener};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use link::client::{self, Options, Resolver, Timeouts};
use link::code::{self, Code, LinkError, TRAILER};
use link::grants::Grant;
use link::identity::{self, Identity};
use link::peers::{Peer, Store};
use link::proto::link_client::LinkClient;
use link::proto::link_server::Link;
use link::proto::{
    Ack, BuildEvent, BuildRequest, BundleChunk, BundleRef, HelloReply, HelloRequest, Message,
    TaskRef, TaskRequest, TaskState, ToolCallReply, ToolCallRequest,
};
use link::server::{self, Caller, Options as ServerOptions, Stats};
use tempfile::TempDir;
use tokio::io::AsyncReadExt;
use tokio::sync::oneshot;
use tonic::transport::Channel;
use tonic::{Request, Response, Status, Streaming};

// ---- the service under test ------------------------------------------------------------------

#[derive(Clone, Default)]
struct Probe {
    entered: Arc<AtomicUsize>,
    callers: Arc<Mutex<Vec<Caller>>>,
}

type Events = Pin<Box<dyn tokio_stream::Stream<Item = Result<BuildEvent, Status>> + Send>>;

#[tonic::async_trait]
impl Link for Probe {
    async fn hello(&self, request: Request<HelloRequest>) -> Result<Response<HelloReply>, Status> {
        self.entered.fetch_add(1, Ordering::SeqCst);
        let caller = server::caller(&request).cloned();
        let name = caller.as_ref().map(|c| c.name.clone()).unwrap_or_default();
        if let Some(c) = caller {
            self.callers.lock().unwrap().push(c);
        }
        Ok(Response::new(HelloReply {
            protocol: 1,
            version: "test".into(),
            name,
            ..HelloReply::default()
        }))
    }

    /// Refuses with the code whose text is in `Message.text` (a test device: the real service
    /// decides for itself).
    async fn msg_send(&self, request: Request<Message>) -> Result<Response<Ack>, Status> {
        self.entered.fetch_add(1, Ordering::SeqCst);
        let text = request.into_inner().text;
        if text == "raw-without-trailer" {
            return Err(Status::permission_denied("no trailer here"));
        }
        // A size probe: the answer is how many bytes of text arrived.
        if text.starts_with("size:") {
            return Ok(Response::new(Ack {
                id: text.len().to_string(),
            }));
        }
        Err(Code::parse(&text).into_status("asked for"))
    }

    async fn tool_call(
        &self,
        _: Request<ToolCallRequest>,
    ) -> Result<Response<ToolCallReply>, Status> {
        Err(Status::unimplemented("not under test"))
    }

    async fn task_submit(&self, _: Request<TaskRequest>) -> Result<Response<TaskState>, Status> {
        Err(Status::unimplemented("not under test"))
    }

    async fn task_status(&self, _: Request<TaskRef>) -> Result<Response<TaskState>, Status> {
        Err(Status::unimplemented("not under test"))
    }

    async fn task_cancel(&self, _: Request<TaskRef>) -> Result<Response<TaskState>, Status> {
        Err(Status::unimplemented("not under test"))
    }

    async fn build_push(
        &self,
        _: Request<Streaming<BundleChunk>>,
    ) -> Result<Response<BundleRef>, Status> {
        Err(Status::unimplemented("not under test"))
    }

    type BuildRunStream = Events;

    async fn build_run(
        &self,
        _: Request<BuildRequest>,
    ) -> Result<Response<Self::BuildRunStream>, Status> {
        Err(Status::unimplemented("not under test"))
    }

    async fn build_cancel(&self, _: Request<TaskRef>) -> Result<Response<Ack>, Status> {
        Err(Status::unimplemented("not under test"))
    }
}

// ---- machines and servers --------------------------------------------------------------------

struct Machine {
    _tmp: TempDir,
    name: String,
    link_dir: PathBuf,
    identity: Identity,
    store: Store,
}

fn machine(name: &str) -> Machine {
    let tmp = tempfile::tempdir().unwrap();
    let link_dir = tmp.path().join("link");
    let identity = identity::load_or_create(&link_dir, name).unwrap();
    Machine {
        store: Store::new(&link_dir),
        link_dir,
        name: name.into(),
        identity,
        _tmp: tmp,
    }
}

impl Machine {
    /// The identity loaded again from its folder (`Identity` is not `Clone`, on purpose).
    fn reload(&self) -> Identity {
        identity::load_or_create(&self.link_dir, &self.name).unwrap()
    }
}

/// `holder` stores `other` under `name`, dialed at `host`.
fn store_peer(holder: &Machine, name: &str, other: &Machine, host: &str) {
    holder
        .store
        .put(&Peer {
            name: name.into(),
            pin: other.identity.pin.clone(),
            host: host.into(),
            last_address: None,
            grants: vec![Grant::Full],
            suspended: false,
        })
        .unwrap();
}

struct Running {
    port: u16,
    probe: Probe,
    stats: Arc<Stats>,
    stop: Option<oneshot::Sender<()>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Running {
    async fn stop(mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(task) = self.task.take() {
            let _ = tokio::time::timeout(Duration::from_secs(5), task).await;
        }
    }
}

fn open_options() -> ServerOptions {
    ServerOptions {
        handshake_timeout: Duration::from_secs(3),
        max_handshakes: server::MAX_HANDSHAKES,
        // The test's own filter: loopback is not admitted in production.
        admit: Arc::new(|_| true),
        stats: Arc::default(),
    }
}

fn serve(machine: &Machine, options: ServerOptions) -> Running {
    serve_on(machine, "127.0.0.1", 0, options)
}

/// Serves on `ip`, `port` (0: any). The caller keeps to loopback addresses.
fn serve_on(machine: &Machine, ip: &str, port: u16, options: ServerOptions) -> Running {
    assert!(ip.starts_with("127."), "a test binds loopback only");
    let listener = TcpListener::bind((ip, port)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let probe = Probe::default();
    let stats = options.stats.clone();
    let (stop, stopped) = oneshot::channel::<()>();
    let (store, identity, service) = (machine.store.clone(), machine.reload(), probe.clone());
    let task = tokio::spawn(async move {
        let _ = server::serve(listener, service, &store, &identity, options, async {
            let _ = stopped.await;
        })
        .await;
    });
    Running {
        port,
        probe,
        stats,
        stop: Some(stop),
        task: Some(task),
    }
}

fn client_options(port: u16) -> Options {
    Options {
        port,
        timeouts: Timeouts {
            connect: Duration::from_secs(2),
            handshake: Duration::from_secs(3),
        },
        resolver: literal_resolver(),
    }
}

/// Host names in these tests are IP literals; anything else does not resolve.
fn literal_resolver() -> Resolver {
    Arc::new(|host, port| match host.parse::<IpAddr>() {
        Ok(ip) => vec![SocketAddr::new(ip, port)],
        Err(_) => Vec::new(),
    })
}

async fn hello(client: &mut LinkClient<Channel>) -> Result<HelloReply, Status> {
    client
        .hello(HelloRequest {
            protocol: 1,
            version: "test".into(),
            name: "client".into(),
        })
        .await
        .map(Response::into_inner)
}

fn refused(result: Result<LinkClient<Channel>, LinkError>) -> Code {
    match result {
        Ok(_) => panic!("the connection was accepted"),
        Err(e) => e.code,
    }
}

/// Two machines that have paired: each stores the other. `server` is dialed at 127.0.0.1.
fn paired(server_name: &str, client_name: &str) -> (Machine, Machine) {
    let (server, client) = (machine(server_name), machine(client_name));
    store_peer(&server, client_name, &client, "127.0.0.1");
    store_peer(&client, server_name, &server, "127.0.0.1");
    (server, client)
}

// ---- the tests -------------------------------------------------------------------------------

#[tokio::test]
async fn a_paired_pair_talks_and_the_handler_sees_the_caller() {
    let (a, b) = paired("alpha", "beta");
    let running = serve(&a, open_options());
    let mut client = client::connect(
        &b.store,
        &b.identity,
        "alpha",
        &client_options(running.port),
    )
    .await
    .unwrap();
    let reply = hello(&mut client).await.unwrap();
    // The server's handler saw the caller as `a` stores it: the name `beta`, beta's pin.
    assert_eq!(reply.name, "beta");
    let callers = running.probe.callers.lock().unwrap().clone();
    assert_eq!(
        callers,
        vec![Caller {
            name: "beta".into(),
            pin: b.identity.pin.clone()
        }]
    );
    assert_eq!(running.probe.entered.load(Ordering::SeqCst), 1);
    running.stop().await;
}

#[tokio::test]
async fn a_client_whose_certificate_is_not_a_stored_pin_is_refused_and_the_handler_never_runs() {
    let (a, _b) = paired("alpha", "beta");
    let stranger = machine("stranger");
    // The stranger knows alpha (so it would dial it), but alpha has never heard of the stranger.
    store_peer(&stranger, "alpha", &a, "127.0.0.1");
    let running = serve(&a, open_options());
    let result = client::connect(
        &stranger.store,
        &stranger.identity,
        "alpha",
        &client_options(running.port),
    )
    .await;
    assert_eq!(refused(result), Code::Untrusted);
    assert_eq!(running.probe.entered.load(Ordering::SeqCst), 0);
    assert!(
        running
            .stats
            .client_certificates_checked
            .load(Ordering::SeqCst)
            >= 1,
        "the verifier was not even asked"
    );
    running.stop().await;
}

#[tokio::test]
async fn a_client_that_pins_one_machine_and_reaches_another_is_refused() {
    let (a, b) = paired("alpha", "beta");
    let other = machine("other");
    // The client believes "alpha" is `other` (pins other's certificate) but dials alpha's server.
    store_peer(&b, "alpha", &other, "127.0.0.1");
    let running = serve(&a, open_options());
    let result = client::connect(
        &b.store,
        &b.identity,
        "alpha",
        &client_options(running.port),
    )
    .await;
    assert_eq!(refused(result), Code::Untrusted);
    assert_eq!(running.probe.entered.load(Ordering::SeqCst), 0);
    running.stop().await;
}

#[tokio::test]
async fn peer_a_cannot_answer_as_peer_b() {
    let a = machine("alpha");
    let b = machine("bravo");
    let client = machine("client");
    store_peer(&a, "client", &client, "127.0.0.1");
    store_peer(&b, "client", &client, "127.0.0.1");
    // The client has paired with both, and dials each by name.
    store_peer(&client, "alpha", &a, "127.0.0.1");
    store_peer(&client, "bravo", &b, "127.0.0.1");
    let server_of_a = serve(&a, open_options());
    let options = client_options(server_of_a.port);
    // Control: alpha's server answers as alpha.
    let mut ok = client::connect(&client.store, &client.identity, "alpha", &options)
        .await
        .unwrap();
    assert_eq!(hello(&mut ok).await.unwrap().name, "client");
    // Dialing "bravo" and reaching alpha's server is refused: any stored pin is not enough.
    let result = client::connect(&client.store, &client.identity, "bravo", &options).await;
    assert_eq!(refused(result), Code::Untrusted);
    server_of_a.stop().await;
}

#[tokio::test]
async fn a_removed_peer_is_refused_on_its_next_connection_and_an_added_one_accepted() {
    let a = machine("alpha");
    let b = machine("beta");
    store_peer(&b, "alpha", &a, "127.0.0.1");
    let running = serve(&a, open_options());
    let options = client_options(running.port);

    // Not stored yet: refused. Added while the server runs: accepted, no restart.
    assert_eq!(
        refused(client::connect(&b.store, &b.identity, "alpha", &options).await),
        Code::Untrusted
    );
    store_peer(&a, "beta", &b, "127.0.0.1");
    let mut client = client::connect(&b.store, &b.identity, "alpha", &options)
        .await
        .unwrap();
    assert!(hello(&mut client).await.is_ok());

    // Removed: the next connection is refused (the one already open is the node's to end).
    a.store.remove("beta").unwrap();
    assert_eq!(
        refused(client::connect(&b.store, &b.identity, "alpha", &options).await),
        Code::Untrusted
    );
    // An unreadable file gives no pin either.
    std::fs::write(a.store.dir().join("beta.toml"), "garbage = [").unwrap();
    assert_eq!(
        refused(client::connect(&b.store, &b.identity, "alpha", &options).await),
        Code::Untrusted
    );
    // Stored again: accepted again.
    store_peer(&a, "beta", &b, "127.0.0.1");
    assert!(
        client::connect(&b.store, &b.identity, "alpha", &options)
            .await
            .is_ok()
    );
    running.stop().await;
}

#[tokio::test]
async fn every_refusal_of_the_table_round_trips_through_a_real_call() {
    let (a, b) = paired("alpha", "beta");
    let running = serve(&a, open_options());
    let mut client = client::connect(
        &b.store,
        &b.identity,
        "alpha",
        &client_options(running.port),
    )
    .await
    .unwrap();
    let mut asked = 0;
    for wanted in code::table() {
        let status = client
            .msg_send(Message {
                id: "1".into(),
                text: wanted.as_text(),
                reply_to: String::new(),
            })
            .await
            .unwrap_err();
        match wanted.grpc() {
            Some(grpc) => {
                asked += 1;
                assert_eq!(status.code(), grpc, "{wanted:?}");
                assert!(
                    status.metadata().get(TRAILER).is_some(),
                    "{wanted:?} has no motus-code trailer"
                );
                assert_eq!(Code::from_status(&status), wanted, "{wanted:?}");
                assert_eq!(status.message(), "asked for");
            }
            None => {
                // `untrusted`, `unreachable` and `dirty_tree` are never sent: asking the server to
                // send one is answered with INTERNAL and `failed`, not with the code.
                assert_eq!(status.code(), tonic::Code::Internal, "{wanted:?}");
                assert_eq!(Code::from_status(&status), Code::Unknown("failed".into()));
            }
        }
    }
    // Every code with a status was asked for, grant_missing once per grant.
    assert_eq!(asked, 12, "a row of the table was skipped");
    // A status with no trailer is the unknown, failed case.
    let bare = client
        .msg_send(Message {
            id: "2".into(),
            text: "raw-without-trailer".into(),
            reply_to: String::new(),
        })
        .await
        .unwrap_err();
    let code = Code::from_status(&bare);
    assert!(matches!(code, Code::Unknown(_)));
    assert!(code.to_string().starts_with("failed ("));
    // A code this version does not know crosses as itself, shown as failed.
    let unknown = Code::Unknown("brand_new".into());
    assert_eq!(unknown.to_string(), "failed (brand_new)");
    for g in [Grant::Message, Grant::Screen, Grant::Desktop, Grant::Full] {
        let status = client
            .msg_send(Message {
                id: "3".into(),
                text: Code::GrantMissing(g).as_text(),
                reply_to: String::new(),
            })
            .await
            .unwrap_err();
        assert_eq!(Code::from_status(&status), Code::GrantMissing(g));
    }
    running.stop().await;
}

#[tokio::test]
async fn the_address_filter_closes_the_socket_before_any_tls_byte_is_read() {
    let (a, b) = paired("alpha", "beta");
    let options = ServerOptions {
        // Loopback is refused, as it is in production.
        admit: Arc::new(link::pairing::lan_only),
        ..open_options()
    };
    let running = serve(&a, options);
    let result = client::connect(
        &b.store,
        &b.identity,
        "alpha",
        &client_options(running.port),
    )
    .await;
    // The server closes the socket without a word, so the client's handshake gets silence, not an
    // alert: `unreachable` (the peer does not answer us), not `untrusted`.
    assert_eq!(refused(result), Code::Unreachable);
    assert!(running.stats.refused_by_filter.load(Ordering::SeqCst) >= 1);
    assert_eq!(running.stats.handshakes_begun.load(Ordering::SeqCst), 0);
    assert_eq!(
        running
            .stats
            .client_certificates_checked
            .load(Ordering::SeqCst),
        0
    );
    assert_eq!(running.probe.entered.load(Ordering::SeqCst), 0);
    running.stop().await;
}

#[tokio::test]
async fn a_silent_client_does_not_stop_another_being_served_and_is_dropped_at_the_timeout() {
    let (a, b) = paired("alpha", "beta");
    let options = ServerOptions {
        handshake_timeout: Duration::from_millis(500),
        ..open_options()
    };
    let running = serve(&a, options);
    // A client that connects and says nothing.
    let mut silent = tokio::net::TcpStream::connect(("127.0.0.1", running.port))
        .await
        .unwrap();
    // While it is there, a real client is served at once.
    let mut client = client::connect(
        &b.store,
        &b.identity,
        "alpha",
        &client_options(running.port),
    )
    .await
    .unwrap();
    assert!(hello(&mut client).await.is_ok());
    // The real client was served while the silent one was still open and unjudged: the silent
    // connection had not yet reached its timeout, and held nobody up.
    let mut buf = [0u8; 16];
    assert!(
        tokio::time::timeout(Duration::from_millis(1), silent.read(&mut buf))
            .await
            .is_err(),
        "the silent connection was already closed when the real client was served"
    );
    // The silent one is closed by the server at its handshake timeout: its read ends.
    let ended = tokio::time::timeout(Duration::from_secs(5), silent.read(&mut buf))
        .await
        .expect("the silent connection was never dropped");
    assert!(matches!(ended, Ok(0) | Err(_)));
    assert!(running.stats.handshakes_failed.load(Ordering::SeqCst) >= 1);
    running.stop().await;
}

#[tokio::test]
async fn a_closed_port_is_unreachable() {
    let (_a, b) = paired("alpha", "beta");
    let port = {
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        l.local_addr().unwrap().port()
    };
    assert_eq!(
        refused(client::connect(&b.store, &b.identity, "alpha", &client_options(port)).await),
        Code::Unreachable
    );
}

#[tokio::test]
async fn the_host_is_tried_first_then_the_last_address_and_the_one_that_worked_is_remembered() {
    let (a, b) = paired("alpha", "beta");
    let running = serve(&a, open_options());
    let last_of = |m: &Machine| match m.store.read("alpha") {
        link::peers::Entry::Readable(p) => p.last_address,
        other => panic!("{other:?}"),
    };

    // The host does not resolve; the last address does.
    b.store
        .update("alpha", |p| {
            p.host = "gone.example".into();
            p.last_address = Some("127.0.0.1".into());
        })
        .unwrap();
    let options = client_options(running.port);
    let mut c = client::connect(&b.store, &b.identity, "alpha", &options)
        .await
        .unwrap();
    assert!(hello(&mut c).await.is_ok());
    assert_eq!(last_of(&b).as_deref(), Some("127.0.0.1"), "unchanged");

    // The host resolves to somewhere nothing listens, then the last address answers: the host's
    // address was tried first (the resolver is asked), and the address that worked is kept.
    let asked = Arc::new(AtomicUsize::new(0));
    let seen = asked.clone();
    let port = running.port;
    let resolver: Resolver = Arc::new(move |_host, _p| {
        seen.fetch_add(1, Ordering::SeqCst);
        // Nothing listens on this port of 127.0.0.2 (the server is on 127.0.0.1).
        vec![SocketAddr::new("127.0.0.2".parse().unwrap(), port)]
    });
    b.store
        .update("alpha", |p| {
            p.host = "moved.example".into();
            p.last_address = Some("127.0.0.1".into());
        })
        .unwrap();
    let options = Options {
        resolver,
        ..client_options(running.port)
    };
    let mut c = client::connect(&b.store, &b.identity, "alpha", &options)
        .await
        .unwrap();
    assert!(hello(&mut c).await.is_ok());
    assert_eq!(asked.load(Ordering::SeqCst), 1);

    // A stale last address is replaced by the one that worked (the host's).
    b.store
        .update("alpha", |p| {
            p.host = "127.0.0.1".into();
            p.last_address = Some("127.0.0.9".into());
        })
        .unwrap();
    let mut c = client::connect(
        &b.store,
        &b.identity,
        "alpha",
        &client_options(running.port),
    )
    .await
    .unwrap();
    assert!(hello(&mut c).await.is_ok());
    assert_eq!(last_of(&b).as_deref(), Some("127.0.0.1"));
    running.stop().await;
}

#[tokio::test]
async fn a_peer_that_is_suspended_or_unknown_is_refused_before_anything_is_dialed() {
    let (_a, b) = paired("alpha", "beta");
    let dialed = Arc::new(AtomicUsize::new(0));
    let seen = dialed.clone();
    let options = Options {
        resolver: Arc::new(move |_, _| {
            seen.fetch_add(1, Ordering::SeqCst);
            Vec::new()
        }),
        ..client_options(1)
    };
    assert_eq!(
        refused(client::connect(&b.store, &b.identity, "nobody", &options).await),
        Code::Untrusted
    );
    b.store.update("alpha", |p| p.suspended = true).unwrap();
    assert_eq!(
        refused(client::connect(&b.store, &b.identity, "alpha", &options).await),
        Code::PeerSuspended
    );
    assert_eq!(dialed.load(Ordering::SeqCst), 0, "something was dialed");
}

#[tokio::test]
async fn shutdown_stops_the_listener() {
    let (a, b) = paired("alpha", "beta");
    let running = serve(&a, open_options());
    let port = running.port;
    let mut client = client::connect(&b.store, &b.identity, "alpha", &client_options(port))
        .await
        .unwrap();
    assert!(hello(&mut client).await.is_ok());
    running.stop().await;
    assert_eq!(
        refused(client::connect(&b.store, &b.identity, "alpha", &client_options(port)).await),
        Code::Unreachable
    );
}

#[tokio::test]
async fn a_certificate_that_is_expired_and_has_the_wrong_name_is_still_accepted_by_its_pin() {
    use rcgen::{CertificateParams, DnType, KeyPair};
    // An identity whose certificate expired in 2001 and names another host, written the way the
    // package writes one: the certificate in the clear, the key sealed.
    let tmp = tempfile::tempdir().unwrap();
    let link_dir = tmp.path().join("link");
    std::fs::create_dir_all(&link_dir).unwrap();
    let key = KeyPair::generate().unwrap();
    let mut params = CertificateParams::default();
    params
        .distinguished_name
        .push(DnType::CommonName, "someone-else.example");
    params.not_before = time::OffsetDateTime::from_unix_timestamp(946_684_800).unwrap();
    params.not_after = time::OffsetDateTime::from_unix_timestamp(978_307_200).unwrap();
    let cert = params.self_signed(&key).unwrap();
    std::fs::write(link_dir.join(identity::CERTIFICATE_FILE), cert.der()).unwrap();
    let sealed = win32::dpapi::protect(&key.serialize_der(), identity::KEY_LABEL).unwrap();
    std::fs::write(link_dir.join(identity::KEY_FILE), sealed).unwrap();
    let old = Machine {
        store: Store::new(&link_dir),
        identity: identity::load_or_create(&link_dir, "old").unwrap(),
        link_dir,
        name: "old".into(),
        _tmp: tmp,
    };
    let info = old.identity.info().unwrap();
    assert!(
        info.not_after < time::OffsetDateTime::now_utc(),
        "not expired"
    );

    let fresh = machine("fresh");
    // The expired machine as the server, the fresh one as the client.
    store_peer(&old, "fresh", &fresh, "127.0.0.1");
    store_peer(&fresh, "old", &old, "127.0.0.1");
    let running = serve(&old, open_options());
    let mut client = client::connect(
        &fresh.store,
        &fresh.identity,
        "old",
        &client_options(running.port),
    )
    .await
    .unwrap();
    assert!(hello(&mut client).await.is_ok());
    running.stop().await;
    // And as the client: the fresh machine's server accepts the expired client certificate.
    let running = serve(&fresh, open_options());
    let mut client = client::connect(
        &old.store,
        &old.identity,
        "fresh",
        &client_options(running.port),
    )
    .await
    .unwrap();
    assert_eq!(hello(&mut client).await.unwrap().name, "old");
    running.stop().await;
}

#[test]
fn no_public_type_prints_a_key_or_a_certificate() {
    let m = machine("alpha");
    let shown = format!(
        "{:?} {:?} {:?} {:?}",
        Caller {
            name: "n".into(),
            pin: "p".into()
        },
        LinkError::new(Code::Untrusted, "x"),
        Stats::default(),
        m.identity,
    );
    let key_hex: String = m
        .identity
        .private_key_pkcs8()
        .iter()
        .take(16)
        .map(|b| format!("{b:02x}"))
        .collect();
    let cert_hex: String = m
        .identity
        .certificate_der
        .iter()
        .take(32)
        .map(|b| format!("{b:02x}"))
        .collect();
    assert!(!shown.contains(&key_hex) && !shown.contains(&cert_hex));
    assert!(!format!("{:?}", client_options(1).timeouts).contains(&key_hex));
}

#[tokio::test]
async fn the_host_is_dialed_before_the_last_address() {
    let (a, b) = paired("alpha", "beta");
    let first = serve(&a, open_options());
    // A second server for the same machine, on the stored last address, on the same port.
    let second = serve_on(&a, "127.0.0.2", first.port, open_options());
    b.store
        .update("alpha", |p| {
            p.host = "127.0.0.1".into();
            p.last_address = Some("127.0.0.2".into());
        })
        .unwrap();
    let mut client = client::connect(&b.store, &b.identity, "alpha", &client_options(first.port))
        .await
        .unwrap();
    assert!(hello(&mut client).await.is_ok());
    assert_eq!(
        first.probe.entered.load(Ordering::SeqCst),
        1,
        "the host was not first"
    );
    assert_eq!(second.probe.entered.load(Ordering::SeqCst), 0);
    first.stop().await;
    second.stop().await;
}

#[tokio::test]
async fn a_message_larger_than_tonics_default_goes_through_and_the_limit_is_32_mib() {
    assert_eq!(server::MAX_MESSAGE_BYTES, 32 * 1024 * 1024);
    let (a, b) = paired("alpha", "beta");
    let running = serve(&a, open_options());
    let mut client = client::connect(
        &b.store,
        &b.identity,
        "alpha",
        &client_options(running.port),
    )
    .await
    .unwrap();
    // 6 MiB: over tonic's own 4 MiB default, well inside the limit.
    let text = format!("size:{}", "x".repeat(6 * 1024 * 1024));
    let ack = client
        .msg_send(Message {
            id: "1".into(),
            text: text.clone(),
            reply_to: String::new(),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(ack.id, text.len().to_string());
    running.stop().await;
}

// ---- review fixes (r2) -----------------------------------------------------------------------

/// Waits until `done` holds, for at most five seconds.
async fn until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..500 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for: {what}");
}

#[tokio::test]
async fn handshakes_in_progress_are_capped_and_an_over_the_cap_socket_is_closed_at_once() {
    let (a, b) = paired("alpha", "beta");
    let options = ServerOptions {
        handshake_timeout: Duration::from_millis(1500),
        max_handshakes: 2,
        ..open_options()
    };
    let running = serve(&a, options);
    // Two clients that connect and say nothing hold the two permits.
    let mut silent = Vec::new();
    for _ in 0..2 {
        silent.push(
            tokio::net::TcpStream::connect(("127.0.0.1", running.port))
                .await
                .unwrap(),
        );
    }
    until("two handshakes begun", || {
        running.stats.handshakes_begun.load(Ordering::SeqCst) == 2
    })
    .await;

    // A third socket is closed promptly: far sooner than the handshake timeout, not queued.
    let mut third = tokio::net::TcpStream::connect(("127.0.0.1", running.port))
        .await
        .unwrap();
    let mut buf = [0u8; 8];
    let ended = tokio::time::timeout(Duration::from_millis(700), third.read(&mut buf))
        .await
        .expect("the third socket was held, not closed");
    assert!(matches!(ended, Ok(0) | Err(_)));
    assert_eq!(running.stats.refused_by_cap.load(Ordering::SeqCst), 1);
    assert_eq!(
        running.stats.handshakes_begun.load(Ordering::SeqCst),
        2,
        "the refused socket began a handshake"
    );

    // Once the silent ones time out, their permits are back and a real client is served.
    until("the silent handshakes timed out", || {
        running.stats.handshakes_failed.load(Ordering::SeqCst) == 2
    })
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut client = client::connect(
        &b.store,
        &b.identity,
        "alpha",
        &client_options(running.port),
    )
    .await
    .unwrap();
    assert!(hello(&mut client).await.is_ok());

    // An established connection holds no permit: with it open, two more silent handshakes fit.
    let more = [
        tokio::net::TcpStream::connect(("127.0.0.1", running.port))
            .await
            .unwrap(),
        tokio::net::TcpStream::connect(("127.0.0.1", running.port))
            .await
            .unwrap(),
    ];
    until("two more handshakes begun", || {
        running.stats.handshakes_begun.load(Ordering::SeqCst) == 5
    })
    .await;
    assert_eq!(running.stats.refused_by_cap.load(Ordering::SeqCst), 1);
    assert!(hello(&mut client).await.is_ok());
    drop((silent, more));
    running.stop().await;
}

/// A resolver that blocks until its sender is dropped.
fn blocked_resolver() -> (std::sync::mpsc::Sender<()>, Resolver) {
    let (release, wait) = std::sync::mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    let resolver: Resolver = Arc::new(move |_, _| {
        let _ = wait.lock().unwrap().recv();
        Vec::new()
    });
    (release, resolver)
}

#[tokio::test]
async fn a_resolver_that_never_returns_is_unreachable_after_the_timeout_and_the_last_address_is_tried()
 {
    let (a, b) = paired("alpha", "beta");
    let running = serve(&a, open_options());
    let (release, resolver) = blocked_resolver();
    let options = Options {
        resolver,
        timeouts: Timeouts {
            connect: Duration::from_millis(500),
            handshake: Duration::from_secs(3),
        },
        ..client_options(running.port)
    };

    // No last address: nothing to try after the timeout.
    b.store
        .update("alpha", |p| p.host = "blocked.example".into())
        .unwrap();
    let started = std::time::Instant::now();
    let result = tokio::time::timeout(
        Duration::from_secs(10),
        client::connect(&b.store, &b.identity, "alpha", &options),
    )
    .await
    .expect("connect waited for the resolver");
    assert_eq!(refused(result), Code::Unreachable);
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "the resolver was waited for: {:?}",
        started.elapsed()
    );

    // With a last address, that one is tried after the timeout and answers.
    b.store
        .update("alpha", |p| p.last_address = Some("127.0.0.1".into()))
        .unwrap();
    let started = std::time::Instant::now();
    let mut client = client::connect(&b.store, &b.identity, "alpha", &options)
        .await
        .unwrap();
    assert!(hello(&mut client).await.is_ok());
    assert!(started.elapsed() < Duration::from_secs(3));

    // Release the blocked threads so that they end.
    drop(release);
    running.stop().await;
}

fn trailered(grpc: tonic::Code, text: &str) -> Status {
    let mut status = Status::new(grpc, "x");
    status.metadata_mut().insert(
        TRAILER,
        tonic::metadata::MetadataValue::try_from(text).unwrap(),
    );
    status
}

/// A hostile or broken peer: it sets the `motus-code` trailer by hand, as the real service never
/// does, on statuses the table does not give those codes.
#[derive(Clone)]
struct Hostile;

#[tonic::async_trait]
impl Link for Hostile {
    async fn hello(&self, _: Request<HelloRequest>) -> Result<Response<HelloReply>, Status> {
        Err(trailered(tonic::Code::PermissionDenied, "untrusted"))
    }

    async fn msg_send(&self, request: Request<Message>) -> Result<Response<Ack>, Status> {
        let text = request.into_inner().text;
        let long = "z".repeat(5000);
        Err(match text.as_str() {
            "unreachable" => trailered(tonic::Code::PermissionDenied, "unreachable"),
            "dirty_tree" => trailered(tonic::Code::FailedPrecondition, "dirty_tree"),
            "wrong-status" => trailered(tonic::Code::PermissionDenied, "busy"),
            "long" => trailered(tonic::Code::Aborted, &long),
            _ => trailered(tonic::Code::Aborted, "a-code-from-the-future"),
        })
    }

    async fn tool_call(
        &self,
        _: Request<ToolCallRequest>,
    ) -> Result<Response<ToolCallReply>, Status> {
        Err(Status::unimplemented("x"))
    }

    async fn task_submit(&self, _: Request<TaskRequest>) -> Result<Response<TaskState>, Status> {
        Err(Status::unimplemented("x"))
    }

    async fn task_status(&self, _: Request<TaskRef>) -> Result<Response<TaskState>, Status> {
        Err(Status::unimplemented("x"))
    }

    async fn task_cancel(&self, _: Request<TaskRef>) -> Result<Response<TaskState>, Status> {
        Err(Status::unimplemented("x"))
    }

    async fn build_push(
        &self,
        _: Request<Streaming<BundleChunk>>,
    ) -> Result<Response<BundleRef>, Status> {
        Err(Status::unimplemented("x"))
    }

    type BuildRunStream = Events;

    async fn build_run(
        &self,
        _: Request<BuildRequest>,
    ) -> Result<Response<Self::BuildRunStream>, Status> {
        Err(Status::unimplemented("x"))
    }

    async fn build_cancel(&self, _: Request<TaskRef>) -> Result<Response<Ack>, Status> {
        Err(Status::unimplemented("x"))
    }
}

#[tokio::test]
async fn a_trailer_from_a_peer_is_not_trusted_through_a_real_call() {
    let (a, b) = paired("alpha", "beta");
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let (stop, stopped) = oneshot::channel::<()>();
    let (store, identity) = (a.store.clone(), a.reload());
    let task = tokio::spawn(async move {
        let _ = server::serve(
            listener,
            Hostile,
            &store,
            &identity,
            open_options(),
            async {
                let _ = stopped.await;
            },
        )
        .await;
    });
    let mut client = client::connect(&b.store, &b.identity, "alpha", &client_options(port))
        .await
        .unwrap();
    let call = |text: &'static str| Message {
        id: "1".into(),
        text: text.into(),
        reply_to: String::new(),
    };

    // (a) a code of the client side, sent by the peer, is not that code.
    let status = hello(&mut client).await.unwrap_err();
    assert_eq!(
        Code::from_status(&status),
        Code::Unknown("untrusted".into()),
        "a peer made this machine's `untrusted` out of a trailer"
    );
    for (text, expected) in [
        ("unreachable", "unreachable"),
        ("dirty_tree", "dirty_tree"),
        // (b) a known code on a status the table does not give it.
        ("wrong-status", "busy"),
    ] {
        let status = client.msg_send(call(text)).await.unwrap_err();
        let code = Code::from_status(&status);
        assert_eq!(code, Code::Unknown(expected.into()), "{text}");
        assert_eq!(code.shown(), format!("failed ({expected})"));
        assert_eq!(LinkError::from(status).code, code);
    }
    // (c) a long raw text is bounded.
    let status = client.msg_send(call("long")).await.unwrap_err();
    let Code::Unknown(raw) = Code::from_status(&status) else {
        panic!("a long text is a code");
    };
    assert_eq!(raw.len(), code::RAW_LIMIT);
    // A code this version does not know is shown as failed, with its raw text.
    let status = client.msg_send(call("future")).await.unwrap_err();
    assert_eq!(
        Code::from_status(&status).shown(),
        "failed (a-code-from-the-future)"
    );

    let _ = stop.send(());
    let _ = tokio::time::timeout(Duration::from_secs(5), task).await;
}

/// A server that completes the TLS handshake with this machine's certificate and then does what
/// `after` says, without ever speaking HTTP/2. Returns its port.
async fn tls_then(
    server: &Machine,
    after: impl FnOnce(tokio_rustls::server::TlsStream<tokio::net::TcpStream>) + Send + 'static,
) -> u16 {
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(
                server.identity.certificate_der.clone(),
            )],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
                server.identity.private_key_pkcs8().to_vec(),
            )),
        )
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        if let Ok((tcp, _)) = listener.accept().await
            && let Ok(tls) = acceptor.accept(tcp).await
        {
            after(tls);
        }
    });
    port
}

#[tokio::test]
async fn a_close_after_our_completed_handshake_is_untrusted_and_silence_stays_unreachable() {
    let (a, b) = paired("alpha", "beta");
    // The server handshake completes (its pin is right) and then it closes without a word: the
    // only thing that can be is its refusal of this machine's certificate.
    let port = tls_then(&a, drop).await;
    let mut options = client_options(port);
    options.timeouts.handshake = Duration::from_secs(2);
    assert_eq!(
        refused(client::connect(&b.store, &b.identity, "alpha", &options).await),
        Code::Untrusted
    );

    // Silence after the handshake is not a refusal: unreachable, after the timeout. (The stream
    // is held open until the test ends.)
    let (keep, kept) = oneshot::channel::<()>();
    let port = tls_then(&a, move |tls| {
        tokio::spawn(async move {
            let _tls = tls;
            let _ = kept.await;
        });
    })
    .await;
    let mut options = client_options(port);
    options.timeouts.handshake = Duration::from_millis(500);
    assert_eq!(
        refused(client::connect(&b.store, &b.identity, "alpha", &options).await),
        Code::Unreachable
    );
    let _ = keep.send(());
}

#[tokio::test]
async fn a_message_over_the_limit_is_refused_and_one_under_it_goes_through() {
    let (a, b) = paired("alpha", "beta");
    let running = serve(&a, open_options());
    let mut client = client::connect(
        &b.store,
        &b.identity,
        "alpha",
        &client_options(running.port),
    )
    .await
    .unwrap();
    // 33 MiB of text: over the 32 MiB limit. The refusal is a status, not a hang.
    let over = format!("size:{}", "x".repeat(33 * 1024 * 1024));
    let status = client
        .msg_send(Message {
            id: "1".into(),
            text: over,
            reply_to: String::new(),
        })
        .await
        .expect_err("a message over the limit was accepted");
    // Which layer says no decides the code (the encoder gives OUT_OF_RANGE, the receiving end
    // RESOURCE_EXHAUSTED or a reset stream); that it is a refusal is what counts.
    assert_ne!(status.code(), tonic::Code::Ok, "{status:?}");
    assert_eq!(
        running.probe.entered.load(Ordering::SeqCst),
        0,
        "the handler ran on an oversized message"
    );
    // Just under the limit goes through on the same connection.
    let under = format!("size:{}", "x".repeat(32 * 1024 * 1024 - 1024));
    let ack = client
        .msg_send(Message {
            id: "2".into(),
            text: under.clone(),
            reply_to: String::new(),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(ack.id, under.len().to_string());
    running.stop().await;
}
