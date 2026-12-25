//! Connects the Node child process to the window loop.
//!
//! The host listens on a loopback port and passes the port and a one-time token to Node
//! in its environment. Node connects, sends the token as its first line, then sends one
//! command per line. Events go back on the same connection.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::process::{Child, Command, ExitStatus};
use std::sync::{mpsc, Arc, OnceLock};
use std::thread;
use std::time::Duration;

use tao::event_loop::EventLoop;

use crate::protocol::{parse_command, serialize_event, HostCommand, HostEvent};
use crate::window;

pub const PORT_ENV: &str = "LEPTON_HOST_PORT";
pub const TOKEN_ENV: &str = "LEPTON_HOST_TOKEN";

/// Longer than any valid token line, so a stranger cannot make the host buffer much.
const MAX_TOKEN_LINE: u64 = 128;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

/// Starts Node, serves its window commands, and returns its exit status.
///
/// The window loop runs on the calling thread until Node sends `quit`, disconnects or
/// exits. `on_spawn` receives the child as soon as it has started.
pub fn run(
    event_loop: &mut EventLoop<HostCommand>,
    command: &mut Command,
    on_spawn: impl FnOnce(&Child),
) -> Result<ExitStatus, String> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .map_err(|e| format!("Could not open the host port:\n{e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("Could not read the host port:\n{e}"))?
        .port();
    let token = new_token()?;

    let mut child = command
        .env(PORT_ENV, port.to_string())
        .env(TOKEN_ENV, &token)
        .spawn()
        .map_err(|e| {
            format!(
                "Failed to start {}:\n{e}",
                command.get_program().to_string_lossy()
            )
        })?;
    on_spawn(&child);

    // Covers a Node process that exits without ever connecting.
    let (status_tx, status_rx) = mpsc::channel();
    let exit_proxy = event_loop.create_proxy();
    thread::spawn(move || {
        let _ = status_tx.send(child.wait());
        let _ = exit_proxy.send_event(HostCommand::Quit);
    });

    let writer: Arc<OnceLock<TcpStream>> = Arc::default();
    let reader_writer = Arc::clone(&writer);
    let proxy = event_loop.create_proxy();
    thread::spawn(move || {
        match accept_node(&listener, &token, HANDSHAKE_TIMEOUT) {
            Ok((stream, reader)) => {
                let _ = reader_writer.set(stream);
                forward_commands(reader, |command| proxy.send_event(command).is_ok());
            }
            Err(e) => eprintln!("lepton-host: could not accept Node: {e}"),
        }
        let _ = proxy.send_event(HostCommand::Quit);
    });

    window::run(event_loop, |event| {
        if let Some(stream) = writer.get() {
            match write_event(stream, &event) {
                // Node has already exited, for example on restart, so nobody is listening.
                Err(e) if e.kind() != io::ErrorKind::ConnectionReset => {
                    eprintln!("lepton-host: could not send an event: {e}");
                }
                _ => {}
            }
        }
    });

    status_rx
        .recv()
        .map_err(|_| "Lost track of the Node process.".to_string())?
        .map_err(|e| format!("Failed to wait for node:\n{e}"))
}

fn new_token() -> Result<String, String> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|e| format!("Could not create a token:\n{e}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Waits for a connection that presents the token. Other connections are dropped.
///
/// Returns the stream for writing and a reader that keeps any commands already received.
fn accept_node(
    listener: &TcpListener,
    token: &str,
    timeout: Duration,
) -> io::Result<(TcpStream, BufReader<TcpStream>)> {
    loop {
        let (stream, _) = listener.accept()?;
        stream.set_read_timeout(Some(timeout))?;
        let mut reader = BufReader::new(stream.try_clone()?);

        let mut line = String::new();
        let read = (&mut reader).take(MAX_TOKEN_LINE).read_line(&mut line);
        if read.is_ok() && line.trim_end() == token {
            // On Windows the cloned handle keeps its own timeout, so clear the one that reads.
            reader.get_ref().set_read_timeout(None)?;
            return Ok((stream, reader));
        }
    }
}

/// Reads commands until the connection closes or `send` returns `false`.
fn forward_commands(reader: impl BufRead, mut send: impl FnMut(HostCommand) -> bool) {
    for line in reader.lines() {
        let Ok(line) = line else { return };
        match parse_command(&line) {
            Ok(command) => {
                if !send(command) {
                    return;
                }
            }
            Err(e) => eprintln!("lepton-host: ignored an invalid command: {e}"),
        }
    }
}

fn write_event(mut stream: &TcpStream, event: &HostEvent) -> io::Result<()> {
    let line = serialize_event(event)?;
    stream.write_all(line.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_a_different_token_each_time() {
        let first = new_token().unwrap();
        assert_eq!(first.len(), 48);
        assert_ne!(first, new_token().unwrap());
    }

    #[test]
    fn accepts_only_the_connection_with_the_token() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();

        let client = thread::spawn(move || {
            let mut stranger = TcpStream::connect(address).unwrap();
            stranger.write_all(b"wrong\n{\"type\":\"quit\"}\n").unwrap();

            let mut node = TcpStream::connect(address).unwrap();
            node.write_all(b"secret\nnot json\n{\"type\":\"show\",\"id\":1}\n")
                .unwrap();
        });

        let (_stream, reader) = accept_node(&listener, "secret", HANDSHAKE_TIMEOUT).unwrap();
        client.join().unwrap();

        let mut commands = Vec::new();
        forward_commands(reader, |command| {
            commands.push(command);
            true
        });

        assert_eq!(commands, [HostCommand::Show { id: 1 }]);
    }

    #[test]
    fn keeps_reading_when_node_is_quiet_longer_than_the_handshake_timeout() {
        let timeout = Duration::from_millis(200);
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();

        let client = thread::spawn(move || {
            let mut node = TcpStream::connect(address).unwrap();
            node.write_all(b"secret\n").unwrap();
            thread::sleep(timeout * 4);
            node.write_all(b"{\"type\":\"show\",\"id\":1}\n").unwrap();
        });

        let (_stream, reader) = accept_node(&listener, "secret", timeout).unwrap();
        let mut commands = Vec::new();
        forward_commands(reader, |command| {
            commands.push(command);
            true
        });
        client.join().unwrap();

        assert_eq!(commands, [HostCommand::Show { id: 1 }]);
    }

    /// Needs Node on PATH, a desktop session and WebView2, so it only runs when asked for.
    #[cfg(windows)]
    #[test]
    #[ignore = "starts Node and opens a real window"]
    fn serves_a_real_node_process() {
        use tao::{event_loop::EventLoopBuilder, platform::windows::EventLoopBuilderExtWindows};

        // Exits 0 only after it has seen `created` and then `closed`.
        const SCRIPT: &str = r#"
            const net = require('node:net');
            const readline = require('node:readline');
            const { LEPTON_HOST_PORT: port, LEPTON_HOST_TOKEN: token } = process.env;
            const socket = net.connect(Number(port), '127.0.0.1');
            const send = (message) => socket.write(`${JSON.stringify(message)}\n`);
            const seen = [];
            setTimeout(() => process.exit(2), 20000);
            socket.write(`${token}\n`);
            send({
                type: 'create', id: 1, url: 'about:blank', title: 'bridge test', initScript: null,
                options: { visible: false, decorations: true, center: false },
            });
            readline.createInterface({ input: socket }).on('line', (line) => {
                const { type } = JSON.parse(line);
                seen.push(type);
                if (type === 'created') send({ type: 'close', id: 1 });
                if (type === 'closed') process.exit(seen.join() === 'created,closed' ? 0 : 1);
            });
        "#;

        let mut event_loop = EventLoopBuilder::<HostCommand>::with_user_event()
            .with_any_thread(true)
            .build();
        let mut command = Command::new("node");
        command.args(["-e", SCRIPT]);

        let status = run(&mut event_loop, &mut command, |_| {}).unwrap();

        assert_eq!(status.code(), Some(0));
    }
}
