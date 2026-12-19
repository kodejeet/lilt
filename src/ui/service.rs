//! Minimal session-bus service used by the resident. It owns the application
//! name, answers `org.freedesktop.Application.Activate`, and wakes the
//! Wayland loop through a channel. No GIO or GLib main loop is involved.
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::{
    env, fs,
    io::{self, Read, Write},
    os::unix::{fs::MetadataExt, net::UnixStream},
    path::PathBuf,
    thread,
};

#[derive(Debug, Clone, Copy)]
pub enum Command {
    Present,
    Quit,
}

const BUS_NAME: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";
const APP_INTERFACE: &str = "org.freedesktop.Application";

const INTROSPECTION_XML: &str = r#"<!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
<node>
  <interface name="org.freedesktop.Application">
    <method name="Activate">
      <arg name="platform_data" type="a{sv}" direction="in"/>
    </method>
    <method name="Open">
      <arg name="uris" type="as" direction="in"/>
      <arg name="platform_data" type="a{sv}" direction="in"/>
    </method>
    <method name="ActivateAction">
      <arg name="action_name" type="s" direction="in"/>
      <arg name="parameter" type="av" direction="in"/>
      <arg name="platform_data" type="a{sv}" direction="in"/>
    </method>
  </interface>
  <interface name="org.freedesktop.DBus.Peer">
    <method name="Ping"/>
    <method name="GetMachineId">
      <arg name="machine_uuid" type="s" direction="out"/>
    </method>
  </interface>
  <interface name="org.freedesktop.DBus.Introspectable">
    <method name="Introspect">
      <arg name="xml_data" type="s" direction="out"/>
    </method>
  </interface>
</node>
"#;

