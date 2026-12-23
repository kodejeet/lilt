//! Minimal session-bus service used by the resident. It owns the application
//! name, answers `org.freedesktop.Application.Activate`, and wakes the
//! Wayland loop through a channel. No GIO or GLib main loop is involved.
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::{fs::MetadataExt, net::UnixStream},
    path::PathBuf,
    thread,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Present(Option<String>),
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

#[derive(Debug, Default)]
struct Header {
    signature: Option<String>,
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
                if code == 8 {
                    header.signature = fields
                        .get(at + 1..at + 1 + len)
                        .and_then(|raw| std::str::from_utf8(raw).ok())
                        .map(str::to_owned);
                }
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

#[derive(Debug)]
struct Message {
    kind: u8,
    serial: u32,
    header: Header,
    body: Vec<u8>,
}

fn read_message(stream: &mut impl Read) -> io::Result<Message> {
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

// Parse only the platform-data we use. D-Bus offsets are relative to
// the aligned body. Ignore malformed or unsupported fields without losing
// the presentation request or retaining the previous activation token.
fn activation_token(message: &Message) -> Option<String> {
    fn string<'a>(bytes: &'a [u8], pos: &mut usize) -> Option<&'a str> {
        let offset = (*pos + 3) & !3;
        let length = read_u32(bytes, offset).ok()? as usize;
        let start = offset + 4;
        let end = start.checked_add(length)?;
        if *bytes.get(end)? != 0 {
            return None;
        }
        *pos = end + 1;
        std::str::from_utf8(&bytes[start..end]).ok()
    }

    let body = &message.body;
    let mut pos = 0;
    match (
        message.header.member.as_deref()?,
        message.header.signature.as_deref()?,
    ) {
        ("Activate", "a{sv}") => {}
        ("Open", "asa{sv}") => {
            pos = 4usize.checked_add(read_u32(body, 0).ok()? as usize)?;
        }
        ("ActivateAction", "sava{sv}") => {
            string(body, &mut pos)?;
            pos = (pos + 3) & !3;
            pos = (pos + 4).checked_add(read_u32(body, pos).ok()? as usize)?;
        }
        _ => return None,
    }
    pos = (pos + 3) & !3;
    let bytes = read_u32(body, pos).ok()? as usize;
    pos = (pos + 4 + 7) & !7;
    if pos.checked_add(bytes)? != body.len() {
        return None;
    }
    while pos < body.len() {
        pos = (pos + 7) & !7;
        let key = string(body, &mut pos)?;
        let sig = body.get(pos..pos + 3)?;
        pos += 3;
        match sig {
            [1, b's' | b'o', 0] => {
                let value = string(body, &mut pos)?;
                if key == "activation-token"
                    && sig[1] == b's'
                    && lilt::session::valid_activation_token(value)
                {
                    return Some(value.to_owned());
                }
            }
            [1, b'b' | b'u' | b'i', 0] => pos = ((pos + 3) & !3) + 4,
            _ => return None,
        }
    }
    None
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
    let path = lilt::session::bus_path().ok_or_else(|| "no session bus address".to_owned())?;
    start_at(path, name, sender)
}

