//! One running copy. The app lives on in the tray with its window closed, so starting it
//! again would put a second overlay and a second set of shortcuts next to the first. A
//! second start asks the running copy to show its window instead, and ends. Started with
//! `--run <action>` it asks for one of the shortcuts' actions instead, which is how a
//! compositor's own key binding reaches the app on Wayland, where the app cannot take
//! keys system-wide.
//!
//! The running copy listens on a loopback port it wrote next to the config file. A port
//! is the one thing all three platforms have without another dependency, and a greeting
//! in both directions tells a copy of this app from whatever else got the port of one
//! that is gone.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use crate::hotkeys::Action;

const KNOCK: &str = "wormholesystems-desktop show\n";
/// Followed by the action's name and a newline.
const RUN: &str = "wormholesystems-desktop run ";
const ANSWER: &str = "wormholesystems-desktop here\n";
/// Longer than any greeting, an action's name included.
const LONGEST: u64 = 96;

/// How long a start waits for the copy named in the port file. One that is alive answers
/// at once; this only bounds a port something else took over.
const PATIENCE: Duration = Duration::from_millis(500);

/// What a later start asks of the running copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ask {
    /// Its window.
    Show,
    /// What one of its shortcuts does.
    Run(Action),
}

impl Ask {
    fn knock(self) -> String {
        match self {
            Ask::Show => KNOCK.to_string(),
            Ask::Run(action) => format!("{RUN}{}\n", action.name()),
        }
    }

    fn heard(line: &str) -> Option<Ask> {
        if line == KNOCK {
            return Some(Ask::Show);
        }
        let name = line.strip_prefix(RUN)?.strip_suffix('\n')?;
        Action::named(name).map(Ask::Run)
    }
}

/// The running copy's side: what later starts ask of it.
#[derive(Debug)]
pub(crate) struct Instance {
    asks: Receiver<Ask>,
}

impl Instance {
    /// What other starts asked for since the last call.
    pub(crate) fn asked(&self) -> Vec<Ask> {
        self.asks.try_iter().collect()
    }
}

/// Ask the running copy to do what a shortcut does. False when there is none to hear it,
/// or it is a version from before it could be asked.
pub(crate) fn run(action: Action) -> bool {
    port_file()
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|port| port.trim().parse::<u16>().ok())
        .is_some_and(|port| knock(port, Ask::Run(action)))
}

fn port_file() -> Option<PathBuf> {
    crate::config::path().map(|config| config.with_file_name("desktop.port"))
}

/// Become the running copy, or `None` when there is one already; it has been asked to
/// show its window by then. Where the port cannot be set up, the app starts all the same
/// and later starts will not find it.
pub(crate) fn claim() -> Option<Instance> {
    match port_file() {
        Some(file) => claim_at(&file),
        None => Some(unreachable_instance()),
    }
}

/// Let the next start become the running copy while this one is still on its way out, as
/// when it restarts into an update.
pub(crate) fn release() {
    if let Some(file) = port_file() {
        let _ = std::fs::remove_file(file);
    }
}

fn claim_at(file: &Path) -> Option<Instance> {
    let running = std::fs::read_to_string(file)
        .ok()
        .and_then(|port| port.trim().parse::<u16>().ok());
    if running.is_some_and(|port| knock(port, Ask::Show)) {
        return None;
    }
    Some(listen(file).unwrap_or_else(|e| {
        crate::log(format_args!("a second start will not find this one: {e}"));
        unreachable_instance()
    }))
}

fn listen(file: &Path) -> std::io::Result<Instance> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(file, port.to_string())?;
    let (asked, asks) = mpsc::channel();
    std::thread::Builder::new()
        .name("instance".into())
        .spawn(move || serve(&listener, &asked))?;
    Ok(Instance { asks })
}

/// An instance nothing can reach.
fn unreachable_instance() -> Instance {
    Instance {
        asks: mpsc::channel().1,
    }
}

/// Ask something of the copy on `port`. False when nothing answers there as this app.
fn knock(port: u16, ask: Ask) -> bool {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let Ok(mut stream) = TcpStream::connect_timeout(&address, PATIENCE) else {
        return false;
    };
    if patient(&stream).is_err() || stream.write_all(ask.knock().as_bytes()).is_err() {
        return false;
    }
    line(&stream).is_some_and(|answer| answer == ANSWER)
}

fn serve(listener: &TcpListener, asked: &Sender<Ask>) {
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        if patient(&stream).is_err() {
            continue;
        }
        let Some(ask) = line(&stream).as_deref().and_then(Ask::heard) else {
            continue;
        };
        // Noted before it is answered: the answer is what tells the other start it was
        // heard, and by then the request has to be there to find.
        if asked.send(ask).is_err() {
            return;
        }
        let _ = stream.write_all(ANSWER.as_bytes());
    }
}

fn patient(stream: &TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))
}

/// One line from the other side, which may be anything at all: no longer than a greeting.
fn line(stream: &TcpStream) -> Option<String> {
    let mut line = String::new();
    BufReader::new(stream.take(LONGEST))
        .read_line(&mut line)
        .ok()?;
    Some(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_start_asks_the_first_for_its_window() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("wormholesystems").join("desktop.port");

        let first = claim_at(&file).expect("nothing is running yet");
        assert_eq!(first.asked(), []);

        assert!(claim_at(&file).is_none(), "the first copy is running");
        assert_eq!(first.asked(), [Ask::Show]);
        assert_eq!(first.asked(), [], "asked once, shown once");
    }

    #[test]
    fn a_start_can_ask_for_a_shortcut_instead() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("desktop.port");
        let first = claim_at(&file).expect("nothing is running yet");
        let port = std::fs::read_to_string(&file).unwrap().parse().unwrap();

        assert!(knock(port, Ask::Run(Action::Destination)));
        assert_eq!(first.asked(), [Ask::Run(Action::Destination)]);
    }

    #[test]
    fn every_action_survives_the_trip() {
        for action in Action::ALL {
            assert_eq!(
                Ask::heard(&Ask::Run(action).knock()),
                Some(Ask::Run(action))
            );
        }
        assert_eq!(Ask::heard("wormholesystems-desktop run nonsense\n"), None);
    }

    #[test]
    fn a_port_left_by_a_copy_that_is_gone_does_not_block_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("desktop.port");
        let gone = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        std::fs::write(&file, gone.local_addr().unwrap().port().to_string()).unwrap();
        drop(gone);

        assert!(claim_at(&file).is_some());
    }

    #[test]
    fn something_else_on_the_port_is_not_taken_for_the_app() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("desktop.port");
        let other = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        std::fs::write(&file, other.local_addr().unwrap().port().to_string()).unwrap();
        let answering = std::thread::spawn(move || {
            let (mut stream, _) = other.accept().unwrap();
            let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n");
        });

        assert!(claim_at(&file).is_some());
        answering.join().unwrap();
    }
}
