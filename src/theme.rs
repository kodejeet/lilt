//! Ctrl+S is a user preference, separate from the editable config and history.
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

pub fn light() -> bool {
    lilt::state_dir().as_deref().is_some_and(read_light)
}

fn read_light(dir: &Path) -> bool {
    let path = dir.join("theme");
    !dir.is_symlink()
        && path.symlink_metadata().is_ok_and(|meta| meta.is_file())
        && lilt::limited::read_to_string_limited(&path, 16).is_ok_and(|text| text.trim() == "light")
}

pub fn remember(light: bool) {
    if let Some(dir) = lilt::state_dir()
        && let Err(error) = save(&dir, light)
    {
        eprintln!("Lilt: could not save theme in {}: {error}", dir.display());
    }
}

fn save(dir: &Path, light: bool) -> io::Result<()> {
    let path = dir.join("theme");
    if dir.is_symlink() || path.symlink_metadata().is_ok_and(|meta| !meta.is_file()) {
        return Err(io::Error::other("unsafe theme path"));
    }
    fs::create_dir_all(dir)?;
    // Publish the entire preference at once, even if another Lilt opens now.
    let tmp = dir.join(format!(".theme-{}", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    let result = file
        .write_all(if light { b"light\n" } else { b"dark\n" })
        .and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_survives_reopening_and_unsafe_state_is_ignored() {
        let dir = std::env::temp_dir().join(format!("lilt-theme-{}", std::process::id()));
        let path = dir.join("theme");
        assert!(!read_light(&dir));
        assert!(!dir.exists());
        save(&dir, true).unwrap();
        assert!(read_light(&dir));
        save(&dir, false).unwrap();
        assert!(!read_light(&dir));
        fs::write(&path, "light".repeat(20)).unwrap();
        assert!(!read_light(&dir));
        fs::remove_file(&path).unwrap();
        let other = dir.join("other");
        fs::write(&other, "light").unwrap();
        std::os::unix::fs::symlink(&other, &path).unwrap();
        assert!(!read_light(&dir));
        assert!(save(&dir, false).is_err());
        assert_eq!(fs::read_to_string(other).unwrap(), "light");
        fs::remove_dir_all(dir).unwrap();
    }
}
