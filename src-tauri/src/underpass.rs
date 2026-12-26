//! The servers Underpass knows, offered when setting up the relay. Underpass
//! writes their names and addresses, nothing else, to a file in the user's data
//! folder. Without it, or if it can't be read, there is nothing to offer.

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize, Debug, PartialEq)]
pub struct Server {
    pub name: String,
    pub host: String,
}

/// The most that are offered: the window does not scroll.
const SHOWN: usize = 8;

pub fn list() -> Vec<Server> {
    data_dir().map(|data| read(&data)).unwrap_or_default()
}

fn data_dir() -> Option<PathBuf> {
    let set = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute());
    set.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))
}

/// One for each address.
fn read(data: &Path) -> Vec<Server> {
    let mut text = String::new();
    let path = data.join("vortexmc-apps/underpass-servers.json");
    let read = std::fs::File::open(path).and_then(|f| f.take(256 * 1024).read_to_string(&mut text));
    if read.is_err() {
        return Vec::new();
    }
    let all: Vec<Server> = serde_json::from_str(&text).unwrap_or_default();
    let mut seen = HashSet::new();
    all.into_iter()
        .filter(|s| !s.host.is_empty() && s.host.len() <= 253)
        .filter(|s| seen.insert(s.host.to_ascii_lowercase()))
        .take(SHOWN)
        .map(|s| Server {
            name: s.name.chars().take(60).collect(),
            host: s.host,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_each_address_once_and_nothing_when_there_is_no_list() {
        let data = std::env::temp_dir().join(format!("backseat-underpass-{}", std::process::id()));
        assert_eq!(read(&data), []);
        let folder = data.join("vortexmc-apps");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("underpass-servers.json");
        std::fs::write(&file, "not a list").unwrap();
        assert_eq!(read(&data), []);
        std::fs::write(
            &file,
            r#"[{"name":"One","host":"a.example.com"},{"name":"Two","host":"A.example.com"},
               {"name":"Empty","host":""},{"name":"Three","host":"203.0.113.7"}]"#,
        )
        .unwrap();
        let hosts: Vec<String> = read(&data).into_iter().map(|s| s.host).collect();
        assert_eq!(hosts, ["a.example.com", "203.0.113.7"]);
        std::fs::remove_dir_all(data).unwrap();
    }
}
