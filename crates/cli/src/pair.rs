//! `motus pair listen` and `motus pair dial`: the console side of pairing. The protocol, the
//! checks and what is stored are `link::pairing`'s; this file says what the person is shown and
//! reads their answers.
//!
//! The two commands call `listen_session` and `dial_session`, which take the socket, the
//! admission filter and the input and output as arguments, so the whole command path can be run
//! in a test over loopback with in-memory input. The program itself only ever passes the
//! production filter (private and link-local sources) and the real console.

use std::io::{self, BufRead, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, ToSocketAddrs};
use std::path::Path;

use link::grants::{ALL, Grant};
use link::identity;
use link::pairing::{
    self, CONNECT_TIMEOUT, ListenEnd, ListenParams, Local, Outcome, PAIRING_PORT, PairError,
    PeerView, Policy, Prompt, Timeouts, grant_menu,
};
use link::peers::{Store, valid_host, valid_name};

use crate::commands::PairAction;

pub fn run(action: PairAction) -> motus::Outcome {
    let link_dir = motus::data_dir()?.join("link");
    let stdin = io::stdin();
    let mut input = stdin.lock();
    let mut output = io::stdout();
    match action {
        PairAction::Listen(args) => {
            let name = chosen_name(args.name.as_deref())?;
            let port = args.port.unwrap_or(PAIRING_PORT);
            let addr = SocketAddr::from(([0, 0, 0, 0], port));
            let socket = TcpListener::bind(addr)
                .map_err(|e| format!("cannot listen on port {port}: {e}"))?;
            listen_session(
                socket,
                &ListenParams::production(),
                &name,
                args.replace,
                &link_dir,
                &mut input,
                &mut output,
            )
        }
        PairAction::Dial(args) => {
            let name = chosen_name(args.name.as_deref())?;
            let Ok((host, port)) = parse_target(&args.target) else {
                eprintln!(
                    "motus: '{}' is not host or host:port (a port is 1 to 65535)",
                    args.target
                );
                return Ok(2);
            };
            dial_session(
                &host,
                port,
                &name,
                args.replace,
                &link_dir,
                &mut input,
                &mut output,
            )
        }
    }
}

/// The machine's name for pairing: the one given, else the Windows host name lower-cased and
/// reduced to the peer-name alphabet. An error says what to do when nothing valid remains.
fn chosen_name(given: Option<&str>) -> Result<String, String> {
    match given {
        Some(name) if valid_name(name) => Ok(name.to_string()),
        Some(name) => Err(format!(
            "'{name}' is not a valid name: use 1 to 32 of a-z, 0-9 and -, and not a device name like con or nul"
        )),
        None => default_name(&std::env::var("COMPUTERNAME").unwrap_or_default()).ok_or_else(|| {
            "this machine's host name gives no valid peer name; pass one with --name (1 to 32 of a-z, 0-9 and -)"
                .to_string()
        }),
    }
}

/// A host name lower-cased, every character outside `[a-z0-9-]` made a `-`, leading and trailing
/// `-` dropped, cut to 32 characters. `None` when the result is not a valid peer name.
pub fn default_name(host: &str) -> Option<String> {
    let reduced: String = host
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() {
                c
            } else {
                '-'
            }
        })
        .collect();
    let name: String = reduced.trim_matches('-').chars().take(32).collect();
    let name = name.trim_end_matches('-').to_string();
    valid_name(&name).then_some(name)
}

/// `host`, `host:port`, `[v6]`, `[v6]:port`, or a bare IPv6 address (more than one colon, no
/// brackets) with the default port.
pub fn parse_target(text: &str) -> Result<(String, u16), ()> {
    let port = |p: &str| p.parse::<u16>().ok().filter(|p| *p != 0).ok_or(());
    if let Some(rest) = text.strip_prefix('[') {
        let (host, after) = rest.split_once(']').ok_or(())?;
        let port = match after {
            "" => PAIRING_PORT,
            _ => port(after.strip_prefix(':').ok_or(())?)?,
        };
        return valid_target_host(host).map(|h| (h, port));
    }
    match text.matches(':').count() {
        0 => valid_target_host(text).map(|h| (h, PAIRING_PORT)),
        1 => {
            let (host, p) = text.split_once(':').ok_or(())?;
            valid_target_host(host).map(|h| (h, port(p).unwrap_or(0)))?;
            Ok((host.to_string(), port(p)?))
        }
        _ => valid_target_host(text).map(|h| (h, PAIRING_PORT)),
    }
}

