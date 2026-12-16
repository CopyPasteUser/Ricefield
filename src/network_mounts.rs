//! Whether the server behind a network mount answers.
//!
//! `stat` on an unreachable CIFS or NFS mount blocks for minutes, and touching
//! an automount point starts the mount attempt. The check therefore only opens
//! a TCP connection to the server named in mountinfo or `/etc/fstab`.

use std::{
    collections::HashSet,
    fs,
    net::{TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    time::Duration,
};

const CONNECT_TIMEOUT: Duration = Duration::from_millis(1200);

/// One network mount and the address its server listens on.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Server {
    mount: PathBuf,
    host: String,
    port: u16,
}

fn server(mount: &str, source: &str, kind: &str) -> Option<Server> {
    let (host, port) = match kind {
        "cifs" | "smb3" => {
            let host = source.strip_prefix("//")?.split(['/', '\\']).next()?;
            (host, 445)
        }
        "nfs" | "nfs4" => {
            let host = source.rsplit_once(":/")?.0;
            (host.trim_start_matches('[').trim_end_matches(']'), 2049)
        }
        _ => return None,
    };
    (!host.is_empty() && mount.starts_with('/')).then(|| Server {
        mount: PathBuf::from(unescape(mount)),
        host: host.to_owned(),
        port,
    })
}

/// fstab and mountinfo write blanks in a path as octal escapes.
fn unescape(path: &str) -> String {
    path.replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\134", "\\")
}

fn parse_fstab(contents: &str) -> Vec<Server> {
    contents
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let (source, mount, kind) = (fields.next()?, fields.next()?, fields.next()?);
            server(mount, source, kind)
        })
        .collect()
}

fn parse_mountinfo(contents: &str) -> Vec<Server> {
    contents
        .lines()
        .filter_map(|line| {
            let (mount, source) = line.split_once(" - ")?;
            let mount = mount.split(' ').nth(4)?;
            let mut fields = source.split(' ');
            let (kind, source) = (fields.next()?, fields.next()?);
            server(mount, source, kind)
        })
        .collect()
}

fn answers(server: &Server) -> bool {
    (server.host.as_str(), server.port)
        .to_socket_addrs()
        .is_ok_and(|addresses| {
            addresses
                .take(2)
                .any(|address| TcpStream::connect_timeout(&address, CONNECT_TIMEOUT).is_ok())
        })
}

/// The given mounts whose server does not answer. Blocks for a few seconds at
/// most; call it from a worker thread.
pub fn unreachable(mounts: &[PathBuf]) -> HashSet<PathBuf> {
    let mut servers =
        parse_mountinfo(&fs::read_to_string("/proc/self/mountinfo").unwrap_or_default());
    servers.extend(parse_fstab(
        &fs::read_to_string("/etc/fstab").unwrap_or_default(),
    ));
    servers.retain(|server| mounts.contains(&server.mount));
    servers.dedup();
    servers
        .into_iter()
        .filter(|server| !answers(server))
        .map(|server| server.mount)
        .collect()
}

/// Whether `path` lies on one of `mounts`.
pub fn covers(mounts: &HashSet<PathBuf>, path: &Path) -> bool {
    mounts.iter().any(|mount| path.starts_with(mount))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_come_from_fstab_and_mountinfo() {
        let fstab = "# //old/share /mnt/old cifs x 0 0\n\
                     //192.0.2.7/media /mnt/my\\040media cifs credentials=/x 0 0\n\
                     nas.example:/export /srv/nas nfs4 defaults 0 0\n\
                     UUID=1 / ext4 defaults 0 1\n";
        let found = parse_fstab(fstab);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].mount, Path::new("/mnt/my media"));
        assert_eq!((found[0].host.as_str(), found[0].port), ("192.0.2.7", 445));
        assert_eq!(
            (found[1].host.as_str(), found[1].port),
            ("nas.example", 2049)
        );

        let mountinfo = "45 31 0:36 / /mnt/a rw shared:21 - autofs systemd-1 rw\n\
                         46 45 0:40 / /mnt/a rw - cifs //192.0.2.7/media rw\n";
        assert_eq!(parse_mountinfo(mountinfo).len(), 1);
    }

    #[test]
    fn a_closed_port_counts_as_unreachable() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut server = Server {
            mount: "/mnt/a".into(),
            host: "127.0.0.1".into(),
            port: listener.local_addr().unwrap().port(),
        };
        assert!(answers(&server));
        drop(listener);
        assert!(!answers(&server));
        server.host = String::new();
        assert!(!answers(&server));
    }

    #[test]
    fn a_folder_below_the_mount_is_covered() {
        let mounts = HashSet::from([PathBuf::from("/mnt/a")]);
        assert!(covers(&mounts, Path::new("/mnt/a/films")));
        assert!(!covers(&mounts, Path::new("/mnt/ab")));
    }
}
