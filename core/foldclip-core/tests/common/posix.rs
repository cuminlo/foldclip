use std::path::{Component, Path};

pub fn to_posix_path(rel_path: &Path) -> String {
    let mut segments = Vec::new();
    for component in rel_path.components() {
        if let Component::Normal(segment) = component {
            segments.push(segment.to_string_lossy().into_owned());
        }
    }
    segments.join("/")
}
