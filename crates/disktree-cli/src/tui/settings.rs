//! Preferences are written only on an explicit save, never during startup.

use std::env;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Settings {
    pub(super) mint: bool,
    pub(super) hover: bool,
    pub(super) double_ms: u16,
    pub(super) startup: usize,
    pub(super) sort: usize,
    pub(super) nav: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mint: false,
            hover: true,
            double_ms: 450,
            startup: 0,
            sort: 0,
            nav: true,
        }
    }
}

impl Settings {
    pub(super) fn load() -> io::Result<Self> {
        Self::load_from(&config_root()?)
    }

    pub(super) fn save(&self) -> io::Result<()> {
        self.save_to(&config_root()?)
    }

    fn validate(&self) -> io::Result<()> {
        let reason = if !matches!(self.double_ms, 0 | 250 | 450 | 650) {
            "double_ms must be 0, 250, 450 or 650"
        } else if self.startup > 2 {
            "startup must be 0 (split), 1 (fullscreen) or 2 (table)"
        } else if self.sort > 3 {
            "sort must be 0 (size), 1 (files), 2 (modified) or 3 (name)"
        } else {
            return Ok(());
        };
        Err(io::Error::new(ErrorKind::InvalidData, reason))
    }

    fn load_from(root: &Path) -> io::Result<Self> {
        let Some(path) = settings_path(root, false)? else {
            return Ok(Self::default());
        };
        let mut bytes = Vec::new();
        open_settings(&path)?.take(16385).read_to_end(&mut bytes)?;
        if bytes.len() > 16384 {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "Settings exceed 16 KiB",
            ));
        }
        // Serde also accepts positional arrays for structs. Settings must
        // be named so adding a preference cannot shift older values.
        if !bytes.trim_ascii_start().starts_with(b"{") {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "settings.json must contain a JSON object",
            ));
        }
        let settings: Self = serde_json::from_slice(&bytes)
            .map_err(|e| io::Error::new(ErrorKind::InvalidData, e))?;
        settings.validate()?;
        Ok(settings)
    }

    fn save_to(&self, root: &Path) -> io::Result<()> {
        self.validate()?;
        let path = settings_path(root, true)?
            .ok_or_else(|| io::Error::other("Missing settings directory"))?;
        let mut tmp = NamedTempFile::new_in(
            path.parent().expect("settings path has a directory"),
        )?;
        serde_json::to_writer_pretty(&mut tmp, self)?;
        tmp.write_all(b"\n")?;
        tmp.as_file().sync_all()?;
        tmp.persist(path)?;
        Ok(())
    }
}

fn config_root() -> io::Result<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            env::home_dir()
                .filter(|path| path.is_absolute())
                .map(|home| home.join(".config"))
        })
        .ok_or_else(|| io::Error::other("No absolute configuration directory"))
}

