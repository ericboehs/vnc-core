//! Every crate that ends up in an app must allow use in a closed, sold one.

use serde_json::Value;
use std::{collections::HashSet, env, process::Command};

fn allowed(licence: &str) -> bool {
    !licence.contains(['(', ')'])
        && licence.split(" AND ").all(|part| {
            part.split(" OR ").flat_map(|s| s.split('/')).any(|id| {
                matches!(
                    id.trim(),
                    "0BSD"
                        | "Apache-2.0"
                        | "BSD-2-Clause"
                        | "BSD-3-Clause"
                        | "ISC"
                        | "MIT"
                        | "Zlib"
                )
            })
        })
}

#[test]
fn the_rule() {
    for good in ["MIT", "Zlib", "MIT/Apache-2.0", "GPL-3.0-only OR MIT"] {
        assert!(allowed(good), "{good}");
    }
    for bad in ["", "GPL-3.0-only", "MIT AND GPL-3.0-only", "MPL-2.0"] {
        assert!(!allowed(bad), "{bad}");
    }
}

#[test]
fn every_dependency() {
    let out = Command::new(env!("CARGO"))
        .args(["metadata", "--format-version=1", "--locked"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let graph: Value = serde_json::from_slice(&out.stdout).unwrap();
    let packages = graph["packages"].as_array().unwrap();
    let nodes = graph["resolve"]["nodes"].as_array().unwrap();
    let mut todo = vec![&graph["resolve"]["root"]];
    let mut seen = HashSet::new();
    while let Some(id) = todo.pop() {
        if !seen.insert(id.as_str().unwrap()) {
            continue;
        }
        let package = packages.iter().find(|p| p["id"] == *id).unwrap();
        let licence = package["license"].as_str().unwrap_or_default();
        assert!(allowed(licence), "{id}: {licence}");
        let node = nodes.iter().find(|n| n["id"] == *id).unwrap();
        for dep in node["deps"].as_array().unwrap() {
            let kinds = dep["dep_kinds"].as_array().unwrap();
            if kinds.iter().any(|kind| kind["kind"] != "dev") {
                todo.push(&dep["pkg"]);
            }
        }
    }
    for name in ["des", "flate2", "zeroize", "zlib-rs"] {
        assert!(seen.iter().any(|id| id.contains(name)), "{name}");
    }
}
