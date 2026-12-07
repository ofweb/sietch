//! `web/src/api.generated.ts` is the protocol as TypeScript; this fails
//! when it's out of date, and `SIETCH_UPDATE_GENERATED=1` writes it.

#[test]
fn the_web_ui_types_match_the_protocol() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/src/api.generated.ts");
    let wanted = sietch_proto::typescript();
    if std::env::var_os("SIETCH_UPDATE_GENERATED").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &wanted).unwrap();
        return;
    }
    let found = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        found == wanted,
        "{} is out of date: run `SIETCH_UPDATE_GENERATED=1 cargo test -p sietch-web`",
        path.display()
    );
}
