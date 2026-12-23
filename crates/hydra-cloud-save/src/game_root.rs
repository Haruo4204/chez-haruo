//! A game's install root, from its executable: the program's own folder, or
//! the one above `bin` and the like. It never climbs further on a guess: the
//! root is what a move takes, and a parent can hold anything of the user's.

use std::path::Path;

const NESTED_EXECUTABLE_DIRS: &[&str] = &[
    "bin", "bin32", "bin64", "binaries", "content", "engine", "game", "retail", "runtime",
    "system", "win32", "win64", "wingdk", "x64", "x86",
];

const UNSAFE_ROOTS: &[&str] = &[
    "program files",
    "program files (x86)",
    "users",
    "windows",
    "system32",
    "appdata",
    "programdata",
    "steamapps",
    "common",
    "desktop",
    "documents",
    "downloads",
];

fn basename(dir: &str) -> String {
    Path::new(dir)
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn parent(dir: &str) -> String {
    crate::paths::dirname(dir)
}

/// A drive, a folder directly on one, or a folder shared by many things.
fn is_unsafe(dir: &str) -> bool {
    if UNSAFE_ROOTS.contains(&basename(dir).as_str()) {
        return true;
    }
    match Path::new(dir).parent() {
        None => true,
        Some(p) => p.parent().is_none(),
    }
}

pub fn find_game_root_from_exe(exe_path: &str) -> Option<String> {
    let mut root = parent(exe_path);
    if is_unsafe(&root) {
        return None;
    }
    let mut left_binaries = false;
    while NESTED_EXECUTABLE_DIRS.contains(&basename(&root).as_str()) {
        let up = parent(&root);
        if up == root || is_unsafe(&up) {
            break;
        }
        left_binaries |= basename(&root) == "binaries";
        root = up;
    }
    // Unreal: Foo\Engine beside Foo\Project\Binaries\Win64\foo.exe
    let up = parent(&root);
    if left_binaries && !is_unsafe(&up) && Path::new(&up).join("Engine").join("Binaries").is_dir() {
        root = up;
    }
    Some(root)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn root(path: &str) -> Option<String> {
        find_game_root_from_exe(path)
    }

    #[test]
    fn leaves_the_folders_programs_are_put_in() {
        let foo = Some(r"D:\Games\Foo".to_string());
        assert_eq!(root(r"D:\Games\Foo\foo.exe"), foo);
        assert_eq!(root(r"D:\Games\Foo\bin\x64\foo.exe"), foo);
        assert_eq!(root(r"D:\foo.exe"), None);
    }

    #[test]
    fn never_takes_a_parent_with_other_files() {
        let base = std::env::temp_dir().join(format!("game-root-{}", std::process::id()));
        for folder in [
            r"Media\Foo",
            r"Media\Music",
            r"Media\Videos",
            r"Media\Sound",
        ] {
            std::fs::create_dir_all(base.join(folder)).unwrap();
        }
        std::fs::write(base.join(r"Media\tool.exe"), "").unwrap();
        let game = base.join(r"Media\Foo");
        let found = root(&game.join("foo.exe").to_string_lossy());
        // Unreal's two folders belong together
        std::fs::create_dir_all(base.join(r"Bar\Engine\Binaries")).unwrap();
        let unreal = root(
            &base
                .join(r"Bar\Bar\Binaries\Win64\bar.exe")
                .to_string_lossy(),
        );
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(found.as_deref(), game.to_str());
        assert_eq!(unreal.as_deref(), base.join("Bar").to_str());
    }
}
