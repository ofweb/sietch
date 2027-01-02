//! The protocol as TypeScript, for the web UI: `web/src/api.generated.ts`
//! is this, and a test fails when it's out of date.

use std::collections::BTreeMap;

use ts_rs::{TS, TypeVisitor};

use crate::{Change, Envelope, Reply, Request, Response};

/// Every declaration reachable from `T`, by name.
struct Collect(BTreeMap<String, String>);

impl TypeVisitor for Collect {
    fn visit<T: TS + 'static + ?Sized>(&mut self) {
        if T::output_path().is_none() {
            return;
        }
        let name = T::ident();
        if self.0.contains_key(&name) {
            return;
        }
        self.0.insert(name, T::decl());
        T::visit_dependencies(self);
    }
}

/// The protocol's types as one TypeScript module.
pub fn typescript() -> String {
    let mut collect = Collect(BTreeMap::new());
    collect.visit::<Envelope>();
    collect.visit::<Request>();
    collect.visit::<Reply>();
    collect.visit::<Response>();
    collect.visit::<Change>();
    // The browser's own rule engine (`sietch-wasm`) speaks these.
    collect.visit::<crate::EngineCall>();
    collect.visit::<crate::EngineAnswer>();
    let mut out = String::from(
        "// Generated from `sietch-proto` by `cargo test -p sietch-web`; don't edit.\n\
         // `SIETCH_UPDATE_GENERATED=1 cargo test -p sietch-web` writes it again.\n\n\
         /* eslint-disable */\n",
    );
    for decl in collect.0.values() {
        out.push('\n');
        out.push_str("export ");
        // JSON numbers: the UI's counts and times fit in a double.
        out.push_str(&decl.replace("bigint", "number").replace(" \n", "\n"));
        out.push('\n');
    }
    out
}
