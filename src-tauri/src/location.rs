//! Where a path really leads.

use std::ffi::OsStr;
use std::io;
use std::net::{IpAddr, ToSocketAddrs};
use std::path::{Component, Path, Prefix};

/// Whether a folder lies on the scanned drive, through any link or substituted
/// drive. A share of this computer counts: it may lead to any of its drives.
pub fn is_on_drive(folder: &Path, scanned: Option<char>) -> io::Result<bool> {
    let Some(scanned) = scanned else { return Ok(false) };
    Ok(match prefix_of(&folder.canonicalize()?) {
        Some(Prefix::VerbatimDisk(letter) | Prefix::Disk(letter)) => {
            char::from(letter).eq_ignore_ascii_case(&scanned)
        }
        Some(Prefix::VerbatimUNC(server, _) | Prefix::UNC(server, _)) => {
            is_this_computer(&server.to_string_lossy())
        }
        _ => false,
    })
}

/// Whether opening `path` stays on the drives of this computer. Anything unusual
/// does not: Windows has several spellings that lead to the network.
pub fn is_local(path: &Path) -> bool {
    matches!(prefix_of(path), Some(Prefix::VerbatimDisk(_) | Prefix::Disk(_)))
}

pub fn is_same_share(one: &Path, other: &Path) -> bool {
    let (Some(one), Some(other)) = (share_of(one), share_of(other)) else { return false };
    one.0.eq_ignore_ascii_case(other.0) && one.1.eq_ignore_ascii_case(other.1)
}

fn share_of(path: &Path) -> Option<(&OsStr, &OsStr)> {
    match prefix_of(path)? {
        Prefix::VerbatimUNC(server, share) | Prefix::UNC(server, share) => Some((server, share)),
        _ => None,
    }
}

fn prefix_of(path: &Path) -> Option<Prefix<'_>> {
    match path.components().next()? {
        Component::Prefix(prefix) => Some(prefix.kind()),
        _ => None,
    }
}

fn is_this_computer(server: &str) -> bool {
    let server = server.to_ascii_lowercase();
    let own_name = std::env::var("COMPUTERNAME").unwrap_or_default();
    // Colons are not allowed in a path: Windows writes `::1` as `--1.ipv6-literal.net`.
    let address = server.strip_suffix(".ipv6-literal.net").map_or_else(
        || server.clone(),
        |literal| literal.split('s').next().unwrap_or_default().replace('-', ":"),
    );
    if let Ok(address) = address.parse::<IpAddr>() {
        let mut own_addresses = (own_name.as_str(), 0).to_socket_addrs().into_iter().flatten();
        return address.to_canonical().is_loopback()
            || own_addresses.any(|own| own.ip() == address);
    }
    let name = server.split('.').next().unwrap_or_default();
    name == "localhost" || name.eq_ignore_ascii_case(&own_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_on_drive_resolves_relative_folders() -> io::Result<()> {
        let current = std::env::current_dir()?;
        let letter = current.to_string_lossy().chars().next();
        assert!(is_on_drive(Path::new("."), letter)?);
        assert!(!is_on_drive(Path::new("."), Some('?'))?);
        assert!(!is_on_drive(Path::new("."), None)?);
        Ok(())
    }

    #[test]
    fn is_on_drive_fails_on_a_missing_folder() {
        assert!(is_on_drive(Path::new("missing-folder"), Some('C')).is_err());
    }

    #[test]
    fn every_name_of_this_computer_is_known() -> Result<(), Box<dyn std::error::Error>> {
        let own = std::env::var("COMPUTERNAME")?;
        let address = (own.as_str(), 0).to_socket_addrs()?.find(std::net::SocketAddr::is_ipv4);
        let address = address.ok_or("no address")?.ip().to_string();
        let names = [
            "localhost",
            "LOCALHOST",
            "localhost.",
            "127.0.0.1",
            "127.1.2.3",
            "::1",
            "--1.ipv6-literal.net",
            "0-0-0-0-0-0-0-1.IPv6-Literal.net",
            "--1s4.ipv6-literal.net",
            &own,
            &own.to_lowercase(),
            &format!("{own}.home.arpa"),
            &address,
        ];
        for name in names {
            assert!(is_this_computer(name), "{name}");
        }
        for name in ["nas", "nas.localhost.example", "192.0.2.1", "2001-db8--1.ipv6-literal.net"] {
            assert!(!is_this_computer(name), "{name}");
        }
        Ok(())
    }

    #[test]
    fn only_paths_with_a_drive_letter_are_local() {
        for path in [r"C:\disk.img", r"\\?\C:\disk.img", "c:/disk.img"] {
            assert!(is_local(Path::new(path)), "{path}");
        }
        let elsewhere = [
            r"\\server\share\disk.img",
            "//server/share/disk.img",
            r"\\?\UNC\server\share\disk.img",
            "//?/UNC/server/share/disk.img",
            r"\\.\UNC\server\share\disk.img",
            r"\??\UNC\server\share\disk.img",
            r"\\?\GLOBALROOT\Device\Mup\server\share\disk.img",
            "disk.img",
        ];
        for path in elsewhere {
            assert!(!is_local(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn shares_match_whatever_their_spelling() {
        let share = Path::new(r"\\NAS\Photos\scan.recovery");
        let is_same = |other| is_same_share(share, Path::new(other));
        assert!(is_same(r"\\nas\photos\old\disk.img"));
        assert!(is_same(r"\\?\UNC\nas\photos\disk.img"));
        assert!(!is_same(r"\\nas\other\disk.img"));
        assert!(!is_same(r"\\evil\photos\disk.img"));
        assert!(!is_same(r"C:\photos\disk.img"));
    }
}
