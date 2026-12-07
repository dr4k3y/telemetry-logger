//! Reading a game's Steam build id (stored in recordings so a decoder can
//! pick the right layout after game updates). Shared by the game sources.

use std::path::PathBuf;

use tl_format::meta;

/// Steam build id of a game, looked up once (the lookup reads files).
#[derive(Debug, Default)]
pub struct BuildId(Option<Option<String>>);

impl BuildId {
    /// Look the build id up, unless that was done already.
    #[cfg(windows)]
    pub fn lookup(&mut self, app_id: u32) {
        if self.0.is_none() {
            self.0 = Some(find_build_id(app_id));
        }
    }

    /// The build id, if it was found.
    pub fn get(&self) -> Option<&str> {
        self.0.as_ref()?.as_deref()
    }
}

/// The GAME and LAYOUT metadata entries.
pub fn game_meta(game: &str, layout: &str) -> Vec<(String, String)> {
    vec![
        (meta::GAME.to_string(), game.to_string()),
        (meta::LAYOUT.to_string(), layout.to_string()),
    ]
}

/// Add the GAME_BUILD entry when the build id is known.
pub fn push_build(meta_entries: &mut Vec<(String, String)>, build: &BuildId) {
    if let Some(build) = build.get() {
        meta_entries.push((meta::GAME_BUILD.to_string(), build.to_string()));
    }
}

/// Build id of Steam app `app_id`, from `appmanifest_<id>.acf` in any Steam library.
#[cfg(windows)]
pub(crate) fn find_build_id(app_id: u32) -> Option<String> {
    let steam = PathBuf::from(tl_win::registry::read_hkcu_string(
        r"Software\Valve\Steam",
        "SteamPath",
    )?);
    let mut libraries = vec![steam.clone()];
    if let Ok(vdf) = std::fs::read_to_string(steam.join("steamapps").join("libraryfolders.vdf")) {
        libraries.extend(vdf_values(&vdf, "path").map(PathBuf::from));
    }
    libraries.iter().find_map(|lib| {
        let manifest = lib
            .join("steamapps")
            .join(format!("appmanifest_{app_id}.acf"));
        let text = std::fs::read_to_string(manifest).ok()?;
        vdf_values(&text, "buildid").next()
    })
}

/// Values of `"key" "value"` lines in a Valve KeyValues (VDF/ACF) text.
pub fn vdf_values<'a>(text: &'a str, key: &'a str) -> impl Iterator<Item = String> + 'a {
    text.lines().filter_map(move |line| {
        // `\t"key"\t\t"value"` splits into ["\t", key, "\t\t", value, ""].
        let parts: Vec<&str> = line.split('"').collect();
        (parts.len() >= 5 && parts[1] == key).then(|| parts[3].replace("\\\\", "\\"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_id_default_is_unknown() {
        let build = BuildId::default();
        assert_eq!(build.get(), None);
        let mut meta_entries = game_meta("acr", "acr-layout");
        push_build(&mut meta_entries, &build);
        assert_eq!(meta_entries.len(), 2, "no GAME_BUILD without a build id");
    }

    #[test]
    fn meta_entries_in_order() {
        let build = BuildId(Some(Some("26756580".to_string())));
        assert_eq!(build.get(), Some("26756580"));
        let mut meta_entries = game_meta("lmu", "lmu-layout");
        push_build(&mut meta_entries, &build);
        assert_eq!(
            meta_entries,
            [
                (meta::GAME.to_string(), "lmu".to_string()),
                (meta::LAYOUT.to_string(), "lmu-layout".to_string()),
                (meta::GAME_BUILD.to_string(), "26756580".to_string()),
            ]
        );
    }

    #[test]
    fn parses_manifest_and_library_folders() {
        let acf = "\"AppState\"\n{\n\t\"appid\"\t\t\"3917090\"\n\t\"buildid\"\t\t\"26756580\"\n}\n";
        assert_eq!(vdf_values(acf, "buildid").collect::<Vec<_>>(), ["26756580"]);

        let vdf = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"C:\\\\Program Files (x86)\\\\Steam\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\SteamLibrary\"\n\t}\n}\n";
        assert_eq!(
            vdf_values(vdf, "path").collect::<Vec<_>>(),
            [r"C:\Program Files (x86)\Steam", r"D:\SteamLibrary"]
        );
    }
}