fn bus_path() -> Option<PathBuf> {
    if let Ok(address) = env::var("DBUS_SESSION_BUS_ADDRESS") {
        for entry in address.split(';') {
            let Some(rest) = entry.strip_prefix("unix:") else {
                continue;
            };
            for pair in rest.split(',') {
                if let Some(path) = pair.strip_prefix("path=") {
                    return Some(PathBuf::from(percent_decode(path)?));
                }
            }
        }
    }
    let uid = fs::metadata("/proc/self").ok()?.uid();
    let fallback = PathBuf::from(format!("/run/user/{uid}/bus"));
    fallback.is_file().then_some(fallback)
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

enum Field<'a> {
    Str(u8, &'a str),
    Sig(u8, &'a str),
    U32(u8, u32),
}

fn push_field(buffer: &mut Vec<u8>, field: Field<'_>) {
    align_to(buffer, 8);
    match field {
        Field::Str(code, value) => {
            buffer.push(code);
            // The header PATH field is an object path; other string fields
            // (INTERFACE, MEMBER, ERROR_NAME, DESTINATION, SENDER) use strings.
            push_signature(buffer, if code == 1 { "o" } else { "s" });
            push_string(buffer, value);
        }
        Field::Sig(code, value) => {
            buffer.push(code);
            push_signature(buffer, "g");
            push_signature(buffer, value);
        }
        Field::U32(code, value) => {
            buffer.push(code);
            push_signature(buffer, "u");
            align_to(buffer, 4);
            push_u32(buffer, value);
        }
    }
}

fn message(
    kind: u8,
    serial: u32,
    fields: &[Field<'_>],
    signature: Option<&str>,
    body: &[u8],
) -> Vec<u8> {
    let mut message = Vec::with_capacity(192 + body.len());
    message.extend_from_slice(&[b'l', kind, 0, 1]);
    push_u32(&mut message, body.len() as u32);
    push_u32(&mut message, serial);
    let fields_length_at = message.len();
    push_u32(&mut message, 0);
    let fields_start = message.len();
    for field in fields {
        match field {
            Field::Str(code, value) => push_field(&mut message, Field::Str(*code, value)),
            Field::Sig(code, value) => push_field(&mut message, Field::Sig(*code, value)),
            Field::U32(code, value) => push_field(&mut message, Field::U32(*code, *value)),
        }
    }
    if let Some(signature) = signature {
        push_field(&mut message, Field::Sig(8, signature));
    }
    let fields_length = (message.len() - fields_start) as u32;
    message[fields_length_at..fields_length_at + 4].copy_from_slice(&fields_length.to_le_bytes());
    align_to(&mut message, 8);
    message.extend_from_slice(body);
    message
}

fn method_call(
    serial: u32,
    path: &str,
    interface: &str,
    member: &str,
    signature: Option<&str>,
    body: &[u8],
) -> Vec<u8> {
    message(
        1,
        serial,
        &[
            Field::Str(1, path),
            Field::Str(2, interface),
            Field::Str(3, member),
            Field::Str(6, BUS_NAME),
        ],
        signature,
        body,
    )
}

fn reply_message(serial: u32, reply_serial: u32, destination: &str) -> Vec<u8> {
    message(
        2,
        serial,
        &[Field::U32(5, reply_serial), Field::Str(6, destination)],
        None,
        &[],
    )
}

fn reply_with_body(
    serial: u32,
    reply_serial: u32,
    destination: &str,
    signature: &str,
    body: &[u8],
) -> Vec<u8> {
    message(
        2,
        serial,
        &[Field::U32(5, reply_serial), Field::Str(6, destination)],
        Some(signature),
        body,
    )
}

fn error_reply(
    serial: u32,
    reply_serial: u32,
    destination: &str,
    error_name: &str,
    text: &str,
) -> Vec<u8> {
    let mut body = Vec::new();
    push_string(&mut body, text);
    message(
        3,
        serial,
        &[
            Field::Str(4, error_name),
            Field::U32(5, reply_serial),
            Field::Str(6, destination),
        ],
        Some("s"),
        &body,
    )
}

fn hello() -> Vec<u8> {
    method_call(1, BUS_PATH, BUS_NAME, "Hello", None, &[])
}

fn request_name(name: &str) -> Vec<u8> {
    let mut body = Vec::with_capacity(name.len() + 8);
    push_string(&mut body, name);
    align_to(&mut body, 4);
    push_u32(&mut body, 4); // DBUS_NAME_FLAG_DO_NOT_QUEUE
    method_call(2, BUS_PATH, BUS_NAME, "RequestName", Some("su"), &body)
}

fn read_u32(bytes: &[u8], at: usize) -> io::Result<u32> {
    let raw = bytes
        .get(at..at + 4)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "short D-Bus value"))?;
    Ok(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

#[derive(Default)]
struct Header {
    member: Option<String>,
    interface: Option<String>,
    reply_serial: Option<u32>,
    error_name: Option<String>,
    sender: Option<String>,
}

fn parse_fields(fields: &[u8]) -> io::Result<Header> {
    let mut header = Header::default();
    let mut at = 0usize;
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
                let value = String::from_utf8_lossy(value).into_owned();
                match code {
                    2 => header.interface = Some(value),
                    3 => header.member = Some(value),
                    4 => header.error_name = Some(value),
                    7 => header.sender = Some(value),
                    _ => {}
                }
            }
            b"u" => {
                at = (at + 3) & !3;
                let value = read_u32(fields, at)?;
                at += 4;
                if code == 5 {
                    header.reply_serial = Some(value);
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
    Ok(header)
}

struct Message {
    kind: u8,
    serial: u32,
    header: Header,
    body: Vec<u8>,
}

fn read_message(stream: &mut UnixStream) -> io::Result<Message> {
    let mut fixed = [0u8; 12];
    stream.read_exact(&mut fixed)?;
    if fixed[0] != b'l' || fixed[3] != 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unexpected D-Bus message",
        ));
    }
    let kind = fixed[1];
    let body_len = read_u32(&fixed, 4)? as usize;
    let serial = read_u32(&fixed, 8)?;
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
    Ok(Message {
        kind,
        serial,
        header: parse_fields(&fields)?,
        body,
    })
}

fn wait_reply(stream: &mut UnixStream, serial: u32) -> io::Result<Message> {
    loop {
        let reply = read_message(stream)?;
        if reply.header.reply_serial == Some(serial) {
            return Ok(reply);
        }
        if reply.kind == 3 {
            return Ok(reply);
        }
    }
}

fn write(stream: &mut UnixStream, message: &[u8]) -> io::Result<()> {
    stream.write_all(message)?;
    stream.flush()
}

fn respond_to(stream: &mut UnixStream, serial: &mut u32, message: &Message) -> io::Result<bool> {
    let member = message.header.member.as_deref().unwrap_or_default();
    let interface = message.header.interface.as_deref().unwrap_or_default();
    let destination = message.header.sender.as_deref().unwrap_or_default();
    let reply = match (interface, member) {
        (APP_INTERFACE, "Activate")
        | (APP_INTERFACE, "Open")
        | (APP_INTERFACE, "ActivateAction") => {
            write(stream, &reply_message(*serial, message.serial, destination))?;
            *serial = serial.wrapping_add(1);
            return Ok(true);
        }
        (_, "Ping") => reply_message(*serial, message.serial, destination),
        (_, "GetMachineId") => {
            let id = fs::read_to_string("/etc/machine-id")
                .or_else(|_| fs::read_to_string("/var/lib/dbus/machine-id"))
                .unwrap_or_default();
            let mut body = Vec::new();
            push_string(&mut body, id.trim());
            reply_with_body(*serial, message.serial, destination, "s", &body)
        }
        (_, "Introspect") => {
            let mut body = Vec::new();
            push_string(&mut body, INTROSPECTION_XML);
            reply_with_body(*serial, message.serial, destination, "s", &body)
        }
        _ => error_reply(
            *serial,
            message.serial,
            destination,
            "org.freedesktop.DBus.Error.UnknownMethod",
            "Lilt only implements org.freedesktop.Application",
        ),
    };
    write(stream, &reply)?;
    *serial = serial.wrapping_add(1);
    Ok(false)
}

pub fn start(name: &str, sender: Sender<Command>) -> Result<(), String> {
    let path = bus_path().ok_or_else(|| "no session bus address".to_owned())?;
    let mut stream = UnixStream::connect(path)
        .map_err(|error| format!("could not connect to the session bus: {error}"))?;
    authenticate(&mut stream).map_err(|error| format!("session bus authentication: {error}"))?;
    write(&mut stream, &hello()).map_err(|error| format!("session bus Hello: {error}"))?;
    let hello_reply =
        wait_reply(&mut stream, 1).map_err(|error| format!("session bus Hello reply: {error}"))?;
    if hello_reply.kind == 3 {
        return Err(format!(
            "session bus rejected Hello: {}",
            hello_reply.header.error_name.unwrap_or_default()
        ));
    }
    write(&mut stream, &request_name(name))
        .map_err(|error| format!("could not request {name}: {error}"))?;
    let name_reply =
        wait_reply(&mut stream, 2).map_err(|error| format!("could not request {name}: {error}"))?;
    if name_reply.kind == 3 {
        return Err(format!(
            "could not request {name}: {}",
            name_reply.header.error_name.unwrap_or_default()
        ));
    }
    let result = read_u32(&name_reply.body, 0).unwrap_or(0);
    if result != 1 && result != 4 {
        return Err(format!("session bus name {name} is already owned"));
    }

    thread::Builder::new()
        .name("lilt-dbus".into())
        .stack_size(128 * 1024)
        .spawn(move || {
            let mut serial = 3u32;
            loop {
                let message = match read_message(&mut stream) {
                    Ok(message) => message,
                    Err(_) => {
                        let _ = sender.send(Command::Quit);
                        break;
                    }
                };
                if message.kind != 1 {
                    continue;
                }
                match respond_to(&mut stream, &mut serial, &message) {
                    Ok(true) => {
                        if sender.send(Command::Present).is_err() {
                            break;
                        }
                    }
                    Ok(false) => {}
                    Err(_) => {
                        let _ = sender.send(Command::Quit);
                        break;
                    }
                }
            }
        })
        .map_err(|error| format!("could not start session bus reader: {error}"))?;
    Ok(())
}
