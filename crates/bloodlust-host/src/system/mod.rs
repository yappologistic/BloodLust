//! What the operating system does for us. Everything here may wait for it, so none of it is for
//! the thread that draws.

mod ending;
mod folders;
mod front;
mod keyring;
#[cfg(any(test, target_os = "macos"))]
mod one_entry;
mod origin;
mod power;
mod space;

use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use bloodlust_link::protocol::{HostCall, HostReply, TroubleKind};
use rune::login_item::{self, LoginItemOptions, LoginItemStatus};

pub use self::ending::{on_end, use_console};
pub use self::folders::Folders;
#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) use self::folders::config_dir;
#[cfg(windows)]
pub(crate) use self::folders::wide_text;
pub use self::front::{middle_of_screen, to_the_top};
pub(crate) use self::keyring::Keyring;
pub use self::origin::came_from;
use crate::trouble::{Result, disk, trouble};

/// The name that desktops know the app by.
pub const APP_ID: &str = "io.github.yappologistic.BloodLust";

/// Everything that is about neither the network, nor passwords, nor an open file.
pub(crate) fn call(call: HostCall) -> Result<HostReply> {
    match call {
        HostCall::Space { folder } => {
            let free = space::free(Path::new(&folder)).map_err(|error| disk(&error))?;
            Ok(HostReply::Space { free })
        }
        HostCall::Trash { path, length } => {
            trash(Path::new(&path), length).map(|()| HostReply::Done)
        }
        HostCall::Date { path, at } => {
            date(Path::new(&path), at).map_err(|error| disk(&error))?;
            Ok(HostReply::Done)
        }
        HostCall::Leave { after } => power::leave(after).map(|()| HostReply::Done),
        HostCall::Look { .. }
        | HostCall::ProbeMedia { .. }
        | HostCall::Text { .. }
        | HostCall::Bytes { .. }
        | HostCall::LookInside { .. }
        | HostCall::FindFiles { .. }
        | HostCall::Keep { .. }
        | HostCall::Recall { .. } => Err(trouble(TroubleKind::Unable, "that is for the host")),
    }
}

/// A file that is gone already is where it should be. What is not the file that is meant stays.
fn trash(path: &Path, length: u64) -> Result<()> {
    let there = match fs::symlink_metadata(path) {
        Ok(there) => there,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(disk(&error)),
    };
    if !there.is_file() || there.len() != length {
        return Err(trouble(TroubleKind::Changed, ""));
    }
    rune::trash_paths([path]).map_err(|error| trouble(TroubleKind::Unable, error))
}

fn date(path: &Path, at: i64) -> io::Result<()> {
    let since = Duration::from_millis(at.unsigned_abs());
    let time = if at < 0 {
        UNIX_EPOCH.checked_sub(since)
    } else {
        UNIX_EPOCH.checked_add(since)
    };
    let time = time.ok_or(io::ErrorKind::InvalidInput)?;
    File::options().write(true).open(path)?.set_modified(time)
}

fn login_item() -> LoginItemOptions {
    LoginItemOptions::new()
        .app_id(APP_ID)
        .display_name("BloodLust")
        .arg("--background")
}

/// Whether the system starts us when the person logs in.
pub fn starts_with_system() -> bool {
    login_item::status_with(&login_item()).is_enabled()
}

/// Asks the system to start us with `--background`, or not to any more. The answer is what holds
/// now: the person may have forbidden it in the settings of the system.
pub fn start_with_system(on: bool) -> std::result::Result<bool, String> {
    login_item::set_enabled_with(on, &login_item())
        .map(LoginItemStatus::is_enabled)
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use bloodlust_link::protocol::Trouble;

    use super::*;

    #[test]
    fn a_file_gets_its_date() {
        let path = std::env::temp_dir().join(format!("bloodlust-date-{}", std::process::id()));
        fs::write(&path, "x").unwrap();
        for at in [1_000_000_000_123, -5000] {
            let path = path.to_str().unwrap().to_owned();
            assert_eq!(
                call(HostCall::Date {
                    path: path.clone(),
                    at
                }),
                Ok(HostReply::Done)
            );
            let time = fs::metadata(&path).unwrap().modified().unwrap();
            let expected = UNIX_EPOCH + Duration::from_secs(10_000);
            let expected = if at < 0 {
                expected - Duration::from_secs(10_005)
            } else {
                UNIX_EPOCH + Duration::from_millis(at.unsigned_abs())
            };
            assert_eq!(time, expected);
        }
        fs::remove_file(&path).unwrap();
        let gone = HostCall::Date {
            path: path.to_str().unwrap().into(),
            at: 0,
        };
        assert!(matches!(
            call(gone),
            Err(Trouble {
                kind: TroubleKind::Disk,
                ..
            })
        ));
    }

    #[test]
    fn only_the_file_that_is_meant_goes_to_the_trash() {
        let folder = std::env::temp_dir().join(format!("bloodlust-trash-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let trash = |name: &str, length| {
            let path = folder.join(name).to_str().unwrap().to_owned();
            call(HostCall::Trash { path, length })
        };
        let stays = |name: &str, length| {
            assert_eq!(
                trash(name, length),
                Err(trouble(TroubleKind::Changed, "")),
                "{name}"
            );
            assert!(fs::symlink_metadata(folder.join(name)).is_ok(), "{name}");
        };
        fs::write(folder.join("longer"), "1234").unwrap();
        stays("longer", 3);
        fs::create_dir(folder.join("folder")).unwrap();
        let length = fs::metadata(folder.join("folder")).unwrap().len();
        stays("folder", length);
        #[cfg(unix)]
        {
            let link = folder.join("link");
            std::os::unix::fs::symlink(folder.join("longer"), &link).unwrap();
            stays("link", 4);
            stays("link", fs::symlink_metadata(&link).unwrap().len());
        }
        assert_eq!(trash("gone", 4), Ok(HostReply::Done));
        fs::remove_dir_all(&folder).unwrap();
    }
}