// Check the config root before descending into it. A dangling link is
// unsafe, not a missing file that we can create on the next save.
fn settings_path(root: &Path, create: bool) -> io::Result<Option<PathBuf>> {
    let dir = root.join("disktree-cli");
    for path in [root, dir.as_path()] {
        if create {
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            builder.mode(0o700);
            builder.recursive(true).create(path)?;
        }
        let meta = match path.symlink_metadata() {
            Err(e) if !create && e.kind() == ErrorKind::NotFound => {
                return Ok(None);
            }
            result => result?,
        };
        if !meta.is_dir() {
            return Err(io::Error::other("Expected a real config directory"));
        }
        // Do not chmod existing directories or let another user swap out
        // the temporary file between creation and persistence.
        #[cfg(unix)]
        if meta.mode() & 0o022 != 0 {
            return Err(io::Error::other(
                "Writable by others: config directory",
            ));
        }
        #[cfg(target_os = "linux")]
        if meta.uid() != rustix::process::geteuid().as_raw() {
            return Err(io::Error::other("Foreign config directory"));
        }
    }
    let path = dir.join("settings.json");
    match path.symlink_metadata() {
        Ok(meta) if !meta.is_file() => {
            Err(io::Error::other("Expected a regular settings file"))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(create.then_some(path)),
        Err(e) => Err(e),
        Ok(_) => Ok(Some(path)),
    }
}

fn open_settings(path: &Path) -> io::Result<File> {
    // Reject a link or FIFO substituted after the metadata check.
    #[cfg(target_os = "linux")]
    let file = {
        use rustix::fs::{Mode, OFlags, open};
        let flags = OFlags::RDONLY
            | OFlags::NOFOLLOW
            | OFlags::NONBLOCK
            | OFlags::CLOEXEC;
        File::from(open(path, flags, Mode::empty())?)
    };
    #[cfg(not(target_os = "linux"))]
    let file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("Expected a regular settings file"));
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_settings_do_not_create_anything() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("missing");
        let defaults = Settings {
            mint: false,
            hover: true,
            double_ms: 450,
            startup: 0,
            sort: 0,
            nav: true,
        };
        assert_eq!(Settings::load_from(&root)?, defaults);
        assert!(!root.exists());
        let dir = root.join("disktree-cli");
        fs::create_dir_all(&dir)?;
        assert_eq!(Settings::load_from(&root)?, defaults);
        assert_eq!(fs::read_dir(&dir)?.count(), 0);
        fs::write(dir.join("settings.json"), br#"{"hover":false}"#)?;
        assert_eq!(
            Settings::load_from(&root)?,
            Settings {
                hover: false,
                ..defaults
            }
        );
        Ok(())
    }

    #[test]
    fn all_choices_round_trip() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        for double_ms in [0, 250, 450, 650] {
            for startup in 0..=2 {
                for sort in 0..=3 {
                    let settings = Settings {
                        mint: true,
                        hover: false,
                        double_ms,
                        startup,
                        sort,
                        nav: false,
                    };
                    settings.save_to(tmp.path())?;
                    assert_eq!(Settings::load_from(tmp.path())?, settings);
                }
            }
        }
        Ok(())
    }

    #[test]
    fn bad_input_is_not_rewritten() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().join("disktree-cli");
        fs::create_dir(&dir)?;
        let path = dir.join("settings.json");
        for json in [
            "{",
            "{} garbage",
            "[]",
            "null",
            r#"{"mint":0}"#,
            r#"{"hover":null}"#,
            r#"{"nav":"true"}"#,
            r#"{"double_ms":1}"#,
            r#"{"double_ms":65536}"#,
            r#"{"startup":3}"#,
            r#"{"sort":4}"#,
            r#"{"sort":-1}"#,
            r#"{"sort":1.0}"#,
            r#"{"sort":1,"sort":2}"#,
        ] {
            fs::write(&path, json)?;
            let error = Settings::load_from(tmp.path()).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidData, "{json}");
            assert_eq!(fs::read_to_string(&path)?, json);
        }
        Ok(())
    }

    #[test]
    fn invalid_save_preserves_previous_file() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let valid = Settings::default();
        valid.save_to(tmp.path())?;
        for invalid in [
            Settings {
                double_ms: 451,
                ..valid
            },
            Settings {
                startup: 3,
                ..valid
            },
            Settings { sort: 4, ..valid },
        ] {
            assert!(invalid.save_to(tmp.path()).is_err());
            assert_eq!(Settings::load_from(tmp.path())?, valid);
        }
        Ok(())
    }

    #[test]
    fn directory_is_not_a_settings_file() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("disktree-cli/settings.json");
        fs::create_dir_all(&path)?;
        assert!(Settings::load_from(tmp.path()).is_err());
        assert!(Settings::default().save_to(tmp.path()).is_err());
        assert!(path.is_dir());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn private_save_replaces_instead_of_truncating() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("config");
        let dir = root.join("disktree-cli");
        let path = dir.join("settings.json");
        let old = Settings::default();
        old.save_to(&root)?;
        assert_eq!(dir.metadata()?.mode() & 0o777, 0o700);
        let handle = File::open(&path)?;
        let new = Settings { mint: true, ..old };
        new.save_to(&root)?;
        assert_eq!(path.metadata()?.mode() & 0o777, 0o600);
        assert_eq!(Settings::load_from(&root)?, new);
        assert_eq!(serde_json::from_reader::<_, Settings>(handle)?, old);
        assert_eq!(fs::read_dir(dir)?.count(), 1);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn links_cannot_redirect_load_or_save() -> io::Result<()> {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("config");
        let dir = root.join("disktree-cli");
        let target = tmp.path().join("target");
        fs::create_dir(&target)?;
        let sentinel = target.join("settings.json");
        fs::write(&sentinel, "{}")?;
        let file = dir.join("settings.json");
        for (link, dest) in
            [(&root, &target), (&dir, &target), (&file, &sentinel)]
        {
            symlink(dest, link)?;
            assert!(Settings::load_from(&root).is_err());
            assert!(Settings::default().save_to(&root).is_err());
            assert!(link.is_symlink());
            fs::remove_file(link)?;
            if dest == target.as_path() {
                fs::create_dir(link)?;
            }
        }
        assert_eq!(fs::read_to_string(sentinel)?, "{}");
        assert_eq!(fs::read_dir(target)?.count(), 1);
        Ok(())
    }
}
