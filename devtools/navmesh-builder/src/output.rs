//! Publish a finished atlas without discarding the current one on a failed build.
use crate::{archive::Result, profile_path};
use std::{
    fs,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(PartialEq)]
pub struct Existing {
    pub path: PathBuf,
    modified: SystemTime,
    markers: Option<[SystemTime; 2]>,
}

fn linked(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

// Older builders have no ownership marker. Recognize their catalog and world
// manifest without executing Lua or following a link to another installation.
pub fn inspect(path: &Path) -> Result<Option<Existing>> {
    let dir = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let unsafe_output =
        "Only an existing RoMBot atlas folder can be replaced. Choose a new folder with --output.";
    if !dir.is_dir() || linked(&dir) {
        return Err(unsafe_output.into());
    }
    let mut existing = Existing {
        path: fs::canonicalize(path)?,
        modified: dir.modified()?,
        markers: None,
    };
    if fs::read_dir(path)?.next().is_none() {
        return Ok(Some(existing));
    }
    let world = path.join("world");
    if !fs::symlink_metadata(&world).is_ok_and(|m| m.is_dir() && !linked(&m)) {
        return Err(unsafe_output.into());
    }
    let marker = |file: &Path, header: &[u8]| -> Result<SystemTime> {
        let meta = fs::symlink_metadata(file).map_err(|_| unsafe_output)?;
        if !meta.is_file() || linked(&meta) {
            return Err(unsafe_output.into());
        }
        let mut prefix = vec![0; header.len()];
        if fs::File::open(file)?.read_exact(&mut prefix).is_err() || prefix != header {
            return Err(unsafe_output.into());
        }
        Ok(meta.modified()?)
    };
    existing.markers = Some([
        marker(&path.join("catalog.lua"), b"return {")?,
        marker(&world.join("manifest.lua"), b"return {tiles={")?,
    ]);
    Ok(Some(existing))
}

pub fn publish(scratch: &Path, output: &Path, expected: Option<Existing>) -> Result<()> {
    if inspect(output)? != expected {
        return Err("Output changed during the build. No existing maps were replaced.".into());
    }
    if expected.is_none() {
        fs::rename(scratch, output)?;
        return Ok(());
    }

    // Both renames stay on the same volume. Keep the old atlas outside the
    // staging folder so error cleanup cannot remove the only working copy.
    let previous = output.with_file_name(format!(".rombot-navmesh-old-{}", std::process::id()));
    if !matches!(fs::symlink_metadata(&previous), Err(e) if e.kind() == ErrorKind::NotFound) {
        return Err(format!(
            "Previous backup still exists at {}",
            profile_path(&previous)
        )
        .into());
    }
    fs::rename(output, &previous)?;
    if let Err(error) = fs::rename(scratch, output) {
        if let Err(restore) = fs::rename(&previous, output) {
            return Err(format!(
                "Cannot install new maps ({error}) or restore old maps ({restore}). Old maps remain at {}.",
                profile_path(&previous)
            ).into());
        }
        return Err(format!("Cannot install new maps ({error}). Restored the old maps.").into());
    }
    if let Err(error) = fs::remove_dir_all(&previous) {
        eprintln!(
            "New maps installed. Could not fully delete the old folder {} ({error}).",
            profile_path(&previous)
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn atlas(path: &Path) -> Result<()> {
        fs::create_dir(path)?;
        fs::create_dir(path.join("world"))?;
        fs::write(path.join("catalog.lua"), "return {version=1}")?;
        fs::write(path.join("world/manifest.lua"), "return {tiles={}}")?;
        Ok(())
    }

    #[test]
    fn replace_only_the_confirmed_atlas_and_restore_on_failure() -> Result<()> {
        let root = std::env::temp_dir().join(format!("rombot-output-{}", std::process::id()));
        fs::create_dir(&root)?;
        let output = root.join("maps");
        let scratch = root.join("fresh");
        let old = output.join("old.tile");
        atlas(&output)?;
        fs::write(&old, "original")?;

        // The new folder is missing. Publication must put the old one back.
        assert!(publish(&scratch, &output, inspect(&output)?).is_err());
        assert_eq!(fs::read_to_string(&old)?, "original");

        atlas(&scratch)?;
        fs::write(scratch.join("new.tile"), "fresh")?;
        assert!(publish(&scratch, &output, None).is_err());
        assert!(old.exists());
        publish(&scratch, &output, inspect(&output)?)?;
        assert!(!old.exists());
        assert_eq!(fs::read_to_string(output.join("new.tile"))?, "fresh");
        assert_eq!(fs::read_dir(&root)?.count(), 1);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn refuse_unrelated_files_and_changes_during_build() -> Result<()> {
        let root = std::env::temp_dir().join(format!("rombot-guard-{}", std::process::id()));
        fs::create_dir(&root)?;
        let scratch = root.join("fresh");
        let output = root.join("maps");
        fs::create_dir(&output)?;
        let empty = inspect(&output)?;
        assert!(empty.is_some());
        atlas(&scratch)?;
        let note = output.join("notes.txt");
        fs::write(&note, "keep me")?;
        assert!(inspect(&note).is_err());
        assert!(inspect(&output).is_err());
        assert!(publish(&scratch, &output, empty).is_err());
        assert_eq!(fs::read_to_string(note)?, "keep me");
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
