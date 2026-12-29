//! Settings → *Start at login*: an XDG autostart entry of this user (`~/.config/autostart`), which starts the app in the
//! tray, locked, with no window (`--hidden`, main.rs). The entry is the setting: one the person or their desktop removed
//! or turned off is off.

use gtk::glib;
use std::io::{Error, Result};
use std::path::{Path, PathBuf};

pub const FLAG: &str = "hidden";
const GROUP: &str = "Desktop Entry";

/// Not in Flatpak, which doesn't see the entry the Background portal would make, so couldn't tell whether it's still
/// there; nor in a snap, whose ~/.config isn't the desktop's.
pub fn offered() -> bool {
    std::env::var_os("FLATPAK_ID").is_none() && !crate::store::in_snap()
}

fn file() -> PathBuf {
    crate::store::xdg("XDG_CONFIG_HOME", ".config").join("autostart").join(format!("{}.desktop", crate::APP_ID))
}

/// What starts this app: its AppImage, else what PATH has from the folder it runs in (on NixOS a link that outlives an
/// update, to the wrapper around the executable), else its executable.
pub fn me() -> Option<String> {
    if let Some(image) = std::env::var_os("APPIMAGE") {
        return image.into_string().ok();
    }
    let exe = std::env::current_exe().ok()?;
    let near = |p: &PathBuf| p.canonicalize().is_ok_and(|p| p.parent() == exe.parent());
    let named = std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join("plaintext-desktop")).find(|p| p.is_absolute() && p.is_file()).filter(near);
    // Replaced by an update while it runs, as Linux tells it.
    named.unwrap_or(exe).to_str().map(|p| p.trim_end_matches(" (deleted)").to_string())
}

/// The command as a desktop entry has it: a path with anything unusual in it in quotes.
fn exec(path: &str) -> String {
    if path.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+".contains(c)) {
        return format!("{path} --{FLAG}");
    }
    let mut quoted = String::new();
    for c in path.chars() {
        match c {
            '"' | '`' | '$' | '\\' => quoted.extend(['\\', c]),
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    format!("\"{quoted}\" --{FLAG}")
}

fn read(file: &Path) -> Option<glib::KeyFile> {
    let k = glib::KeyFile::new();
    k.load_from_file(file, glib::KeyFileFlags::NONE).ok().map(|_| k)
}

/// The entry is there, not turned off by the desktop's own settings (KDE and GNOME each mark it their way), and starts
/// the app hidden: one the person made that opens the window isn't this setting.
fn is_on(file: &Path) -> bool {
    read(file).is_some_and(|k| {
        let hides = k.string(GROUP, "Exec").is_ok_and(|e| e.split(' ').any(|a| a == format!("--{FLAG}")));
        hides && !k.boolean(GROUP, "Hidden").unwrap_or(false) && k.boolean(GROUP, "X-GNOME-Autostart-enabled").unwrap_or(true)
    })
}

fn write(file: &Path, me: &str) -> Result<()> {
    let k = glib::KeyFile::new();
    // TryExec: nothing starts, and nothing complains, once the app is gone.
    for (key, value) in [("Type", "Application"), ("Name", "Plaintext"), ("Icon", crate::APP_ID), ("Exec", &exec(me)), ("TryExec", me)] {
        k.set_string(GROUP, key, value);
    }
    std::fs::create_dir_all(file.parent().expect("a folder"))?;
    k.save_to_file(file).map_err(Error::other)
}

pub fn on() -> bool {
    is_on(&file())
}

pub fn set(on: bool) -> Result<()> {
    if on { write(&file(), &me().ok_or_else(|| Error::from(std::io::ErrorKind::NotFound))?) } else { std::fs::remove_file(file()) }
}

/// The app may have moved since, as an AppImage does with each version. An entry the person changed stays theirs.
pub fn refresh() {
    if let (true, true, Some(me)) = (offered(), on(), me()) {
        moved(&file(), &me);
    }
}

fn moved(file: &Path, me: &str) {
    let Some(k) = read(file) else { return };
    let (Ok(was), Ok(command)) = (k.string(GROUP, "TryExec"), k.string(GROUP, "Exec")) else { return };
    if was != me && command == exec(&was) {
        let _ = write(file, me);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_entry_is_the_setting() {
        let dir = std::env::temp_dir().join(format!("plaintext-autostart-{}", std::process::id()));
        let file = dir.join("autostart/x.desktop");
        let command = || read(&file).unwrap().string(GROUP, "Exec").unwrap().to_string();
        assert!(!is_on(&file));
        write(&file, "/opt/Plaintext-0.1.31.AppImage").unwrap();
        assert!(is_on(&file));
        moved(&file, "/home/me/My Apps/100% $new.AppImage");
        assert_eq!(command(), r#""/home/me/My Apps/100%% \$new.AppImage" --hidden"#);
        assert_eq!(glib::shell_parse_argv(command()).unwrap()[0], "/home/me/My Apps/100%% $new.AppImage");
        assert!(is_on(&file));
        // Turned off in the desktop's settings.
        let text = std::fs::read_to_string(&file).unwrap();
        for off in ["Hidden=true", "X-GNOME-Autostart-enabled=false"] {
            std::fs::write(&file, format!("{text}{off}\n")).unwrap();
            assert!(!is_on(&file), "{off}");
        }
        // The person's own: with their own command it stays, and one that opens the window isn't the setting.
        std::fs::write(&file, "[Desktop Entry]\nTryExec=/opt/old\nExec=env A=1 /opt/old --hidden\n").unwrap();
        moved(&file, "/opt/new");
        assert_eq!(command(), "env A=1 /opt/old --hidden");
        assert!(is_on(&file));
        std::fs::write(&file, "[Desktop Entry]\nExec=/opt/old\n").unwrap();
        assert!(!is_on(&file));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
