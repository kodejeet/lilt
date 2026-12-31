//! Lightweight command dispatch. If a resident Lilt is already running, ask
//! it to present over the session bus without loading the UI toolkit. Otherwise
//! replace this process with the full UI binary.
use std::{
    env, fs,
    io::{self, Read, Write},
    os::unix::{fs::MetadataExt, net::UnixStream, process::CommandExt},
    path::PathBuf,
    process::{Command, ExitCode},
    time::Duration,
};

use lilt::catalog::APP_ID;
const ABSENT_ERRORS: [&str; 2] = [
    "org.freedesktop.DBus.Error.ServiceUnknown",
    "org.freedesktop.DBus.Error.NameHasNoOwner",
];

const USAGE: &str = "Usage: lilt [--resident | --version | --update | --uninstall [--purge]]";

fn usage() {
    println!(
        "{USAGE}
  --resident   Start hidden and keep the application index in memory
  --version    Print the version and exit
  --update     Install the latest published standalone release
  --from-source  With --update, build locally with Cargo
  --uninstall  Remove Lilt offline and keep settings, theme and history
  --purge      With --uninstall, also remove user data and the rollback backup
  --dry-run    Preview an update or removal

For custom installations, pass the original --prefix, --bin-dir, --data-dir,
--config-dir or --systemd-dir with its directory after --update or --uninstall."
    );
}

fn ui_binary() -> io::Result<PathBuf> {
    let current = env::current_exe()?;
    let sibling = current.with_file_name("lilt-ui");
    if sibling.is_file() {
        Ok(sibling)
    } else {
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("missing UI binary at {}", sibling.display()),
        ))
    }
}

fn exec_ui(args: &[std::ffi::OsString]) -> ! {
    let binary = match ui_binary() {
        Ok(path) => path,
        Err(error) => {
            eprintln!("Lilt: {error}");
            std::process::exit(1);
        }
    };
    let mut command = Command::new(&binary);
    command.args(args);
    let error = command.exec();
    eprintln!("Lilt: could not run {}: {error}", binary.display());
    std::process::exit(1);
}

fn application_id() -> String {
    #[cfg(feature = "probe")]
    {
        format!(
            "{APP_ID}.Probe.p{}",
            env::var("LILT_PROBE_GROUP")
                .ok()
                .and_then(|value| value.parse::<u32>().ok())
                .unwrap_or(0)
        )
    }
    #[cfg(not(feature = "probe"))]
    {
        APP_ID.to_owned()
    }
}

fn read_auth_line(stream: &mut UnixStream) -> io::Result<Vec<u8>> {
    let mut line = Vec::with_capacity(48);
    let mut buffer = [0u8; 64];
    loop {
        let count = stream.read(&mut buffer)?;
        if count == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "bus closed during authentication",
            ));
        }
        if let Some(end) = buffer[..count].iter().position(|&byte| byte == b'\n') {
            line.extend_from_slice(&buffer[..end]);
            return Ok(line);
        }
        line.extend_from_slice(&buffer[..count]);
        if line.len() > 256 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "authentication line too long",
            ));
        }
    }
}

fn authenticate(stream: &mut UnixStream) -> io::Result<()> {
    let uid = fs::metadata("/proc/self")?.uid().to_string();
    let mut request = b"\0AUTH EXTERNAL ".to_vec();
    for byte in uid.bytes() {
        request.extend_from_slice(format!("{byte:02x}").as_bytes());
    }
    request.extend_from_slice(b"\r\n");
    stream.write_all(&request)?;
    let mut reply = read_auth_line(stream)?;
    if reply.starts_with(b"DATA") {
        stream.write_all(b"DATA\r\n")?;
        reply = read_auth_line(stream)?;
    }
    if !reply.starts_with(b"OK") {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            String::from_utf8_lossy(&reply).into_owned(),
        ));
    }
    stream.write_all(b"BEGIN\r\n")?;
    Ok(())
}

fn align_to(buffer: &mut Vec<u8>, boundary: usize) {
    while !buffer.len().is_multiple_of(boundary) {
        buffer.push(0);
    }
}

fn push_u32(buffer: &mut Vec<u8>, value: u32) {
    buffer.extend_from_slice(&value.to_le_bytes());
}

fn push_string(buffer: &mut Vec<u8>, value: &str) {
    align_to(buffer, 4);
    push_u32(buffer, value.len() as u32);
    buffer.extend_from_slice(value.as_bytes());
    buffer.push(0);
}

fn push_signature(buffer: &mut Vec<u8>, value: &str) {
    buffer.push(value.len() as u8);
    buffer.extend_from_slice(value.as_bytes());
    buffer.push(0);
}

