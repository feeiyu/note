//! A file always describes a pair. Only the catalog owns names; the palettes
//! copied by painters contain no strings or references to user files.
use crate::{Theme, ThemeOverride, ThemeOverrides};
use serde::Deserialize;
use std::{fs, path::Path, sync::LazyLock};

#[derive(Deserialize)]
struct ThemeFile {
    name: String,
    light: ThemeOverride,
    dark: ThemeOverride,
}

#[derive(Clone)]
pub(crate) struct Family {
    pub name: String,
    pub light: Theme,
    pub dark: Theme,
}

impl Family {
    fn parse(json: &str, base: Option<&Family>) -> Result<Self, String> {
        let file: ThemeFile = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let name = file.name.trim();
        if name.is_empty() || name.chars().any(char::is_control) {
            return Err("invalid theme name".into());
        }
        file.light.validate()?;
        file.dark.validate()?;
        let mut light = base.map(|pair| pair.light).unwrap_or_default();
        let mut dark = base.map(|pair| pair.dark).unwrap_or_default();
        dark.is_dark = true;
        file.light.apply(&mut light);
        file.dark.apply(&mut dark);
        Ok(Self {
            name: name.to_owned(),
            light,
            dark,
        })
    }

    pub fn variant_name(&self, dark: bool) -> String {
        format!("{} {}", self.name, if dark { "Dark" } else { "Light" })
    }

    pub fn overridden(&self, overrides: &ThemeOverrides) -> Self {
        let mut pair = self.clone();
        for palette in [&mut pair.light, &mut pair.dark] {
            if let Some(style) = overrides.get(&self.variant_name(palette.is_dark)) {
                style.apply(palette);
            }
        }
        pair
    }
}

pub(crate) static BUILTINS: LazyLock<[Family; 3]> = LazyLock::new(|| {
    let one = Family::parse(include_str!("../../../assets/themes/one.json"), None)
        .expect("invalid built-in One theme");
    let ayu = Family::parse(include_str!("../../../assets/themes/ayu.json"), Some(&one))
        .expect("invalid built-in Ayu theme");
    let gruvbox = Family::parse(
        include_str!("../../../assets/themes/gruvbox.json"),
        Some(&one),
    )
    .expect("invalid built-in Gruvbox theme");
    [one, ayu, gruvbox]
});

pub static LIGHT: LazyLock<Theme> = LazyLock::new(|| BUILTINS[0].light);
pub static DARK: LazyLock<Theme> = LazyLock::new(|| BUILTINS[0].dark);

pub(crate) fn catalog(directory: Option<&Path>) -> Vec<Family> {
    let mut families = BUILTINS.to_vec();
    let Some(directory) = directory else {
        return families;
    };
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound {
                eprintln!("{}: {error}", directory.display());
            }
            return families;
        }
    };
    let mut paths: Vec<_> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
                && path.is_file()
        })
        .collect();
    // Built-ins win; for duplicate user names the first file wins consistently.
    paths.sort();
    for path in paths {
        let result = fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|json| Family::parse(&json, Some(&BUILTINS[0])));
        match result {
            Ok(pair) if families.iter().any(|family| family.name == pair.name) => {
                eprintln!("{}: duplicate theme {}", path.display(), pair.name);
            }
            Ok(pair) => families.push(pair),
            Err(error) => eprintln!("{}: {error}", path.display()),
        }
    }
    families
}
