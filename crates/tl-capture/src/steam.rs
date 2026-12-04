//! Reading a game's Steam build id (stored in recordings so a decoder can
//! pick the right layout after game updates). Shared by the game sources.

use std::path::PathBuf;

/// Build id of Steam app `app_id`, from `appmanifest_<id>.acf` in any Steam library.
#[cfg(windows)]
pub fn find_build_id(app_id: u32) -> Option<String> {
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
