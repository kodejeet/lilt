//! Bounded file reads for data controlled by desktop files, fonts, icons and
//! compositor clipboard sources.
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

/// Read at most `max` bytes from a file, rejecting larger files before
/// allocating their full size.
pub fn read_file_limited(path: &Path, max: usize) -> io::Result<Vec<u8>> {
    let file = File::open(path)?;
    let length = file.metadata()?.len();
    if length > max as u64 {
        return Err(too_large(max));
    }
    let capacity = usize::try_from(length).unwrap_or(max);
    let mut bytes = Vec::with_capacity(capacity);
    read_reader_limited(file.take(max as u64 + 1), max, &mut bytes)?;
    Ok(bytes)
}

/// Read a UTF-8 file with the same byte limit as [`read_file_limited`].
pub fn read_to_string_limited(path: &Path, max: usize) -> io::Result<String> {
    let bytes = read_file_limited(path, max)?;
    String::from_utf8(bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

/// Drain a reader into `out` while enforcing a byte limit. A reader that
/// supplies even one byte over the limit is rejected.
pub fn read_reader_limited<R: Read>(
    mut reader: R,
    max: usize,
    out: &mut Vec<u8>,
) -> io::Result<()> {
    reader.by_ref().take(max as u64 + 1).read_to_end(out)?;
    if out.len() > max {
        out.clear();
        return Err(too_large(max));
    }
    Ok(())
}

fn too_large(max: usize) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("input exceeds the {max} byte limit"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Cursor};

    #[test]
    fn file_and_reader_limits_are_enforced() {
        let root = std::env::temp_dir().join(format!("lilt-limit-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let small = root.join("small");
        let large = root.join("large");
        fs::write(&small, b"12345").unwrap();
        fs::File::create(&large).unwrap().set_len(10_000).unwrap();

        assert_eq!(read_file_limited(&small, 5).unwrap(), b"12345");
        assert_eq!(
            read_file_limited(&small, 4).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(
            read_file_limited(&large, 64).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(read_to_string_limited(&small, 5).unwrap(), "12345");
        let mut bad = vec![0xff, 0xfe];
        let bad_path = root.join("bad");
        fs::write(&bad_path, &bad).unwrap();
        assert_eq!(
            read_to_string_limited(&bad_path, 16).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );

        let mut output = Vec::new();
        read_reader_limited(Cursor::new(b"hello"), 5, &mut output).unwrap();
        assert_eq!(output, b"hello");
        output.clear();
        assert_eq!(
            read_reader_limited(Cursor::new(b"hello!"), 5, &mut output)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
        assert!(output.is_empty());
        bad.clear();
        fs::remove_dir_all(root).unwrap();
    }
}
