//! What the desktop does with a file: choosing a program to open it with
//! (xdg-desktop-portal), the file manager's properties dialog
//! (`org.freedesktop.FileManager1`), renaming, the trash (freedesktop trash
//! spec) and deleting. All of it blocks; call it off the UI thread.

use std::{
    collections::HashMap,
    ffi::OsStr,
    fs::File,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use zbus::{Connection, Fd, Variant, block_on, fdo::DBusProxy};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const FILE_MANAGER: &str = "org.freedesktop.FileManager1";

/// What this desktop offers, found out once in the background.
#[derive(Clone, Copy, Default, Debug)]
pub struct Offers {
    /// A program chooser ("Open with …").
    pub open_with: bool,
    /// A file manager that shows properties.
    pub properties: bool,
}

static OFFERS: OnceLock<Offers> = OnceLock::new();

/// Looks for the portal and the file manager, without blocking the caller.
pub fn init() {
    std::thread::Builder::new()
        .name("anything-desktop".into())
        .spawn(|| {
            OFFERS.set(block_on(find_offers()).unwrap_or_default()).ok();
        })
        .ok();
}

async fn find_offers() -> zbus::Result<Offers> {
    let bus = Connection::session().await?;
    let dbus = DBusProxy::new(&bus).await?;
    // Both are started on demand, so ask what can be activated too.
    let names = dbus.list_activatable_names().await.unwrap_or_default();
    let there = async |name: &str| {
        names.iter().any(|n| n.as_str() == name)
            || match name.try_into() {
                Ok(n) => dbus.name_has_owner(n).await.unwrap_or(false),
                Err(_) => false,
            }
    };
    Ok(Offers { open_with: there(PORTAL).await, properties: there(FILE_MANAGER).await })
}

pub fn offers() -> Offers {
    OFFERS.get().copied().unwrap_or_default()
}

/// `file:///…` with every byte that needs it escaped.
pub fn file_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for &byte in path.as_os_str().as_encoded_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
            uri.push(byte as char);
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri
}

/// Calls a method on the session bus and waits for its reply.
fn call<B>(name: &str, path: &str, interface: &str, method: &str, body: &B) -> Result<(), String>
where
    B: serde::Serialize + zbus::DynamicType,
{
    block_on(async {
        Connection::session().await?.call_method(Some(name), path, Some(interface), method, body).await
    })
    .map(drop)
    .map_err(|e| e.to_string())
}

/// Lets the user pick the program to open `path` with. `window` is the X11
/// window the chooser belongs to, if known.
pub fn open_with(path: &Path, window: Option<u32>) -> Result<(), String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let parent = window.map_or_else(String::new, |id| format!("x11:{id:x}"));
    let options: HashMap<&str, Variant> = HashMap::from([("ask", Variant::from(true))]);
    call(
        PORTAL,
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.OpenURI",
        "OpenFile",
        &(parent, Fd::from(&file), options),
    )
}

/// The file manager's properties dialog for `path`.
pub fn show_properties(path: &Path) -> Result<(), String> {
    call(
        FILE_MANAGER,
        "/org/freedesktop/FileManager1",
        FILE_MANAGER,
        "ShowItemProperties",
        &(vec![file_uri(path)], ""),
    )
}

/// Moves `path` to the trash.
pub fn trash(path: &Path) -> Result<(), String> {
    trash::delete(path).map_err(|e| e.to_string())
}

/// Brings `path` back from the trash: the item deleted last from there.
pub fn untrash(path: &Path) -> Result<(), String> {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err("no such item".into());
    };
    let items = trash::os_limited::list().map_err(|e| e.to_string())?;
    let item = items
        .into_iter()
        .filter(|item| item.original_parent == parent && item.name == name)
        .max_by_key(|item| item.time_deleted)
        .ok_or_else(|| "not in the trash any more".to_owned())?;
    trash::os_limited::restore_all([item]).map_err(|e| e.to_string())
}

/// Deletes `path` for good; a folder with everything in it. A link is
/// removed itself, never what it points to.
pub fn delete(path: &Path) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    let result = if meta.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
    result.map_err(|e| e.to_string())
}