fn start_at(path: PathBuf, name: &str, sender: Sender<Command>) -> Result<(), String> {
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
                        if sender
                            .send(Command::Present(activation_token(&message)))
                            .is_err()
                        {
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

#[cfg(test)]
mod tests {
    use super::*;
    use smithay_client_toolkit::reexports::calloop;
    use std::{
        os::unix::net::{UnixListener, UnixStream},
        sync::mpsc,
        time::Duration,
    };

    struct FakeBus {
        path: PathBuf,
        root: PathBuf,
    }

    impl FakeBus {
        fn new(label: &str) -> Self {
            let root =
                std::env::temp_dir().join(format!("lilt-service-{}-{label}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).unwrap();
            Self {
                path: root.join("bus"),
                root,
            }
        }
    }

    impl Drop for FakeBus {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn read_line(stream: &mut UnixStream) -> Vec<u8> {
        let mut line = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            stream.read_exact(&mut byte).unwrap();
            if byte[0] == b'\n' {
                break;
            }
            line.push(byte[0]);
        }
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        line
    }

    fn handshake(stream: &mut UnixStream) {
        let auth = read_line(stream);
        assert!(
            auth.starts_with(b"\0AUTH EXTERNAL "),
            "unexpected auth {:?}",
            String::from_utf8_lossy(&auth)
        );
        stream
            .write_all(b"OK 0123456789abcdef0123456789abcdef\r\n")
            .unwrap();
        assert_eq!(read_line(stream), b"BEGIN");
    }

    fn serve_hello_request(stream: &mut UnixStream, result: u32) -> (Message, Message) {
        let hello = read_message(stream).unwrap();
        assert_eq!(hello.header.member.as_deref(), Some("Hello"));
        write(stream, &reply_message(1, hello.serial, ":1.1")).unwrap();
        let request = read_message(stream).unwrap();
        assert_eq!(request.header.member.as_deref(), Some("RequestName"));
        let mut body = Vec::new();
        push_u32(&mut body, result);
        write(
            stream,
            &reply_with_body(2, request.serial, ":1.1", "u", &body),
        )
        .unwrap();
        (hello, request)
    }

    fn incoming(
        stream: &mut UnixStream,
        serial: u32,
        interface: &str,
        member: &str,
        signature: Option<&str>,
        body: &[u8],
    ) -> Message {
        let call = message(
            1,
            serial,
            &[
                Field::Str(1, "/local/lilt/Launcher"),
                Field::Str(2, interface),
                Field::Str(3, member),
                Field::Str(7, ":1.7"),
            ],
            signature,
            body,
        );
        write(stream, &call).unwrap();
        read_message(stream).unwrap()
    }

    fn dummy_sender() -> (Sender<Command>, calloop::channel::Channel<Command>) {
        let (sender, channel) = calloop::channel::channel();
        (sender, channel)
    }

    fn recv_command(channel: &mut calloop::channel::Channel<Command>) -> Command {
        let deadline = Duration::from_secs(5);
        let start = std::time::Instant::now();
        loop {
            match channel.try_recv() {
                Ok(command) => return command,
                Err(mpsc::TryRecvError::Empty) => {
                    assert!(start.elapsed() < deadline, "timed out waiting for service");
                    thread::sleep(Duration::from_millis(5));
                }
                Err(mpsc::TryRecvError::Disconnected) => panic!("service channel closed"),
            }
        }
    }

    #[test]
    fn missing_bus_and_rejected_connections_are_reported() {
        let bus = FakeBus::new("missing");
        let (sender, _channel) = dummy_sender();
        let error = start_at(bus.path.clone(), "local.lilt.Test", sender)
            .expect_err("missing bus socket fails");
        assert!(error.contains("could not connect"), "{error}");

        let listener = UnixListener::bind(&bus.path).unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let auth = read_line(&mut stream);
            assert!(auth.starts_with(b"\0AUTH EXTERNAL "));
            stream.write_all(b"REJECTED EXTERNAL\r\n").unwrap();
        });
        let (sender, _channel) = dummy_sender();
        let error =
            start_at(bus.path.clone(), "local.lilt.Test", sender).expect_err("rejected auth fails");
        assert!(error.contains("session bus authentication"), "{error}");
        assert!(error.contains("REJECTED"), "{error}");
        server.join().unwrap();
    }

    #[test]
    fn hello_and_name_request_failures_are_reported() {
        let bus = FakeBus::new("hello");
        let listener = UnixListener::bind(&bus.path).unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            handshake(&mut stream);
            let hello = read_message(&mut stream).unwrap();
            write(
                &mut stream,
                &error_reply(
                    1,
                    hello.serial,
                    ":1.1",
                    "org.freedesktop.DBus.Error.Failed",
                    "hello failed",
                ),
            )
            .unwrap();
        });
        let (sender, _channel) = dummy_sender();
        let error =
            start_at(bus.path.clone(), "local.lilt.Test", sender).expect_err("hello error fails");
        assert!(error.contains("session bus rejected Hello"), "{error}");
        assert!(
            error.contains("org.freedesktop.DBus.Error.Failed"),
            "{error}"
        );
        server.join().unwrap();

        fs::remove_file(&bus.path).unwrap();
        let listener = UnixListener::bind(&bus.path).unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            handshake(&mut stream);
            let hello = read_message(&mut stream).unwrap();
            write(&mut stream, &reply_message(1, hello.serial, ":1.1")).unwrap();
            let request = read_message(&mut stream).unwrap();
            write(
                &mut stream,
                &error_reply(
                    2,
                    request.serial,
                    ":1.1",
                    "org.freedesktop.DBus.Error.AccessDenied",
                    "name denied",
                ),
            )
            .unwrap();
        });
        let (sender, _channel) = dummy_sender();
        let error =
            start_at(bus.path.clone(), "local.lilt.Test", sender).expect_err("name error fails");
        assert!(
            error.contains("could not request local.lilt.Test"),
            "{error}"
        );
        assert!(error.contains("AccessDenied"), "{error}");
        server.join().unwrap();
    }

    #[test]
    fn occupied_name_is_rejected_without_queueing() {
        let bus = FakeBus::new("occupied");
        let listener = UnixListener::bind(&bus.path).unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            handshake(&mut stream);
            let hello = read_message(&mut stream).unwrap();
            write(&mut stream, &reply_message(1, hello.serial, ":1.1")).unwrap();
            let request = read_message(&mut stream).unwrap();
            assert_eq!(request.header.member.as_deref(), Some("RequestName"));
            let mut exists = Vec::new();
            push_u32(&mut exists, 2); // DBUS_REQUEST_NAME_REPLY_EXISTS
            write(
                &mut stream,
                &reply_with_body(2, request.serial, ":1.1", "u", &exists),
            )
            .unwrap();
        });
        let (sender, _channel) = dummy_sender();
        let error =
            start_at(bus.path.clone(), "local.lilt.Test", sender).expect_err("occupied name fails");
        assert!(error.contains("already owned"), "{error}");
        server.join().unwrap();
    }

    #[test]
    fn oversized_dbus_message_is_rejected() {
        let mut header = Vec::new();
        header.extend_from_slice(b"l\x01\x00\x01");
        push_u32(&mut header, 0);
        push_u32(&mut header, 1);
        push_u32(&mut header, (1 << 20) + 1);
        let error = read_message(&mut header.as_slice()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(error.to_string().contains("too large"), "{error}");
    }

    #[test]
    fn reads_aligned_platform_data_and_rejects_incomplete_tokens() {
        for (method, signature) in [
            ("Activate", "a{sv}"),
            ("Open", "asa{sv}"),
            ("ActivateAction", "sava{sv}"),
        ] {
            let mut body = Vec::new();
            if method == "ActivateAction" {
                push_string(&mut body, "show");
                align_to(&mut body, 4);
            }
            if method != "Activate" {
                push_u32(&mut body, 0);
            }
            let len_at = body.len();
            push_u32(&mut body, 0);
            align_to(&mut body, 8);
            let first = body.len();
            for (key, value) in [
                ("desktop-startup-id", "other"),
                ("activation-token", "fresh-Σ"),
            ] {
                align_to(&mut body, 8);
                push_string(&mut body, key);
                push_signature(&mut body, "s");
                push_string(&mut body, value);
            }
            let len = (body.len() - first) as u32;
            body[len_at..len_at + 4].copy_from_slice(&len.to_le_bytes());
            let call = method_call(42, "/test", APP_INTERFACE, method, Some(signature), &body);
            let mut msg = read_message(&mut call.as_slice()).unwrap();
            assert_eq!(activation_token(&msg).as_deref(), Some("fresh-Σ"));
            msg.body[first..first + 4].copy_from_slice(&u32::MAX.to_le_bytes());
            assert_eq!(activation_token(&msg), None);
            for len in 0..body.len() {
                msg.body = body[..len].to_vec();
                assert_eq!(activation_token(&msg), None);
            }
        }
    }

    #[test]
    fn service_serves_requests_then_accepts_restart() {
        let bus = FakeBus::new("lifecycle");
        let listener = UnixListener::bind(&bus.path).unwrap();
        let server = thread::spawn(move || {
            for connection in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                handshake(&mut stream);
                let (_, request) = serve_hello_request(&mut stream, 1);
                assert_eq!(request.header.member.as_deref(), Some("RequestName"));

                let reply = incoming(&mut stream, 10, APP_INTERFACE, "Activate", None, &[]);
                assert_eq!(reply.kind, 2);
                assert_eq!(reply.header.reply_serial, Some(10));
                let reply = incoming(&mut stream, 11, APP_INTERFACE, "Open", None, &[]);
                assert_eq!(reply.kind, 2);
                let reply = incoming(&mut stream, 12, APP_INTERFACE, "ActivateAction", None, &[]);
                assert_eq!(reply.kind, 2);

                let reply = incoming(
                    &mut stream,
                    13,
                    "org.freedesktop.DBus.Peer",
                    "Ping",
                    None,
                    &[],
                );
                assert_eq!(reply.kind, 2);
                let reply = incoming(
                    &mut stream,
                    14,
                    "org.freedesktop.DBus.Peer",
                    "GetMachineId",
                    None,
                    &[],
                );
                assert_eq!(reply.kind, 2);
                let reply = incoming(
                    &mut stream,
                    15,
                    "org.freedesktop.DBus.Introspectable",
                    "Introspect",
                    None,
                    &[],
                );
                assert_eq!(reply.kind, 2);
                assert!(
                    String::from_utf8_lossy(&reply.body).contains("org.freedesktop.Application")
                );

                let reply = incoming(&mut stream, 16, APP_INTERFACE, "NotAMethod", None, &[]);
                assert_eq!(reply.kind, 3);
                assert_eq!(
                    reply.header.error_name.as_deref(),
                    Some("org.freedesktop.DBus.Error.UnknownMethod")
                );
                // Closing the bus connection makes the service request exit.
                drop(stream);
                eprintln!("completed fake bus connection {connection}");
            }
        });

        for pass in 0..2 {
            let (sender, mut channel) = dummy_sender();
            start_at(bus.path.clone(), "local.lilt.Test", sender).unwrap();
            // Three application methods each wake the Wayland loop.
            assert_eq!(recv_command(&mut channel), Command::Present(None));
            assert_eq!(recv_command(&mut channel), Command::Present(None));
            assert_eq!(recv_command(&mut channel), Command::Present(None));
            assert_eq!(recv_command(&mut channel), Command::Quit);
            eprintln!("service lifecycle pass {pass} complete");
        }
        server.join().unwrap();
    }
}
