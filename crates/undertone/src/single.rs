//! Allows only one running copy. Starting a second one shows the first one's window.

use std::io;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use undertone_core::instance::InstanceLock;

/// Held by the running copy.
pub struct Primary {
    _lock: InstanceLock,
    listener: TcpListener,
}

/// Claims the lock. If another copy is running, asks it to show its window and returns `None`.
pub fn claim(folder: &Path, name: &str) -> io::Result<Option<Primary>> {
    let port_file = port_file(folder, name);
    let Some(lock) = InstanceLock::acquire(folder, name)? else {
        ping(&port_file);
        return Ok(None);
    };
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    std::fs::write(&port_file, listener.local_addr()?.port().to_string())?;
    Ok(Some(Primary {
        _lock: lock,
        listener,
    }))
}

impl Primary {
    /// Calls `show` from a background thread each time another copy starts. Connections carry no
    /// data, so another program could only bring the window forward.
    pub fn on_second_start(&self, show: impl Fn() + Send + 'static) -> io::Result<()> {
        let listener = self.listener.try_clone()?;
        std::thread::Builder::new()
            .name("single-instance".into())
            .spawn(move || {
                for connection in listener.incoming() {
                    if connection.is_ok() {
                        show();
                    }
                }
            })?;
        Ok(())
    }
}

fn port_file(folder: &Path, name: &str) -> PathBuf {
    folder.join(format!("{name}.port"))
}

fn ping(port_file: &Path) {
    let port = std::fs::read_to_string(port_file)
        .ok()
        .and_then(|text| text.trim().parse::<u16>().ok());
    let reached = port.is_some_and(|port| {
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        TcpStream::connect_timeout(&address, Duration::from_secs(1)).is_ok()
    });
    if !reached {
        tracing::warn!("Undertone is already running, but its window couldn't be reached");
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    #[test]
    fn a_second_start_reaches_the_first() {
        let folder = std::env::temp_dir().join(format!("undertone-single-{}", std::process::id()));
        let first = claim(&folder, "test.lock").expect("claims").expect("first");
        let (sender, shown) = mpsc::channel();
        first
            .on_second_start(move || {
                let _ = sender.send(());
            })
            .expect("listens");

        assert!(claim(&folder, "test.lock").expect("claims").is_none());

        shown.recv_timeout(Duration::from_secs(5)).expect("shown");
        drop(first);
        // This can fail because the listener thread is still running. That doesn't affect the
        // test.
        let _ = std::fs::remove_dir_all(folder);
    }
}
