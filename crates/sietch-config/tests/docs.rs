//! Every TOML example in docs/rules.md loads, and its `[[test]]` blocks pass.

use sietch_config::{Config, Source};
use sietch_rules::EvalContext;
use sietch_types::UnixTime;

const DOC: &str = include_str!("../../../docs/rules.md");

fn toml_blocks() -> Vec<(usize, String)> {
    let mut blocks = Vec::new();
    let mut current: Option<(usize, String)> = None;
    for (idx, line) in DOC.lines().enumerate() {
        match (&mut current, line.trim_end()) {
            (None, "```toml") => current = Some((idx + 2, String::new())),
            (Some(_), "```") => blocks.extend(current.take()),
            (Some((_, text)), _) => {
                text.push_str(line);
                text.push('\n');
            }
            _ => {}
        }
    }
    blocks
}

#[test]
fn every_example_loads_and_its_tests_pass() {
    let blocks = toml_blocks();
    assert!(blocks.len() > 15, "found only {} examples", blocks.len());
    // The first example defines the plans the others use.
    let plans = blocks[0].1.clone();
    let ctx = EvalContext {
        now: UnixTime::from_secs(2_000_000_000),
    };
    let mut tests = 0;
    for (line, block) in &blocks {
        let text = if block.contains("[plan.") {
            block.clone()
        } else {
            format!("{plans}\n{block}")
        };
        let name = format!("docs/rules.md example at line {line}");
        let loaded = Config::load(
            &[Source {
                name: &name,
                text: &text,
            }],
            "/home/u",
        )
        .unwrap_or_else(|err| panic!("{name} doesn't load:\n{err}"));
        for (idx, test) in loaded.tests.iter().enumerate() {
            let outcome = test.run(&loaded.engine, &ctx);
            assert!(
                outcome.passed,
                "{name}, test #{} ({}): {:?}",
                idx + 1,
                test.spec.path,
                outcome.problems
            );
            tests += 1;
        }
    }
    assert!(tests > 20, "ran only {tests} tests");
}

#[test]
fn split_volume_keeps_schedule_and_retention_but_not_ping() {
    let original = r#"[destination.nas]
plugin="local"
path="/mnt/nas"

[plan.daily]
destination="nas"
schedule="daily 03:00"
ping="https://example.com/health"
retention={last=3}
"#;
    let edited = sietch_config::enroll_volume(
        original,
        "daily",
        false,
        Some("camera"),
        &sietch_config::Volume {
            mount: "/media/Card".to_owned(),
            uuid: "ABCD-1234".to_owned(),
        },
    )
    .unwrap();
    let config = edited.parse::<toml::Table>().unwrap();
    let old = &config["plan"]["daily"];
    let new = &config["plan"]["camera"];
    assert_eq!(old["schedule"], new["schedule"]);
    assert_eq!(old["retention"], new["retention"]);
    assert!(old.get("ping").is_some());
    assert!(new.get("ping").is_none());
    assert_eq!(new["source_volume"]["uuid"].as_str(), Some("ABCD-1234"));
    assert!(old.get("source_volume").is_none());
}
