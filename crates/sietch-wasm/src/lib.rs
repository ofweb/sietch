//! The rule engine as the web UI runs it: config text in, what the engine
//! makes of it out, as JSON. The Rules page stages edits in the browser and
//! checks them here on every keystroke, without asking the daemon.
//!
//! Everything here is pure; [`ffi`] is the few lines that hand bytes across
//! to JavaScript.

#[cfg(target_arch = "wasm32")]
mod ffi;

use sietch_config::{Config, Diagnostic, EditError, Loaded, Origin, Source};
use sietch_proto::{
    Checked, ConfigText, EngineAnswer, EngineCall, Problem, RuleEdit, RuleRow, TestRow, WrittenAt,
};
use sietch_rules::{Engine, EvalContext, RuleSpec};
use sietch_types::{PlanId, UnixTime};

/// Tests describe ages relative to now, and rules compare them with the
/// same now, so any fixed time gives the same results; this one keeps the
/// engine free of clocks.
const NOW: EvalContext = EvalContext {
    now: UnixTime::from_secs(2_000_000_000),
};

/// Answers one call, given and answered as JSON.
pub fn call_json(input: &[u8]) -> Vec<u8> {
    let answer = match serde_json::from_slice::<EngineCall>(input) {
        Ok(call) => answer(call),
        Err(err) => EngineAnswer::Failed {
            message: format!("not a call the rule engine knows: {err}"),
        },
    };
    serde_json::to_vec(&answer).unwrap_or_else(|err| {
        format!(r#"{{"answer":"failed","message":"can't write the answer: {err}"}}"#).into_bytes()
    })
}

pub fn answer(call: EngineCall) -> EngineAnswer {
    match call {
        EngineCall::Check { files, home } => EngineAnswer::Checked(check(&files, &home)),
        EngineCall::Edit { text, edit } => match apply(&text, &edit) {
            Ok(text) => EngineAnswer::Edited { text },
            Err(err) => EngineAnswer::Failed {
                message: err.to_string(),
            },
        },
        EngineCall::Validate { rule, plans, home } => EngineAnswer::Validated {
            problems: validate(rule, &plans, &home),
        },
    }
}

fn written_at(origin: &Origin) -> WrittenAt {
    WrittenAt {
        file: origin.file.clone(),
        line: origin.line,
    }
}

fn problem(diagnostic: &Diagnostic) -> Problem {
    Problem {
        at: diagnostic.origin.as_ref().map(written_at),
        message: diagnostic.message.clone(),
    }
}

/// Loads `files` and runs their tests.
pub fn check(files: &[ConfigText], home: &str) -> Checked {
    let sources: Vec<Source<'_>> = files
        .iter()
        .map(|file| Source {
            name: &file.path,
            text: &file.text,
        })
        .collect();
    match Config::load(&sources, home) {
        Ok(loaded) => checked(&loaded),
        Err(diagnostics) => Checked {
            rules: Vec::new(),
            plans: Vec::new(),
            tests: Vec::new(),
            problems: diagnostics.0.iter().map(problem).collect(),
        },
    }
}

fn checked(loaded: &Loaded) -> Checked {
    let rules = loaded
        .config
        .rule
        .iter()
        .zip(&loaded.rule_origins)
        .enumerate()
        .map(|(idx, (spec, origin))| RuleRow {
            position: idx + 1,
            at: written_at(&origin.at),
            index: origin.index_in_file,
            spec: spec.clone(),
        })
        .collect();
    let tests = loaded
        .run_tests(&NOW)
        .into_iter()
        .zip(&loaded.config.test)
        .zip(&loaded.test_origins)
        .enumerate()
        .map(|(idx, ((outcome, spec), origin))| TestRow {
            label: sietch_config::test_label(idx, spec),
            at: written_at(origin),
            path: spec.path.clone(),
            passed: outcome.passed,
            problems: outcome.problems,
        })
        .collect();
    Checked {
        rules,
        plans: loaded.engine.plans().to_vec(),
        tests,
        problems: Vec::new(),
    }
}

/// Applies one edit to one file's text.
pub fn apply(text: &str, edit: &RuleEdit) -> Result<String, EditError> {
    match edit {
        RuleEdit::Move { from, to } => sietch_config::move_rule(text, *from, *to),
        RuleEdit::Enable { index, enabled } => {
            sietch_config::set_rule_enabled(text, *index, *enabled)
        }
        RuleEdit::Replace { index, rule } => sietch_config::replace_rule(text, *index, rule),
        RuleEdit::Insert { index, rule } => sietch_config::insert_rule(text, *index, rule),
        RuleEdit::Remove { index } => sietch_config::remove_rule(text, *index),
    }
}

/// What's wrong with one rule on its own: its matcher, and plans that
/// don't exist.
pub fn validate(rule: RuleSpec, plans: &[PlanId], home: &str) -> Vec<String> {
    match Engine::new(vec![rule], plans, home) {
        Ok(_) => Vec::new(),
        Err(problems) => problems.into_iter().map(|p| p.message).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = r#"[destination.nas]
plugin = "local"
path = "/mnt/nas"
password = "env://PW"

[plan.docs]
destination = "nas"
schedule = "daily"

[[rule]]
name = "documents"
match = "glob:~/Documents/**"
action = "include"
to = ["docs"]

[[rule]]
name = "build output"
match = "name:target"
action = "exclude"

[[test]]
path = "~/Documents/a.txt"
expect = "include"
to = ["docs"]

[[test]]
path = "~/Documents/proj/target/x.o"
expect = "exclude"
"#;

    fn files(text: &str) -> Vec<ConfigText> {
        vec![ConfigText {
            path: "sietch.toml".into(),
            text: text.into(),
        }]
    }

    fn call(json: &str) -> serde_json::Value {
        serde_json::from_slice(&call_json(json.as_bytes())).unwrap()
    }

    #[test]
    fn checks_rules_and_runs_tests() {
        let checked = check(&files(TEXT), "/home/u");
        assert!(checked.problems.is_empty(), "{:?}", checked.problems);
        assert_eq!(checked.rules.len(), 2);
        assert_eq!(checked.rules[1].position, 2);
        assert_eq!(checked.rules[1].at.line, 16);
        assert_eq!(checked.plans, [PlanId::new("docs").unwrap()]);
        assert!(checked.tests.iter().all(|t| t.passed));
        assert_eq!(checked.tests[1].label, "test #2");
    }

    #[test]
    fn a_rule_change_shows_in_the_tests() {
        let text = apply(
            TEXT,
            &RuleEdit::Enable {
                index: 1,
                enabled: false,
            },
        )
        .unwrap();
        let checked = check(&files(&text), "/home/u");
        assert!(!checked.tests[1].passed);
        assert!(!checked.tests[1].problems.is_empty());
    }

    #[test]
    fn says_why_config_does_not_load() {
        let checked = check(
            &files("[[rule]]\nmatch = \"re:(\"\naction = \"include\"\n"),
            "/h",
        );
        assert!(checked.rules.is_empty());
        assert_eq!(checked.problems[0].at.as_ref().unwrap().line, 1);
        assert!(
            checked.problems[0].message.contains("re:("),
            "{:?}",
            checked.problems
        );
    }

    #[test]
    fn speaks_json() {
        let out = call(
            r#"{"call":"edit","text":"[[rule]]\nmatch = \"name:a\"\naction = \"include\"\n","edit":{"edit":"remove","index":0}}"#,
        );
        assert_eq!(out["answer"], "edited");
        assert_eq!(out["text"], "");
        let out = call(
            r#"{"call":"validate","rule":{"match":"size>lots","action":"exclude","enabled":true},"plans":[],"home":"/h"}"#,
        );
        assert_eq!(out["answer"], "validated");
        assert!(out["problems"][0].as_str().unwrap().contains("size>lots"));
        let out = call(r#"{"call":"edit","text":"","edit":{"edit":"remove","index":0}}"#);
        assert_eq!(out["answer"], "failed");
        assert_eq!(call("nonsense")["answer"], "failed");
    }
}