fn valid_target_host(host: &str) -> Result<String, ()> {
    valid_host(host).then(|| host.to_string()).ok_or(())
}

/// The name this machine gives to dial it by afterwards: the Windows host name when it is a
/// usable host, else the pairing name.
fn own_host(name: &str) -> String {
    let host = std::env::var("COMPUTERNAME").unwrap_or_default();
    if valid_host(&host) {
        host.to_ascii_lowercase()
    } else {
        name.to_string()
    }
}

fn load_identity(link_dir: &Path, name: &str) -> Result<identity::Identity, String> {
    identity::load_or_create(link_dir, name).map_err(|e| format!("{e:#}"))
}

/// What a finished pairing prints, and the exit code: 0 when a peer was stored, 1 otherwise.
fn report(outcome: &Outcome, output: &mut dyn Write) -> io::Result<u8> {
    match outcome {
        Outcome::Paired(peer) => {
            let grants: Vec<&str> = peer.grants.iter().map(|g| g.as_str()).collect();
            writeln!(
                output,
                "Paired with '{}'. It may: {}.",
                peer.name,
                if grants.is_empty() {
                    "nothing yet".to_string()
                } else {
                    grants.join(", ")
                }
            )?;
            Ok(0)
        }
        Outcome::DeclinedByMe => {
            writeln!(output, "You declined. Nothing was stored.")?;
            Ok(1)
        }
        Outcome::DeclinedByPeer => {
            writeln!(output, "The other machine declined. Nothing was stored.")?;
            Ok(1)
        }
    }
}

fn failed(error: &PairError, output: &mut dyn Write) -> io::Result<u8> {
    writeln!(output, "Pairing failed ({}): {error}", error.code())?;
    writeln!(output, "Nothing was stored.")?;
    Ok(1)
}

/// Prints who this machine is and waits for one pairing. The identity is made here on first use.
pub fn listen_session(
    socket: TcpListener,
    params: &ListenParams,
    name: &str,
    replace: bool,
    link_dir: &Path,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> motus::Outcome {
    let identity = load_identity(link_dir, name)?;
    let host = own_host(name);
    let port = socket.local_addr()?.port();
    writeln!(output, "This machine is '{name}' (host name {host}).")?;
    let addresses = (host.as_str(), port)
        .to_socket_addrs()
        .map(|a| a.map(|a| a.ip().to_string()).collect::<Vec<_>>())
        .unwrap_or_default();
    writeln!(
        output,
        "Dial it with: motus pair dial {}{}",
        if port == PAIRING_PORT {
            host.clone()
        } else {
            format!("{host}:{port}")
        },
        if addresses.is_empty() {
            String::new()
        } else {
            format!("   (addresses: {})", addresses.join(", "))
        }
    )?;
    writeln!(
        output,
        "Listening on port {port} for {} minutes, for one pairing. Only machines on the local network are answered.",
        params.deadline.as_secs().div_ceil(60)
    )?;
    output.flush()?;

    let store = Store::new(link_dir);
    let local = Local {
        identity: &identity,
        name,
        host: &host,
    };
    let policy = Policy {
        store: &store,
        replace,
        timeouts: Timeouts::default(),
    };
    let mut prompt = Console { input, output };
    let mut notices = Vec::new();
    let end = pairing::listen_on(
        socket,
        params,
        &local,
        &policy,
        &mut prompt,
        &mut |from: Option<IpAddr>, why: &PairError| {
            notices.push(format!(
                "Ignored a connection{}: {why}",
                from.map(|f| format!(" from {f}")).unwrap_or_default()
            ));
        },
    );
    for notice in &notices {
        writeln!(output, "{notice}")?;
    }
    Ok(match end {
        Ok(ListenEnd::Done(outcome)) => report(&outcome, output)?,
        Ok(ListenEnd::Expired) => {
            writeln!(
                output,
                "No pairing was completed in time. The port is closed. Nothing was stored."
            )?;
            1
        }
        Err(error) => failed(&error, output)?,
    })
}

/// Connects to `host:port` and pairs. The identity is made on first use.
pub fn dial_session(
    host: &str,
    port: u16,
    name: &str,
    replace: bool,
    link_dir: &Path,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> motus::Outcome {
    let identity = load_identity(link_dir, name)?;
    let own = own_host(name);
    writeln!(
        output,
        "This machine is '{name}'. Connecting to {host}:{port} ..."
    )?;
    output.flush()?;
    let store = Store::new(link_dir);
    let local = Local {
        identity: &identity,
        name,
        host: &own,
    };
    let policy = Policy {
        store: &store,
        replace,
        timeouts: Timeouts::default(),
    };
    let mut prompt = Console { input, output };
    let result = pairing::dial(host, port, CONNECT_TIMEOUT, &local, &policy, &mut prompt);
    Ok(match result {
        Ok(outcome) => report(&outcome, output)?,
        Err(error) => failed(&error, output)?,
    })
}

/// The person at the console: asks on `output`, reads `input`.
pub struct Console<'a> {
    pub input: &'a mut dyn BufRead,
    pub output: &'a mut dyn Write,
}

impl Console<'_> {
    fn line(&mut self) -> io::Result<String> {
        let mut line = String::new();
        if self.input.read_line(&mut line)? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the input ended before an answer",
            ));
        }
        Ok(line)
    }
}

