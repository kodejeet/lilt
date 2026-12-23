//! Shared by the shortcut dispatcher and resident so both use the same bus.
use std::{
    env, fs,
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::PathBuf,
};

/// Wayland tokens are opaque, single-use values. Never forward the launcher's
/// own activation token to a child. Reject unusable or excessive input.
pub fn valid_activation_token(token: &str) -> bool {
    !token.is_empty() && token.len() <= 4096 && !token.chars().any(char::is_control)
}

pub fn bus_path() -> Option<PathBuf> {
    match env::var("DBUS_SESSION_BUS_ADDRESS") {
        Ok(address) => explicit_path(&address),
        Err(env::VarError::NotUnicode(_)) => None,
        Err(env::VarError::NotPresent) => {
            let dir = env::var_os("XDG_RUNTIME_DIR")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .or_else(|| {
                    let uid = fs::metadata("/proc/self").ok()?.uid();
                    Some(PathBuf::from(format!("/run/user/{uid}")))
                })?;
            let path = dir.join("bus");
            fs::metadata(&path)
                .ok()?
                .file_type()
                .is_socket()
                .then_some(path)
        }
    }
}

// An explicit private bus must never silently redirect to the login bus.
fn explicit_path(address: &str) -> Option<PathBuf> {
    address
        .split(';')
        .filter_map(|s| s.strip_prefix("unix:"))
        .flat_map(|s| s.split(','))
        .filter_map(|s| s.strip_prefix("path="))
        .filter_map(percent_decode)
        .map(PathBuf::from)
        .find(|path| path.is_absolute())
}

fn percent_decode(value: &str) -> Option<String> {
    let mut decoded = Vec::with_capacity(value.len());
    let mut bytes = value.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let hex = |value: u8| -> Option<u8> {
                Some(match value {
                    b'0'..=b'9' => value - b'0',
                    b'a'..=b'f' => value - b'a' + 10,
                    b'A'..=b'F' => value - b'A' + 10,
                    _ => return None,
                })
            };
            decoded.push(hex(bytes.next()?)? << 4 | hex(bytes.next()?)?);
        } else {
            decoded.push(byte);
        }
    }
    String::from_utf8(decoded).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_bus_path_and_malformed_addresses() {
        assert_eq!(
            explicit_path("unix:abstract=foo;unix:path=/tmp/a%20b,guid=z"),
            Some("/tmp/a b".into())
        );
        for address in [
            "",
            "unix:path=",
            "unix:path=relative",
            "unix:path=/bad%ZQ",
            "not-a-bus-address",
        ] {
            assert_eq!(explicit_path(address), None);
        }
    }
}