/// Why something could not be renamed.
#[derive(Debug, PartialEq, Eq)]
pub enum RenameError {
    /// Not a possible file name: empty, `.`, `..`, or with a `/`.
    Invalid,
    /// The folder already has something of that name.
    Taken,
    Other(String),
}

/// Gives `path` another name in the same folder and returns the new path.
/// Never replaces anything that is already there.
pub fn rename(path: &Path, name: &OsStr) -> Result<PathBuf, RenameError> {
    use rustix::{fs::{CWD, RenameFlags, renameat_with}, io::Errno};
    use std::os::unix::{ffi::OsStrExt as _, fs::MetadataExt as _};

    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes == b"." || bytes == b".." || bytes.iter().any(|b| matches!(b, b'/' | 0)) {
        return Err(RenameError::Invalid);
    }
    let other = |e: std::io::Error| RenameError::Other(e.to_string());
    let new = path.with_file_name(name);
    match renameat_with(CWD, path, CWD, &new, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(new),
        Err(Errno::EXIST) => {
            // On a file system that ignores case (USB sticks), "a" is in the
            // way of "A" although it is the same file.
            let same = |a: &std::fs::Metadata, b: &std::fs::Metadata| (a.dev(), a.ino()) == (b.dev(), b.ino());
            let only_case = path.file_name().is_some_and(|old| {
                old.to_string_lossy().to_lowercase() == name.to_string_lossy().to_lowercase()
            });
            match (std::fs::symlink_metadata(path), std::fs::symlink_metadata(&new)) {
                (Ok(a), Ok(b)) if only_case && same(&a, &b) && (a.is_dir() || a.nlink() == 1) => {
                    std::fs::rename(path, &new).map(|()| new).map_err(other)
                }
                _ => Err(RenameError::Taken),
            }
        }
        // Some network file systems cannot rule out replacing by themselves.
        Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => match std::fs::symlink_metadata(&new) {
            Ok(_) => Err(RenameError::Taken),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::rename(path, &new).map(|()| new).map_err(other)
            }
            Err(e) => Err(other(e)),
        },
        Err(e) => Err(other(e.into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renames_without_replacing() {
        let dir = std::env::temp_dir().join(format!("anything-rename-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("folder/inner")).unwrap();
        let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(&b, b"b").unwrap();
        std::os::unix::fs::symlink(dir.join("nowhere"), dir.join("broken")).unwrap();

        assert_eq!(rename(&a, OsStr::new("b.txt")), Err(RenameError::Taken));
        assert_eq!(rename(&a, OsStr::new("broken")), Err(RenameError::Taken));
        assert_eq!(rename(&a, OsStr::new("folder")), Err(RenameError::Taken));
        assert_eq!(std::fs::read(&b).unwrap(), b"b");
        for name in ["", ".", "..", "folder/a.txt", "/tmp/a.txt", "a\0b"] {
            assert_eq!(rename(&a, OsStr::new(name)), Err(RenameError::Invalid), "{name:?}");
        }
        assert_eq!(std::fs::read(&a).unwrap(), b"a");

        assert_eq!(rename(&a, OsStr::new("Größe 1.txt")), Ok(dir.join("Größe 1.txt")));
        assert_eq!(rename(&dir.join("folder"), OsStr::new("Folder")), Ok(dir.join("Folder")));
        assert!(!a.exists() && dir.join("Folder/inner").is_dir());
        // A link is renamed itself.
        assert_eq!(rename(&dir.join("broken"), OsStr::new("link")), Ok(dir.join("link")));
        assert!(matches!(rename(&a, OsStr::new("c")), Err(RenameError::Other(_))));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn deletes_links_not_their_target() {
        let dir = std::env::temp_dir().join(format!("anything-delete-{}", std::process::id()));
        let target = dir.join("target");
        std::fs::create_dir_all(target.join("inner")).unwrap();
        std::fs::write(target.join("inner/file"), b"x").unwrap();
        let link = dir.join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        delete(&link).unwrap();
        assert!(!link.exists() && target.join("inner/file").exists());
        delete(&target).unwrap();
        assert!(!target.exists());
        assert!(delete(&target).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(file_uri(Path::new("/a b/ü")), "file:///a%20b/%C3%BC");
    }
}