/// The code as three groups of three: `123 456 789`.
fn grouped(code: &str) -> String {
    code.as_bytes()
        .chunks(3)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

impl Prompt for Console<'_> {
    fn confirm_code(&mut self, code: &str, peer: &PeerView<'_>) -> io::Result<bool> {
        writeln!(self.output)?;
        writeln!(
            self.output,
            "The other machine says it is '{}' (host {}{}).",
            peer.name,
            peer.host,
            peer.address
                .map(|a| format!(", connected from {a}"))
                .unwrap_or_default()
        )?;
        writeln!(self.output, "Its certificate pin: {}", peer.pin)?;
        writeln!(self.output)?;
        writeln!(self.output, "    Code: {}", grouped(code))?;
        writeln!(self.output)?;
        write!(
            self.output,
            "Is the code the same on the other machine? Type yes to go on; anything else declines: "
        )?;
        self.output.flush()?;
        // Exactly `yes`: not `y`, not `YES`, not `yes please`.
        Ok(self.line()?.trim_end_matches(['\r', '\n']) == "yes")
    }

    fn choose_grants(&mut self, peer: &PeerView<'_>) -> io::Result<Vec<Grant>> {
        writeln!(self.output)?;
        writeln!(
            self.output,
            "What may '{}' do on this machine? Each grant, as it will mean:",
            peer.name
        )?;
        for (grant, sentence) in grant_menu() {
            writeln!(self.output, "  {:<8} {sentence}", grant.as_str())?;
        }
        for _ in 0..3 {
            write!(
                self.output,
                "Grants to give, separated by spaces ({}); empty for none: ",
                ALL.map(|g| g.as_str()).join(" ")
            )?;
            self.output.flush()?;
            let answer = self.line()?;
            let parsed: Result<Vec<Grant>, _> =
                answer.split_whitespace().map(str::parse::<Grant>).collect();
            match parsed {
                Ok(grants) => return Ok(grants),
                Err(e) => writeln!(self.output, "{e}. Try again.")?,
            }
        }
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "no valid grants were given",
        ))
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::net::{Ipv4Addr, TcpListener};
    use std::time::Duration;

    fn view<'a>() -> PeerView<'a> {
        PeerView {
            name: "bob",
            host: "bob.local",
            pin: "abcd",
            address: Some(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 5))),
        }
    }

    #[test]
    fn the_prompt_shows_the_code_and_the_peer_and_wants_exactly_yes() {
        for (answer, expected) in [
            ("yes\n", true),
            ("yes\r\n", true),
            ("y\n", false),
            ("Yes\n", false),
            ("YES\n", false),
            ("yes please\n", false),
            (" yes\n", false),
            ("yes \n", false),
            ("no\n", false),
            ("\n", false),
        ] {
            let mut input = Cursor::new(answer.as_bytes().to_vec());
            let mut output = Vec::new();
            let mut console = Console {
                input: &mut input,
                output: &mut output,
            };
            assert_eq!(
                console.confirm_code("123456789", &view()).unwrap(),
                expected,
                "{answer:?}"
            );
            let shown = String::from_utf8(output).unwrap();
            for part in ["123 456 789", "bob", "bob.local", "abcd", "192.168.1.5"] {
                assert!(shown.contains(part), "{part} not shown:\n{shown}");
            }
        }
        // No answer at all (the input ended) is an error, never a yes.
        let mut input = Cursor::new(Vec::new());
        let mut output = Vec::new();
        let mut console = Console {
            input: &mut input,
            output: &mut output,
        };
        assert!(console.confirm_code("1", &view()).is_err());
    }

    /// G3: the text the person reads for each grant is the design's sentence, word for word.
    #[test]
    fn the_grant_prompt_shows_each_grants_sentence_word_for_word() {
        let mut input = Cursor::new(b"message desktop\n".to_vec());
        let mut output = Vec::new();
        let mut console = Console {
            input: &mut input,
            output: &mut output,
        };
        let grants = console.choose_grants(&view()).unwrap();
        assert_eq!(grants, vec![Grant::Message, Grant::Desktop]);
        let shown = String::from_utf8(output).unwrap();
        for grant in ALL {
            assert!(
                shown.contains(grant.sentence()),
                "{grant}'s sentence is not shown as it is:\n{shown}"
            );
        }
    }

    #[test]
    fn grants_are_parsed_and_a_bad_word_is_asked_again() {
        let mut input = Cursor::new(b"\nfull\n".to_vec());
        let mut output = Vec::new();
        let mut console = Console {
            input: &mut input,
            output: &mut output,
        };
        assert!(
            console.choose_grants(&view()).unwrap().is_empty(),
            "empty is none"
        );

        let mut input = Cursor::new(b"admin\nscreen  message\n".to_vec());
        let mut output = Vec::new();
        let mut console = Console {
            input: &mut input,
            output: &mut output,
        };
        assert_eq!(
            console.choose_grants(&view()).unwrap(),
            vec![Grant::Screen, Grant::Message]
        );
        assert!(
            String::from_utf8(output)
                .unwrap()
                .contains("unknown grant 'admin'")
        );

        let mut input = Cursor::new(b"a\nb\nc\nmessage\n".to_vec());
        let mut output = Vec::new();
        let mut console = Console {
            input: &mut input,
            output: &mut output,
        };
        assert!(
            console.choose_grants(&view()).is_err(),
            "three bad answers give up"
        );
    }

    #[test]
    fn the_default_name_is_the_host_name_reduced_to_the_alphabet() {
        for (host, name) in [
            ("DESKTOP-ABC123", Some("desktop-abc123")),
            ("My_PC.local", Some("my-pc-local")),
            ("--x--", Some("x")),
            ("a b", Some("a-b")),
            ("CON", None),
            ("", None),
            ("___", None),
            ("é", None),
        ] {
            assert_eq!(default_name(host).as_deref(), name, "{host:?}");
        }
        let long = default_name(&"a".repeat(40)).unwrap();
        assert_eq!(long.len(), 32);
        let cut = default_name(&format!("{}-b", "a".repeat(31))).unwrap();
        assert_eq!(
            cut,
            "a".repeat(31),
            "a trailing hyphen after the cut is dropped"
        );
        assert!(chosen_name(Some("Bad Name")).is_err());
        assert!(chosen_name(Some("con")).is_err());
        assert_eq!(chosen_name(Some("desk")).unwrap(), "desk");
    }

    #[test]
    fn dial_targets_are_host_or_host_and_port() {
        let d = PAIRING_PORT;
        for (text, parsed) in [
            ("bob", Some(("bob", d))),
            ("bob.local", Some(("bob.local", d))),
            ("bob:5000", Some(("bob", 5000))),
            ("192.168.1.5", Some(("192.168.1.5", d))),
            ("192.168.1.5:47332", Some(("192.168.1.5", 47332))),
            ("[::1]", Some(("::1", d))),
            ("[::1]:5000", Some(("::1", 5000))),
            ("fe80::1", Some(("fe80::1", d))),
            ("bob:0", None),
            ("bob:65536", None),
            ("bob:x", None),
            ("bob:", None),
            ("", None),
            (":5000", None),
            ("[::1", None),
            ("[::1]5000", None),
            ("a b", None),
            ("a/b", None),
            ("user@bob", None),
        ] {
            assert_eq!(
                parse_target(text).ok(),
                parsed.map(|(h, p)| (h.to_string(), p)),
                "{text:?}"
            );
        }
    }

    #[test]
    fn the_commands_pair_two_consoles_over_loopback_and_store_what_was_typed() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let socket = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = socket.local_addr().unwrap().port();
        let params = ListenParams {
            deadline: Duration::from_secs(20),
            // The test's own filter; the program passes `ListenParams::production()`.
            admit: Box::new(|_| true),
        };
        let (link_a, link_b) = (a.path().join("link"), b.path().join("link"));
        let (mut listener_out, mut dialer_out) = (Vec::new(), Vec::new());
        let (code_l, code_d) = std::thread::scope(|scope| {
            let l = scope.spawn(|| {
                let mut input = Cursor::new(b"yes\nmessage screen\n".to_vec());
                listen_session(
                    socket,
                    &params,
                    "bob",
                    false,
                    &link_b,
                    &mut input,
                    &mut listener_out,
                )
                .unwrap()
            });
            let mut input = Cursor::new(b"yes\ndesktop\n".to_vec());
            let d = dial_session(
                "127.0.0.1",
                port,
                "alice",
                false,
                &link_a,
                &mut input,
                &mut dialer_out,
            )
            .unwrap();
            (l.join().unwrap(), d)
        });
        let (l_text, d_text) = (
            String::from_utf8(listener_out).unwrap(),
            String::from_utf8(dialer_out).unwrap(),
        );
        assert_eq!((code_l, code_d), (0, 0), "{l_text}\n{d_text}");
        // The same code on both screens.
        let code = |text: &str| {
            text.lines()
                .find(|l| l.contains("Code:"))
                .unwrap()
                .trim()
                .to_string()
        };
        assert_eq!(code(&l_text), code(&d_text));
        assert!(
            l_text.contains("Paired with 'alice'. It may: message, screen."),
            "{l_text}"
        );
        assert!(
            d_text.contains("Paired with 'bob'. It may: desktop."),
            "{d_text}"
        );
        assert_eq!(
            Store::new(&link_b).grants_of("alice"),
            vec![Grant::Message, Grant::Screen]
        );
        assert_eq!(Store::new(&link_a).grants_of("bob"), vec![Grant::Desktop]);
        // The listener told the person how to be dialed.
        assert!(l_text.contains("motus pair dial"), "{l_text}");
        // The identities were made by the commands, in the link folders.
        assert!(link_a.join("identity.cert").is_file() && link_b.join("identity.key").is_file());
    }

    #[test]
    fn a_person_who_types_anything_but_yes_ends_it_with_exit_1_and_nothing_stored() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let socket = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = socket.local_addr().unwrap().port();
        let params = ListenParams {
            deadline: Duration::from_secs(20),
            admit: Box::new(|_| true),
        };
        let (link_a, link_b) = (a.path().join("link"), b.path().join("link"));
        let (mut lo, mut dout) = (Vec::new(), Vec::new());
        let (cl, cd) = std::thread::scope(|scope| {
            let l = scope.spawn(|| {
                let mut input = Cursor::new(b"y\n".to_vec());
                listen_session(socket, &params, "bob", false, &link_b, &mut input, &mut lo).unwrap()
            });
            let mut input = Cursor::new(b"yes\nfull\n".to_vec());
            let d = dial_session(
                "127.0.0.1",
                port,
                "alice",
                false,
                &link_a,
                &mut input,
                &mut dout,
            )
            .unwrap();
            (l.join().unwrap(), d)
        });
        assert_eq!((cl, cd), (1, 1));
        assert!(
            String::from_utf8(lo)
                .unwrap()
                .contains("You declined. Nothing was stored.")
        );
        assert!(
            String::from_utf8(dout)
                .unwrap()
                .contains("The other machine declined.")
        );
        assert!(Store::new(&link_a).list().is_empty() && Store::new(&link_b).list().is_empty());
    }

    #[test]
    fn dialing_nowhere_says_unreachable_and_exits_1() {
        let tmp = tempfile::tempdir().unwrap();
        // A port freed here can be handed at once to another test's listener on 127.0.0.1, which
        // would answer this dial (BUG-176). The pair tests only listen on 127.0.0.1, so 127.0.0.2,
        // another loopback address, answers nobody on that port.
        let port = {
            let s = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            s.local_addr().unwrap().port()
        };
        let mut out = Vec::new();
        let code = dial_session(
            "127.0.0.2",
            port,
            "alice",
            false,
            &tmp.path().join("link"),
            &mut Cursor::new(Vec::new()),
            &mut out,
        )
        .unwrap();
        assert_eq!(code, 1);
        assert!(String::from_utf8(out).unwrap().contains("(unreachable)"));
    }

    #[test]
    fn listening_that_is_not_answered_expires_with_exit_1() {
        let tmp = tempfile::tempdir().unwrap();
        let socket = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let params = ListenParams {
            deadline: Duration::from_millis(200),
            admit: Box::new(|_| true),
        };
        let mut out = Vec::new();
        let code = listen_session(
            socket,
            &params,
            "bob",
            false,
            &tmp.path().join("link"),
            &mut Cursor::new(Vec::new()),
            &mut out,
        )
        .unwrap();
        assert_eq!(code, 1);
        assert!(
            String::from_utf8(out)
                .unwrap()
                .contains("The port is closed")
        );
    }
}
