//! How Anything is installed, and where its parts are then.

use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// Where one installation keeps its programs and the service's unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Paths {
    pub app: &'static str,
    pub cli: &'static str,
    pub service: &'static str,
    pub unit: &'static str,
}

/// The Debian package.
pub const DEB: Paths = Paths {
    app: "/usr/bin/anything",
    cli: "/usr/bin/any",
    service: "/usr/libexec/anything/anythingd",
    unit: "/usr/lib/systemd/system/anythingd.service",
};

/// Installed from the settings ("Install for all users", the service
/// buttons) or by an update of such an installation.
pub const LOCAL: Paths = Paths {
    app: "/usr/local/bin/anything",
    cli: "/usr/local/bin/any",
    service: "/usr/local/libexec/anything/anythingd",
    unit: "/etc/systemd/system/anythingd.service",
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Install {
    /// From the Debian package; apt owns the files.
    Deb,
    /// Under `/usr/local`.
    Local,
    /// An AppImage; its file is where it was put.
    AppImage(PathBuf),
    /// Run from where it was built.
    Build,
}

impl Install {
    /// How the running program is installed. Found out on the first call and
    /// kept: once an update has replaced the program, its path reads
    /// "/usr/bin/anything (deleted)" and no longer says where it came from.
    pub fn current() -> Self {
        static CURRENT: OnceLock<Install> = OnceLock::new();
        CURRENT.get_or_init(Self::detect).clone()
    }

    fn detect() -> Self {
        let exe = std::env::current_exe().and_then(|e| e.canonicalize()).unwrap_or_default();
        let path = |name| std::env::var_os(name).map(PathBuf::from);
        let image = path("APPIMAGE").filter(|p| p.is_file());
        let dir = path("APPDIR").and_then(|d| d.canonicalize().ok());
        Self::from_env(&exe, image, dir.as_deref())
    }

    /// `APPIMAGE` and `APPDIR` are inherited by everything an AppImage
    /// starts, such as the shell in an editor's terminal. They are about this
    /// program only if it runs from inside that `APPDIR`; otherwise `image` is
    /// somebody else's file, and an update would overwrite it.
    fn from_env(exe: &Path, image: Option<PathBuf>, dir: Option<&Path>) -> Self {
        match (Self::of(exe), image, dir) {
            (Install::Build, Some(image), Some(dir)) if exe.starts_with(dir.join("usr/bin")) => Install::AppImage(image),
            (install, ..) => install,
        }
    }

    fn of(exe: &Path) -> Self {
        let is = |paths: &Paths| [paths.app, paths.cli, paths.service].iter().any(|p| exe == Path::new(p));
        if is(&DEB) {
            Install::Deb
        } else if is(&LOCAL) {
            Install::Local
        } else {
            Install::Build
        }
    }

    /// The app to start after an update.
    pub fn app(&self) -> Option<PathBuf> {
        match self {
            Install::Deb => Some(DEB.app.into()),
            Install::Local => Some(LOCAL.app.into()),
            Install::AppImage(image) => Some(image.clone()),
            Install::Build => None,
        }
    }
}

/// Where the service is installed: from the package if it is there.
pub fn service_paths() -> &'static Paths {
    if Path::new(DEB.service).exists() { &DEB } else { &LOCAL }
}

/// `@SERVICE@` and `@APP@` in a packaging template, for `paths`.
pub fn fill(template: &str, paths: &Paths) -> String {
    template.replace("@SERVICE@", paths.service).replace("@APP@", paths.app)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_other_appimages_alone() {
        let image = || Some(PathBuf::from("/home/me/apps/Editor.AppImage"));
        let dir = Some(Path::new("/tmp/.mount_EditorAbCdEf"));
        let from = |exe: &str, dir| Install::from_env(Path::new(exe), image(), dir);
        // Started from the terminal of an editor that is an AppImage.
        assert_eq!(from("/usr/bin/anything", dir), Install::Deb);
        assert_eq!(from("/usr/local/bin/anything", dir), Install::Local);
        assert_eq!(from("/home/me/anything/target/release/anything", dir), Install::Build);
        assert_eq!(from("/tmp/.mount_AnythiGhIjKl/usr/bin/anything", dir), Install::Build);
        assert_eq!(from("/usr/bin/anything", Some(Path::new("/"))), Install::Deb);
        assert_eq!(from("/tmp/.mount_EditorAbCdEf/usr/bin/anything", None), Install::Build);
        // Its own AppImage.
        assert_eq!(from("/tmp/.mount_EditorAbCdEf/usr/bin/anything", dir), Install::AppImage(image().unwrap()));
    }

    #[test]
    fn knows_where_it_runs() {
        assert_eq!(Install::of(Path::new("/usr/bin/anything")), Install::Deb);
        assert_eq!(Install::of(Path::new("/usr/libexec/anything/anythingd")), Install::Deb);
        assert_eq!(Install::of(Path::new("/usr/local/bin/any")), Install::Local);
        assert_eq!(Install::of(Path::new("/home/me/anything/target/release/anything")), Install::Build);
        assert_eq!(fill("ExecStart=@SERVICE@\nExec=@APP@ --show", &DEB), "ExecStart=/usr/libexec/anything/anythingd\nExec=/usr/bin/anything --show");
    }
}
