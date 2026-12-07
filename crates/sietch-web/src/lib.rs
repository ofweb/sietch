//! The web UI, as built into `web/dist`, embedded in the binary. The daemon
//! serves it; this crate only holds the files.

mod assets {
    include!(concat!(env!("OUT_DIR"), "/assets.rs"));
}

/// One file of the built UI.
#[derive(Debug, Clone, Copy)]
pub struct Asset {
    /// Its path below `web/dist`, `/`-separated: `index.html`,
    /// `assets/index-3f2a.js`.
    pub path: &'static str,
    pub bytes: &'static [u8],
    pub content_type: &'static str,
}

/// Whether the real UI is embedded, or only a page saying it wasn't built.
pub const BUILT: bool = assets::BUILT;

/// The file at `path`, if the UI has one there.
pub fn asset(path: &str) -> Option<Asset> {
    let path = path.trim_start_matches('/');
    assets::ASSETS
        .iter()
        .find(|(p, _, _)| *p == path)
        .map(|&(path, bytes, content_type)| Asset {
            path,
            bytes,
            content_type,
        })
}

/// The page every other path gets, so the app's own routes work.
pub fn index() -> Asset {
    asset("index.html").unwrap_or(Asset {
        path: "index.html",
        bytes: include_bytes!("unbuilt.html"),
        content_type: "text/html; charset=utf-8",
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_index_is_always_there() {
        let index = super::index();
        assert!(index.content_type.starts_with("text/html"));
        assert!(!index.bytes.is_empty());
    }
}
