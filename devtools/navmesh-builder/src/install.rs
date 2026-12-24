use crate::{archive::Result, profile_path, ASSETS};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

pub fn prompt(message: &str) -> Result<String> {
    eprint!("{message}");
    io::stderr().flush()?;
    let mut line = String::new();
    if io::stdin().read_line(&mut line)? == 0 {
        return Err("no input. For unattended builds specify --game-dir and --yes".into());
    }
    Ok(line.trim().to_owned())
}

#[cfg(any(windows, test))]
fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let rest = line
        .trim()
        .strip_prefix('"')?
        .strip_prefix(key)?
        .strip_prefix('"')?;
    rest.trim().strip_prefix('"')?.strip_suffix('"')
}

#[cfg(any(windows, test))]
fn steam_games(root: &Path) -> Vec<PathBuf> {
    let folders = fs::read_to_string(root.join("steamapps/libraryfolders.vdf")).unwrap_or_default();
    let libraries = folders
        .lines()
        .filter_map(|line| field(line, "path"))
        .map(|path| PathBuf::from(path.replace(r"\\", r"\")))
        .filter(|p| p.is_absolute());
    std::iter::once(root.to_owned())
        .chain(libraries)
        .filter_map(|library| {
            let apps = library.join("steamapps");
            let manifest = fs::read_to_string(apps.join("appmanifest_808290.acf")).ok()?;
            if manifest.lines().find_map(|s| field(s, "appid"))? != "808290" {
                return None;
            }
            let dir = manifest.lines().find_map(|s| field(s, "installdir"))?;
            if Path::new(dir).file_name()? != dir {
                return None;
            }
            Some(apps.join("common").join(dir))
        })
        .collect()
}

#[cfg(windows)]
fn candidates() -> Vec<(&'static str, PathBuf)> {
    use winreg::{enums::*, RegKey};
    let mut roots = Vec::new();
    let mut games = Vec::new();
    for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let hive = RegKey::predef(hive);
        for view in [KEY_WOW64_32KEY, KEY_WOW64_64KEY] {
            if let Ok(key) = hive.open_subkey_with_flags(r"Software\Valve\Steam", KEY_READ | view) {
                for value in ["SteamPath", "InstallPath"] {
                    if let Ok(dir) = key.get_value::<String, _>(value) {
                        roots.push(PathBuf::from(dir));
                    }
                }
            }
            let Ok(uninstall) = hive.open_subkey_with_flags(
                r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
                KEY_READ | view,
            ) else {
                continue;
            };
            for name in uninstall.enum_keys().flatten() {
                let Ok(key) = uninstall.open_subkey_with_flags(name, KEY_READ | view) else {
                    continue;
                };
                let value = |k: &str| key.get_value::<String, _>(k).unwrap_or_default();
                if value("DisplayName")
                    .trim()
                    .eq_ignore_ascii_case("Runes of Magic")
                    && value("Publisher")
                        .to_ascii_lowercase()
                        .contains("gameforge")
                {
                    games.push((
                        "Gameforge",
                        PathBuf::from(value("InstallLocation").trim_matches('"')),
                    ));
                }
            }
        }
    }
    for var in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(programs) = std::env::var_os(var) {
            roots.push(PathBuf::from(programs).join("Steam"));
        }
    }
    roots.sort();
    roots.dedup();
    for root in roots.into_iter().filter(|p| p.is_absolute()) {
        games.extend(steam_games(&root).into_iter().map(|game| ("Steam", game)));
    }
    games
}

fn validate(path: &Path, all_maps: bool) -> Result<PathBuf> {
    let game = path
        .canonicalize()
        .map_err(|e| format!("Cannot open {} ({e}). Check --game-dir.", path.display()))?;
    for asset in ASSETS
        .iter()
        .map(|a| a.0)
        .chain(all_maps.then_some("fdb/data.fdb"))
    {
        if !game.join(asset).is_file() {
            return Err(format!("Missing {asset} in {}. Select the game folder containing Client.exe with --game-dir or repair the installation.",profile_path(&game)).into());
        }
    }
    Ok(game)
}

pub fn select(explicit: Option<PathBuf>, all_maps: bool, yes: bool) -> Result<PathBuf> {
    if let Some(dir) = explicit {
        return validate(&dir, all_maps);
    }
    #[cfg(windows)]
    let candidates = candidates();
    #[cfg(not(windows))]
    let candidates: Vec<(&str, PathBuf)> = vec![];
    let mut games = Vec::new();
    for (label, path) in candidates {
        if !path.is_absolute() || !path.join("Client.exe").is_file() {
            continue;
        }
        if let Ok(dir) = validate(&path, all_maps) {
            if !games.iter().any(|(_, old): &(&str, PathBuf)| {
                old.as_os_str().eq_ignore_ascii_case(dir.as_os_str())
            }) {
                games.push((label, dir));
            }
        }
    }
    if games.len() == 1 {
        return Ok(games.remove(0).1);
    }
    if games.is_empty() {
        eprintln!("No complete Runes of Magic installation detected.");
    } else {
        for (i, (label, path)) in games.iter().enumerate() {
            eprintln!("  {}. {label} - {}", i + 1, profile_path(path));
        }
    }
    if yes {
        return Err("specify the installation using --game-dir".into());
    }
    let answer = prompt(if games.is_empty() {
        "Enter the folder containing Client.exe: "
    } else {
        "Choose an installation number or enter a game folder: "
    })?;
    if let Ok(index) = answer.parse::<usize>() {
        if index == 0 || index > games.len() {
            return Err("invalid installation number".into());
        }
        return Ok(games.remove(index - 1).1);
    }
    if answer.is_empty() {
        return Err("cancelled".into());
    }
    validate(Path::new(answer.trim_matches('"')), all_maps)
}

pub fn check_space(parent: &Path, all_maps: bool) -> Result<()> {
    let volume = parent
        .ancestors()
        .find(|p| p.exists())
        .ok_or("cannot find the output drive. Check --output")?;
    let bytes = fs2::available_space(&fs::canonicalize(volume)?)?;
    eprintln!("Free space on output drive: {:.1} GB", bytes as f64 / 1e9);
    require_space(bytes, all_maps)
}

fn require_space(bytes: u64, all_maps: bool) -> Result<()> {
    let required = if all_maps {
        70_000_000_000
    } else {
        600_000_000
    };
    if bytes < required {
        return Err(format!(
            "Need at least {} MB free. Free space or select another drive with --output{}.",
            required / 1_000_000,
            if all_maps { " or use --regional" } else { "" }
        )
        .into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn space_thresholds() {
        assert!(require_space(69_999_999_999, true).is_err());
        assert!(require_space(70_000_000_000, true).is_ok());
        assert!(require_space(599_999_999, false).is_err());
        assert!(require_space(600_000_000, false).is_ok());
    }
    #[test]
    fn secondary_steam_library() {
        let root = std::env::temp_dir().join(format!("rombot-library-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let library = root.join("Second Library");
        let apps = library.join("steamapps");
        fs::create_dir_all(&apps).unwrap();
        fs::create_dir(root.join("steamapps")).unwrap();
        fs::write(
            root.join("steamapps/libraryfolders.vdf"),
            format!(
                "  \"path\"\t\"{}\"\n",
                library.display().to_string().replace('\\', r"\\")
            ),
        )
        .unwrap();
        let file = apps.join("appmanifest_808290.acf");
        let manifest = |name: &str| format!("\"appid\" \"808290\"\n\"installdir\" \"{name}\"");
        fs::write(&file, manifest("Runes of Magic")).unwrap();
        assert_eq!(steam_games(&root), vec![apps.join("common/Runes of Magic")]);
        fs::write(file, manifest("../other")).unwrap();
        assert!(steam_games(&root).is_empty());
        fs::remove_dir_all(root).unwrap();
    }
}
