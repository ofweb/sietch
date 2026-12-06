//! The `sietch` binary against a config and home folder in a temporary folder.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Sandbox(PathBuf);

impl Sandbox {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("sietch-cli-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for file in [
            "home/Documents/a.txt",
            "home/Documents/proj/target/x.o",
            "home/Documents/proj/src/main.rs",
            "home/Downloads/z.zip",
        ] {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "x").unwrap();
        }
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(root.join("config/sietch.toml"), CONFIG).unwrap();
        Self(root)
    }

    fn sietch(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_sietch"))
            .args(args)
            .env("HOME", self.0.join("home"))
            .env("SIETCH_CONFIG_DIR", self.0.join("config"))
            .output()
            .unwrap()
    }

    fn config(&self) -> String {
        fs::read_to_string(self.0.join("config/sietch.toml")).unwrap()
    }

    fn home(&self) -> &Path {
        &self.0
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

const CONFIG: &str = r#"[destination.d]
plugin = "local"
path = "/backups"
password = "env://PASSWORD"

[plan.daily]
destination = "d"
schedule = "daily"

# Broad picks.
[[rule]]
name = "documents"
match = "glob:~/Documents/**"
action = "include"
to = ["daily"]

[[rule]]
name = "build output"
match = "name:target"
action = "exclude"

[[test]]
path = "~/Documents/proj/target/x.o"
expect = "exclude"
"#;

#[test]
fn explain_shows_the_deciding_rule() {
    let sandbox = Sandbox::new("explain");
    let out = sandbox.sietch(&["explain", "~/Documents/proj/target/x.o"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(
        text.contains("Verdict: out, decided by #2 build output"),
        "{text}"
    );
    assert!(text.contains("folder ~/Documents/proj/target"), "{text}");

    let out = sandbox.sietch(&["explain", "--json", "~/Documents/a.txt"]);
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["verdict"], "included");
    assert_eq!(json["plans"][0]["plan"], "daily");
    assert_eq!(json["exists"], true);
}

#[test]
fn preview_walks_the_rule_folders() {
    let sandbox = Sandbox::new("preview");
    let out = sandbox.sietch(&["preview", "--json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["roots"].as_array().unwrap().len(), 1);
    assert_eq!(json["roots"][0]["state"], "partly");
    assert_eq!(json["included"]["files"], 2);
    assert_eq!(json["plans"][0]["files"], 2);

    let out = sandbox.sietch(&["preview", "--plan", "nope"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("there is no plan `nope`; plans: daily"));
}

#[test]
fn rules_test_and_guarded_edits() {
    let sandbox = Sandbox::new("edits");
    let out = sandbox.sietch(&["rules", "test"]);
    assert!(out.status.success(), "{}", stdout(&out));

    // Moving the exclude above the include would let x.o in.
    let out = sandbox.sietch(&["rules", "mv", "build output", "--top"]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("would make rule tests fail"),
        "{}",
        stderr(&out)
    );
    assert_eq!(sandbox.config(), CONFIG);

    // Without the test, the move goes through and keeps the comment.
    let without_test = CONFIG.split("[[test]]").next().unwrap();
    fs::write(sandbox.home().join("config/sietch.toml"), without_test).unwrap();
    let out = sandbox.sietch(&["rules", "mv", "2", "1"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let config = sandbox.config();
    assert!(
        config.contains("# Broad picks.\n[[rule]]\nname = \"documents\""),
        "{config}"
    );
    let list = stdout(&sandbox.sietch(&["rules", "ls"]));
    assert!(
        list.lines().nth(1).unwrap().contains("build output"),
        "{list}"
    );
}

#[test]
fn config_problems_point_at_lines() {
    let sandbox = Sandbox::new("broken");
    let broken = CONFIG.replace("name:target", "re:(");
    fs::write(sandbox.home().join("config/sietch.toml"), broken).unwrap();
    let out = sandbox.sietch(&["rules", "ls"]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("sietch.toml:17: rule #2 `build output`: invalid matcher `re:(`"),
        "{}",
        stderr(&out)
    );
}