fn push_field(buffer: &mut Vec<u8>, code: u8, signature: &str, value: &str) {
    align_to(buffer, 8);
    buffer.push(code);
    push_signature(buffer, signature);
    if signature == "g" {
        push_signature(buffer, value);
    } else {
        push_string(buffer, value);
    }
}

fn message(
    serial: u32,
    fields: &[(u8, &str, &str)],
    signature: Option<&str>,
    body: &[u8],
) -> Vec<u8> {
    let mut message = Vec::with_capacity(192);
    message.extend_from_slice(&[b'l', 1, 0, 1]);
    push_u32(&mut message, body.len() as u32);
    push_u32(&mut message, serial);
    let fields_length_at = message.len();
    push_u32(&mut message, 0);
    let fields_start = message.len();
    for &(code, field_signature, value) in fields {
        push_field(&mut message, code, field_signature, value);
    }
    if let Some(signature) = signature {
        push_field(&mut message, 8, "g", signature);
    }
    let fields_length = (message.len() - fields_start) as u32;
    message[fields_length_at..fields_length_at + 4].copy_from_slice(&fields_length.to_le_bytes());
    align_to(&mut message, 8);
    message.extend_from_slice(body);
    message
}

fn hello_message() -> Vec<u8> {
    message(
        1,
        &[
            (1, "o", "/org/freedesktop/DBus"),
            (2, "s", "org.freedesktop.DBus"),
            (6, "s", "org.freedesktop.DBus"),
            (3, "s", "Hello"),
        ],
        None,
        &[],
    )
}

fn activation_message(id: &str, token: Option<&str>) -> Vec<u8> {
    // The a{sv} length excludes padding before the first eight-byte-aligned entry.
    let mut body = vec![0; 8];
    if let Some(value) = token.filter(|s| lilt::session::valid_activation_token(s)) {
        push_string(&mut body, "activation-token");
        push_signature(&mut body, "s");
        push_string(&mut body, value);
        let len = (body.len() - 8) as u32;
        body[..4].copy_from_slice(&len.to_le_bytes());
    }
    let path = format!("/{}", id.replace('.', "/"));
    message(
        2,
        &[
            (1, "o", &path),
            (2, "s", "org.freedesktop.Application"),
            (6, "s", id),
            (3, "s", "Activate"),
        ],
        Some("a{sv}"),
        &body,
    )
}

fn read_u32(bytes: &[u8], at: usize) -> io::Result<u32> {
    let raw = bytes
        .get(at..at + 4)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "short D-Bus value"))?;
    Ok(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

struct Reply {
    kind: u8,
    reply_serial: Option<u32>,
    error_name: Option<String>,
}

fn parse_reply(fields: &[u8]) -> io::Result<Reply> {
    let mut at = 0usize;
    let mut reply_serial = None;
    let mut error_name = None;
    while at < fields.len() {
        at = (at + 7) & !7;
        if at >= fields.len() {
            break;
        }
        let code = fields[at];
        at += 1;
        let signature_len = *fields
            .get(at)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "short signature"))?
            as usize;
        at += 1;
        let signature = fields
            .get(at..at + signature_len)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "short signature"))?;
        at += signature_len + 1;
        match signature {
            b"s" | b"o" => {
                at = (at + 3) & !3;
                let len = read_u32(fields, at)? as usize;
                at += 4;
                let value = fields
                    .get(at..at + len)
                    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "short string"))?;
                at += len + 1;
                if code == 4 {
                    error_name = Some(String::from_utf8_lossy(value).into_owned());
                }
            }
            b"u" => {
                at = (at + 3) & !3;
                let value = read_u32(fields, at)?;
                at += 4;
                if code == 5 {
                    reply_serial = Some(value);
                }
            }
            b"g" => {
                let len = *fields
                    .get(at)
                    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "short signature"))?
                    as usize;
                at += 1 + len + 1;
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unsupported D-Bus header field",
                ));
            }
        }
    }
    Ok(Reply {
        kind: 0,
        reply_serial,
        error_name,
    })
}

fn read_message(stream: &mut impl Read) -> io::Result<Reply> {
    let mut fixed = [0u8; 12];
    stream.read_exact(&mut fixed)?;
    if fixed[0] != b'l' || fixed[3] != 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unexpected D-Bus reply",
        ));
    }
    let kind = fixed[1];
    let body_len = read_u32(&fixed, 4)? as usize;
    let mut fields_len_raw = [0u8; 4];
    stream.read_exact(&mut fields_len_raw)?;
    let fields_len = u32::from_le_bytes(fields_len_raw) as usize;
    if fields_len > 1 << 20 || body_len > 1 << 20 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "D-Bus message too large",
        ));
    }
    let padding = (8 - ((16 + fields_len) % 8)) % 8;
    let mut fields = vec![0u8; fields_len];
    stream.read_exact(&mut fields)?;
    let mut skip = [0u8; 8];
    if padding > 0 {
        stream.read_exact(&mut skip[..padding])?;
    }
    let mut body = vec![0u8; body_len];
    if body_len > 0 {
        stream.read_exact(&mut body)?;
    }
    let mut parsed = parse_reply(&fields)?;
    parsed.kind = kind;
    Ok(parsed)
}

