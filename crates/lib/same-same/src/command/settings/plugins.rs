//! The module file of a Prettier plugin, which Prettier loads from a
//! settings file in the run's folder only by its absolute path: a path from
//! the folder that names it, or an npm package in `node_modules` at the
//! project's root or a folder above it, by its `exports` or its `main`.

use std::{
    fs,
    path::{Path, PathBuf},
};

use super::Value;

/// A plugin that resolved: its module file and its package's version.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Found {
    pub module: PathBuf,
    pub version: Option<String>,
}

// sokf-implements: NORM-11_AC-7
// sokf-implements: NORM-11_AC-15
/// The module file of the plugin `name`: a path from `from` where it starts
/// with `./`, `../` or is absolute, and else a package of `node_modules` in
/// `from` or a folder above it, or else in `root` or a folder above it; or
/// why it isn't found.
pub(crate) fn resolve(name: &str, from: &Path, root: &Path) -> Result<Found, String> {
    let missing = || {
        format!(
            "the plugin `{name}` isn't found: a package is looked up in `node_modules` from the project's root, and a path from the folder that names it"
        )
    };
    let path = Path::new(name);
    if path.is_absolute() || super::references::is_relative(name) {
        let path = from.join(path);
        return if path.is_file() {
            Ok(Found {
                module: path,
                version: None,
            })
        } else {
            Err(missing())
        };
    }
    // A package resolves from the folder that names it, as Node.js resolves
    // it, and else from the project's root.
    for folder in from.ancestors().chain(root.ancestors()) {
        let at = folder.join("node_modules").join(name);
        if at.is_file() {
            return Ok(Found {
                module: at,
                version: None,
            });
        }
        if at.is_dir() {
            return package(&at, ".").ok_or_else(missing);
        }
        // A subpath of a package, such as `pkg/sub`, through the package's
        // `exports`, or as a module file without its ending.
        if let Some((package_name, subpath)) = split_package(name)
            && folder.join("node_modules").join(package_name).is_dir()
        {
            let package_folder = folder.join("node_modules").join(package_name);
            if let Some(found) = package(&package_folder, &format!("./{subpath}")) {
                return Ok(found);
            }
            for ending in ["js", "mjs", "cjs"] {
                let mut file = at.clone().into_os_string();
                file.push(".");
                file.push(ending);
                let file = PathBuf::from(file);
                if file.is_file() {
                    return Ok(Found {
                        module: file,
                        version: None,
                    });
                }
            }
            return Err(missing());
        }
    }
    Err(missing())
}

/// A package's name and its subpath, such as `@s/p` and `sub` of
/// `@s/p/sub`, or none for a name without a subpath.
fn split_package(name: &str) -> Option<(&str, &str)> {
    let parts = if name.starts_with('@') { 2 } else { 1 };
    let mut end = 0;
    for _ in 0..parts {
        end += name[end..].find('/')? + 1;
    }
    let (package, subpath) = name.split_at(end - 1);
    let subpath = &subpath[1..];
    (!subpath.is_empty()).then_some((package, subpath))
}

/// The module file of the entry `entry` of the package in `folder`, `.`
/// for its main entry, with its version.
fn package(folder: &Path, entry: &str) -> Option<Found> {
    let manifest = fs::read_to_string(folder.join("package.json"))
        .ok()
        .and_then(|text| Value::parse(&text).ok());
    let field = |key: &str| match &manifest {
        Some(Value::Object(object)) => object.get(key),
        _ => None,
    };
    let version = match field("version") {
        Some(Value::String(version)) => Some(version.clone()),
        _ => None,
    };
    let exported = field("exports").and_then(|exports| export(exports, entry));
    let entry = if entry == "." {
        exported
            .or_else(|| match field("main") {
                Some(Value::String(main)) => Some(main.clone()),
                _ => None,
            })
            .unwrap_or_else(|| "index.js".to_owned())
    } else {
        exported?
    };
    let module = folder.join(entry.trim_start_matches("./"));
    // A module file, the file with `.js` added, or a folder's `index.js`,
    // as Node.js loads a package's main entry.
    let mut with_js = module.clone().into_os_string();
    with_js.push(".js");
    let module = [
        module.clone(),
        PathBuf::from(with_js),
        module.join("index.js"),
    ]
    .into_iter()
    .find(|candidate| candidate.is_file())?;
    Some(Found { module, version })
}

/// The file of a package's `exports` for an entry, such as `.` for its main
/// entry: a string for the main entry, the entry's key, or the first of the
/// conditions `import`, `node`, `default` and `require` that gives one.
fn export(exports: &Value, entry: &str) -> Option<String> {
    match exports {
        Value::String(file) => (entry == ".").then(|| file.clone()),
        Value::Object(object) => {
            if object.keys().any(|key| key.starts_with('.')) {
                return object.get(entry).and_then(conditions);
            }
            (entry == ".").then(|| conditions(exports)).flatten()
        }
        _ => None,
    }
}

/// The file of an entry of `exports`: a string, or the first of the
/// conditions `import`, `node`, `default` and `require` that gives one.
fn conditions(value: &Value) -> Option<String> {
    match value {
        Value::String(file) => Some(file.clone()),
        Value::Object(object) => ["import", "node", "default", "require"]
            .iter()
            .find_map(|condition| object.get(*condition).and_then(conditions)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_take_the_main_entry_and_its_first_condition() {
        let value = |text: &str| Value::parse(text).expect("JSON");
        assert_eq!(
            export(&value(r#""./dist/index.js""#), ".").as_deref(),
            Some("./dist/index.js")
        );
        let entries = value(
            r#"{".": {"types": "./a.d.ts", "import": "./a.mjs", "default": "./a.cjs"}, "./sorter": "./s.mjs"}"#,
        );
        assert_eq!(export(&entries, ".").as_deref(), Some("./a.mjs"));
        assert_eq!(export(&entries, "./sorter").as_deref(), Some("./s.mjs"));
        assert_eq!(export(&entries, "./other"), None);
        assert_eq!(
            export(&value(r#"{"require": "./a.cjs"}"#), ".").as_deref(),
            Some("./a.cjs")
        );
        assert_eq!(export(&value(r#"{"types": "./a.d.ts"}"#), "."), None);
        assert_eq!(split_package("@s/p/sub/x"), Some(("@s/p", "sub/x")));
        assert_eq!(split_package("p/sub"), Some(("p", "sub")));
        assert_eq!(split_package("@s/p"), None);
        assert_eq!(split_package("p"), None);
    }
}