fn wait_for_reply(stream: &mut UnixStream, serial: u32) -> io::Result<Reply> {
    loop {
        let reply = read_message(stream)?;
        if reply.reply_serial == Some(serial) {
            return Ok(reply);
        }
        if reply.kind == 3 && reply.reply_serial.is_none() {
            return Ok(reply);
        }
    }
}

fn call_resident(id: &str) -> io::Result<Result<(), String>> {
    let path = lilt::session::bus_path().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "no unix session bus path in DBUS_SESSION_BUS_ADDRESS",
        )
    })?;
    let mut stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(Duration::from_millis(500)))?;
    stream.set_write_timeout(Some(Duration::from_millis(500)))?;
    authenticate(&mut stream)?;
    stream.write_all(&hello_message())?;
    let hello = wait_for_reply(&mut stream, 1)?;
    if hello.kind == 3 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "session bus rejected Hello: {}",
                hello.error_name.unwrap_or_default()
            ),
        ));
    }
    stream.write_all(&activation_message(
        id,
        env::var("XDG_ACTIVATION_TOKEN").ok().as_deref(),
    ))?;
    let reply = wait_for_reply(&mut stream, 2)?;
    match reply.kind {
        2 => Ok(Ok(())),
        3 => {
            let name = reply.error_name.unwrap_or_else(|| "error".into());
            if ABSENT_ERRORS.contains(&name.as_str()) {
                Ok(Err("absent".into()))
            } else {
                Ok(Err(name))
            }
        }
        other => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unexpected D-Bus reply type {other}"),
        )),
    }
}

// Normal presentations never invoke Bash or check for updates.
fn manage(args: &[std::ffi::OsString]) -> ExitCode {
    let result = env::current_exe().map(|executable| {
        Command::new("bash")
            .arg("-c")
            .arg(include_str!(concat!(env!("OUT_DIR"), "/manage.bash")))
            .arg("lilt")
            .arg(executable)
            .arg(option_env!("LILT_BUILD_COMMIT").unwrap_or(""))
            .args(args)
            .exec()
    });
    let error = result.unwrap_or_else(|error| error);
    eprintln!("Lilt: could not manage the installation (requires Bash): {error}");
    ExitCode::FAILURE
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [] => {}
        [flag, ..] if flag == "--uninstall" || flag == "--update" => {
            if matches!(&args[1..], [help] if help == "--help" || help == "-h") {
                usage();
                return ExitCode::SUCCESS;
            }
            return manage(&args);
        }
        [flag] if flag == "--resident" => exec_ui(&args),
        [flag] if flag == "--help" || flag == "-h" => {
            usage();
            return ExitCode::SUCCESS;
        }
        [flag] if flag == "--version" || flag == "-V" => {
            println!("lilt {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::FAILURE;
        }
    }

    let id = application_id();
    match call_resident(&id) {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(reason)) if reason == "absent" => exec_ui(&args),
        Ok(Err(reason)) => {
            eprintln!("Lilt: resident activation failed: {reason}");
            ExitCode::FAILURE
        }
        Err(_) => exec_ui(&args),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activation_platform_data_is_aligned() {
        for token in [None, Some(""), Some("test-only"), Some("app-Σ")] {
            let raw = activation_message(APP_ID, token);
            let offset = (16 + read_u32(&raw, 12).unwrap() as usize).next_multiple_of(8);
            let body = &raw[offset..];
            assert_eq!(read_u32(&raw, 4).unwrap() as usize, body.len());
            assert_eq!(read_u32(body, 0).unwrap() as usize, body.len() - 8);
            if let Some(value) = token.filter(|s| lilt::session::valid_activation_token(s)) {
                assert_eq!(&body[12..29], b"activation-token\0");
                assert_eq!(&body[29..32], b"\x01s\0");
                assert_eq!(read_u32(body, 32).unwrap() as usize, value.len());
                assert_eq!(&body[36..body.len() - 1], value.as_bytes());
            } else {
                assert_eq!(body, [0; 8]);
            }
        }
    }

    #[test]
    fn invalid_headers_fail_without_reading_a_payload() {
        let mut header = [0_u8; 16];
        header[..4].copy_from_slice(&[b'l', 2, 0, 1]);
        header[12..].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(
            read_message(&mut header.as_slice()).err().unwrap().kind(),
            io::ErrorKind::InvalidData
        );
        for n in 1..=128 {
            assert!(parse_reply(&vec![0xff; n]).is_err());
        }
    }
}
