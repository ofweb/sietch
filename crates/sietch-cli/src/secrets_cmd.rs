//! `sietch secrets`: native OS credential store, password-manager setup,
//! live health checks, and secret reference testing (B-0002).

use std::io::{self, IsTerminal, Read, Write};
use std::process::Command;

use clap::{Args, Subcommand};
use er::*;
use sietch_proto::{
    CredsStatus, DebugEntry, PendingSecretAction, PendingSecretResult, RecoverySource,
    RecoveryTier, Request, Response, SecretHealthStatus, SecretTestOutcome, WireSecret,
};
use sietch_types::SecretRef;

use crate::client::{answer, unexpected};
use crate::{CliError, Env, print_json};

#[derive(Debug, Subcommand)]
pub enum SecretsCommand {
    /// List the native OS credential store, stored credential names, and
    /// configured secret providers.
    Ls(ListArgs),
    /// Configure a secret provider (e.g. `1password` or `keychain`).
    Setup(SetupArgs),
    /// Set the default secret store (`keychain` or a configured provider).
    Default(DefaultArgs),
    /// Seal a secret into this computer's credential store (`keychain://<name>`).
    Store(StoreArgs),
    /// Check a secret provider's connectivity and accessible vaults through the
    /// daemon.
    Health(HealthArgs),
    /// Resolve a secret reference through the daemon without printing its value.
    Test(TestArgs),
    /// Remove a configured secret provider (or a stored OS credential with
    /// `--credential`).
    Rm(RemoveArgs),
    /// Generate a strong random password (saved into `keychain://` with `--save`
    /// or printed once for copying into a read-only password manager).
    Generate(GenerateArgs),
    /// Show where recovery-critical secrets and local logins live on this computer.
    Recovery(ListArgs),
}

#[derive(Debug, Args)]
pub struct GenerateArgs {
    /// Label or credential name (e.g. `usb-password`).
    pub label: String,
    /// Save directly into this computer's credential store (`keychain://<label>`).
    #[arg(long)]
    pub save: bool,
    /// Verify an exact match against a secret reference after you paste it.
    #[arg(long, value_name = "REF")]
    pub verify: Option<SecretRef>,
}

#[derive(Debug, Args)]
pub struct ListArgs {
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct SetupArgs {
    /// Provider name (for example `1password`, `1password-work`, or `keychain`).
    pub provider: String,
    /// Provider kind (defaults to `1password` for names starting with
    /// `1password`, otherwise matches the provider name).
    #[arg(long)]
    pub kind: Option<String>,
    /// Read the service account token from stdin instead of prompting.
    #[arg(long, conflicts_with = "token_ref")]
    pub token_stdin: bool,
    /// Point at an existing secret reference instead of sealing a new token.
    #[arg(long, value_name = "REF", conflicts_with = "token_stdin")]
    pub token_ref: Option<SecretRef>,
    /// Default vault name for suggestions.
    #[arg(long)]
    pub vault: Option<String>,
    /// Allow sietch to save newly generated secrets into this provider
    /// (providers are read-only by default).
    #[arg(long)]
    pub writable: bool,
    /// Make this provider the default secret store for onboarding.
    #[arg(long = "default")]
    pub make_default: bool,
    /// Print the embedded setup guide before configuring.
    #[arg(long)]
    pub guide: bool,
    /// Print full redacted debug logs.
    #[arg(short = 'v', long)]
    pub verbose: bool,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct DefaultArgs {
    /// Provider name (`keychain` or a configured `[secret_provider.<name>]`).
    pub provider: String,
}

#[derive(Debug, Args)]
pub struct StoreArgs {
    /// Credential name (`keychain://<name>`).
    pub name: String,
    /// Read the secret value from stdin (never pass secrets as CLI arguments).
    #[arg(long)]
    pub stdin: bool,
    #[arg(short = 'v', long)]
    pub verbose: bool,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct HealthArgs {
    /// Provider to check (defaults to the configured default provider).
    pub provider: Option<String>,
    /// Print full redacted debug logs.
    #[arg(short = 'v', long)]
    pub verbose: bool,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct TestArgs {
    /// Secret reference to resolve (for example `op://sietch/drive/client-secret`).
    pub reference: SecretRef,
    /// Print full redacted debug logs.
    #[arg(short = 'v', long)]
    pub verbose: bool,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct RemoveArgs {
    /// Provider name (or credential name with `--credential`).
    pub name: String,
    /// Remove a stored `keychain://<name>` credential instead of a provider.
    #[arg(long)]
    pub credential: bool,
}

impl SecretsCommand {
    #[cfg(test)]
    pub fn request(&self) -> Request {
        match self {
            Self::Ls(_) => Request::SecretsList,
            Self::Setup(args) => Request::SecretSetup {
                name: args.provider.clone(),
                kind: effective_kind(args),
                token: None,
                token_ref: args.token_ref.clone(),
                vault: args.vault.clone(),
                writable: args.writable,
                make_default: args.make_default,
            },
            Self::Default(args) => Request::SecretDefault {
                provider: args.provider.clone(),
            },
            Self::Store(args) => Request::SecretStore {
                name: args.name.clone(),
                value: WireSecret::new(String::new()),
            },
            Self::Health(args) => Request::SecretHealth {
                provider: args.provider.clone(),
            },
            Self::Test(args) => Request::SecretTest {
                reference: args.reference.clone(),
            },
            Self::Rm(args) => Request::SecretRemove {
                name: args.name.clone(),
                credential: args.credential,
            },
            Self::Generate(args) => Request::PendingSecret(PendingSecretAction::Generate {
                label: args.label.clone(),
            }),
            Self::Recovery(_) => Request::RecoverySummary,
        }
    }
}

fn effective_kind(args: &SetupArgs) -> String {
    if let Some(kind) = &args.kind {
        kind.clone()
    } else if args.provider == "keychain" {
        "keychain".to_owned()
    } else if args.provider.starts_with("1password") {
        "1password".to_owned()
    } else {
        args.provider.clone()
    }
}

pub fn run(env: &Env, command: &SecretsCommand) -> ErResult<(), CliError> {
    match command {
        SecretsCommand::Ls(args) => list(env, args),
        SecretsCommand::Setup(args) => setup(env, args),
        SecretsCommand::Default(args) => set_default(env, args),
        SecretsCommand::Store(args) => store(env, args),
        SecretsCommand::Health(args) => health(env, args),
        SecretsCommand::Test(args) => test_ref(env, args),
        SecretsCommand::Rm(args) => remove(env, args),
        SecretsCommand::Generate(args) => generate(env, args),
        SecretsCommand::Recovery(args) => recovery(env, args),
    }
}

fn list(env: &Env, args: &ListArgs) -> ErResult<(), CliError> {
    let response = answer(env, Request::SecretsList)?;
    let Response::Secrets(view) = response else {
        return Err(unexpected(&response));
    };
    if args.json {
        return print_json(&view);
    }
    println!("Default secret store: {}", view.default_provider);
    let state = match view.keychain.status {
        CredsStatus::Tpm2AndHost => "TPM2 + host key",
        CredsStatus::HostKeyOnly => "host-key only",
        CredsStatus::Unavailable => "unavailable",
    };
    println!(
        "\nThis computer's credential store ({}): {state}",
        view.keychain.backend
    );
    println!("  {}", view.keychain.detail);
    if let Some(stderr) = &view.keychain.stderr {
        println!("  stderr: {stderr}");
    }
    if view.stored_credentials.is_empty() {
        println!("  Stored credentials: none");
    } else {
        println!(
            "  Stored credentials: {}",
            view.stored_credentials
                .iter()
                .map(|n| format!("keychain://{n}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }

    println!("\nConfigured secret providers:");
    if view.providers.is_empty() {
        println!("  (none — run `sietch secrets setup 1password` to connect 1Password)");
    } else {
        for p in &view.providers {
            let mode = if p.writable { "writable" } else { "read-only" };
            let default_mark = if p.name == view.default_provider {
                " [default]"
            } else {
                ""
            };
            let vault = p
                .vault
                .as_deref()
                .map(|v| format!(", vault `{v}`"))
                .unwrap_or_default();
            let token = p
                .token_ref
                .as_ref()
                .map_or_else(|| "no token".to_owned(), |r| format!("token `{r}`"));
            println!(
                "  {:<16} kind={} scheme={}:// ({mode}{vault}, {token}){default_mark}",
                p.name, p.kind, p.scheme
            );
        }
    }

    if view.one_password_cli.found {
        let path = view.one_password_cli.path.as_deref().unwrap_or("op");
        let ver = view
            .one_password_cli
            .version
            .as_deref()
            .map(|v| format!(" ({v})"))
            .unwrap_or_default();
        println!("\n1Password CLI on daemon PATH: {path}{ver}");
    } else {
        println!("\n1Password CLI on daemon PATH: not found");
    }
    Ok(())
}

fn setup(env: &Env, args: &SetupArgs) -> ErResult<(), CliError> {
    let kind = effective_kind(args);
    if args.guide && kind == "1password" {
        let response = answer(env, Request::SecretsList)?;
        if let Response::Secrets(view) = response {
            println!("{}\n", view.one_password_guide.trim());
        }
    }

    let token = if kind == "keychain" {
        None
    } else if args.token_stdin {
        Some(WireSecret::new(read_secret_stdin()?))
    } else if args.token_ref.is_some() {
        None
    } else if io::stdin().is_terminal() {
        let value = prompt_secret(&format!(
            "Paste the {} service account token (hidden, Enter to keep existing): ",
            args.provider
        ))?;
        (!value.is_empty()).then(|| WireSecret::new(value))
    } else {
        None
    };

    let response = answer(
        env,
        Request::SecretSetup {
            name: args.provider.clone(),
            kind,
            token,
            token_ref: args.token_ref.clone(),
            vault: args.vault.clone(),
            writable: args.writable,
            make_default: args.make_default,
        },
    )?;
    let Response::SecretSetupResult {
        file,
        provider,
        token_ref,
        logs,
        markdown,
    } = response
    else {
        return Err(unexpected(&response));
    };

    if args.json {
        return print_json(&serde_json::json!({
            "file": file,
            "provider": provider,
            "token_ref": token_ref,
            "logs": logs,
            "markdown": markdown,
        }));
    }
    println!("Configured secret provider `{provider}` in {file}.");
    if let Some(reference) = token_ref {
        println!("  Bootstrap token reference: {reference}");
    }
    if args.verbose {
        print_debug_logs(&logs);
    }
    Ok(())
}

fn set_default(env: &Env, args: &DefaultArgs) -> ErResult<(), CliError> {
    let response = answer(
        env,
        Request::SecretDefault {
            provider: args.provider.clone(),
        },
    )?;
    let Response::ConfigChanged { file } = response else {
        return Err(unexpected(&response));
    };
    println!("Default secret store set to `{}` in {file}.", args.provider);
    Ok(())
}

fn store(env: &Env, args: &StoreArgs) -> ErResult<(), CliError> {
    let value = if args.stdin || !io::stdin().is_terminal() {
        read_secret_stdin()?
    } else {
        prompt_secret(&format!(
            "Enter secret value for keychain://{}: ",
            args.name
        ))?
    };
    if value.is_empty() {
        return Err(er_new!(CliError::new("secret value cannot be empty")));
    }
    let response = answer(
        env,
        Request::SecretStore {
            name: args.name.clone(),
            value: WireSecret::new(value),
        },
    )?;
    let Response::SecretStored {
        reference,
        bytes,
        logs,
        markdown,
    } = response
    else {
        return Err(unexpected(&response));
    };
    if args.json {
        return print_json(&serde_json::json!({
            "reference": reference,
            "bytes": bytes,
            "logs": logs,
            "markdown": markdown,
        }));
    }
    println!("Sealed `{reference}` ({bytes} bytes) in this computer's credential store.");
    if args.verbose {
        print_debug_logs(&logs);
    }
    Ok(())
}

fn health(env: &Env, args: &HealthArgs) -> ErResult<(), CliError> {
    let response = answer(
        env,
        Request::SecretHealth {
            provider: args.provider.clone(),
        },
    )?;
    let Response::SecretHealth(view) = response else {
        return Err(unexpected(&response));
    };
    let ok = view.is_ok();
    if args.json {
        print_json(&view)?;
    } else {
        println!(
            "{}: {} — {}",
            view.provider,
            if ok { "OK" } else { "FAILED" },
            view.summary
        );
        if let Some(path) = &view.cli_path {
            let ver = view
                .cli_version
                .as_deref()
                .map(|v| format!(" ({v})"))
                .unwrap_or_default();
            println!("  CLI: {path}{ver}");
        }
        if let SecretHealthStatus::Connected { vaults } = &view.outcome
            && !vaults.is_empty()
        {
            println!("  Accessible vaults:");
            for vault in vaults {
                println!("    - {} ({})", vault.name, vault.id);
            }
        }
        if args.verbose || !ok {
            print_debug_logs(&view.logs);
        }
    }
    if ok {
        Ok(())
    } else {
        Err(er_new!(CliError::new(view.summary)))
    }
}

fn test_ref(env: &Env, args: &TestArgs) -> ErResult<(), CliError> {
    let response = answer(
        env,
        Request::SecretTest {
            reference: args.reference.clone(),
        },
    )?;
    let Response::SecretTest(view) = response else {
        return Err(unexpected(&response));
    };
    if args.json {
        print_json(&view)?;
    }
    match view.outcome {
        SecretTestOutcome::Resolved { bytes } => {
            if !args.json {
                println!(
                    "Resolved ({bytes} bytes) in {} ms: {}",
                    view.duration_ms, view.reference
                );
                if args.verbose {
                    print_debug_logs(&view.logs);
                }
            }
            Ok(())
        }
        SecretTestOutcome::Failed { error } => {
            if !args.json {
                eprintln!("Failed ({} ms): {error}", view.duration_ms);
                print_debug_logs(&view.logs);
            }
            Err(er_new!(CliError::new(error)))
        }
    }
}

fn remove(env: &Env, args: &RemoveArgs) -> ErResult<(), CliError> {
    let response = answer(
        env,
        Request::SecretRemove {
            name: args.name.clone(),
            credential: args.credential,
        },
    )?;
    let Response::SecretRemoved {
        name,
        credential,
        file,
    } = response
    else {
        return Err(unexpected(&response));
    };
    if credential {
        println!("Removed stored credential `keychain://{name}`.");
    } else if let Some(file) = file {
        println!("Removed secret provider `{name}` from {file}.");
    }
    Ok(())
}

fn generate(env: &Env, args: &GenerateArgs) -> ErResult<(), CliError> {
    let response = answer(
        env,
        Request::PendingSecret(PendingSecretAction::Generate {
            label: args.label.clone(),
        }),
    )?;
    let Response::PendingSecret(PendingSecretResult::Staged { secret_id, bytes }) = response else {
        return Err(unexpected(&response));
    };
    if args.save {
        let saved = answer(
            env,
            Request::PendingSecret(PendingSecretAction::Save {
                secret_id,
                name: args.label.clone(),
            }),
        )?;
        let Response::PendingSecret(PendingSecretResult::Saved { reference, .. }) = saved else {
            return Err(unexpected(&saved));
        };
        println!("Generated and sealed `{reference}` ({bytes} bytes).");
        return Ok(());
    }
    let revealed = answer(
        env,
        Request::PendingSecret(PendingSecretAction::Reveal {
            secret_id: secret_id.clone(),
        }),
    )?;
    let Response::PendingSecret(PendingSecretResult::Revealed { value, .. }) = revealed else {
        return Err(unexpected(&revealed));
    };
    println!("{}", value.expose());
    if let Some(reference) = &args.verify {
        let verified = answer(
            env,
            Request::PendingSecret(PendingSecretAction::Verify {
                secret_id,
                reference: reference.clone(),
            }),
        )?;
        let Response::PendingSecret(PendingSecretResult::Verified { matched, error, .. }) =
            verified
        else {
            return Err(unexpected(&verified));
        };
        if !matched {
            return Err(er_new!(CliError::new(
                error.unwrap_or_else(|| format!("`{reference}` did not match"))
            )));
        }
        eprintln!("Exact match verified for `{reference}`.");
    }
    Ok(())
}

fn recovery(env: &Env, args: &ListArgs) -> ErResult<(), CliError> {
    let response = answer(env, Request::RecoverySummary)?;
    let Response::RecoverySummary(view) = response else {
        return Err(unexpected(&response));
    };
    if args.json {
        return print_json(&view);
    }
    println!("Recovery summary for `{}`", view.device);
    if view.items.is_empty() {
        println!("  No destinations or secret providers configured yet.");
        return Ok(());
    }
    for (tier, heading) in [
        (
            RecoveryTier::OffMachine,
            "Off-machine password managers (safe)",
        ),
        (
            RecoveryTier::LocalOnly,
            "Only on this computer (back these up)",
        ),
        (
            RecoveryTier::Replaceable,
            "Replaceable machine-local logins",
        ),
    ] {
        let group: Vec<_> = view.items.iter().filter(|i| i.tier == tier).collect();
        if group.is_empty() {
            continue;
        }
        println!("\n{heading}:");
        for item in group {
            let source = match &item.source {
                RecoverySource::DeviceKey => "derived from device.key",
                RecoverySource::Reference(reference) => reference.as_str(),
            };
            println!("  - {} [{}]: {source}", item.label, item.provider);
            println!("    {}", item.note);
        }
    }
    Ok(())
}

fn print_debug_logs(logs: &[DebugEntry]) {
    if logs.is_empty() {
        return;
    }
    eprintln!("\nDebug log (redacted):");
    for entry in logs {
        let cmd = if entry.args.is_empty() {
            entry.program.clone()
        } else {
            format!("{} {}", entry.program, entry.args.join(" "))
        };
        let exit = entry
            .exit_code
            .map_or_else(|| "none".to_owned(), |c| c.to_string());
        eprintln!(
            "  [{}] $ {cmd} (exit {exit}, {} ms)",
            entry.action, entry.duration_ms
        );
        for env in &entry.env {
            eprintln!("    env {}={}", env.name, env.redacted);
        }
        if let Some(detail) = &entry.detail {
            eprintln!("    {detail}");
        }
        if !entry.stderr.trim().is_empty() {
            for line in entry.stderr.lines() {
                eprintln!("    stderr: {line}");
            }
        }
    }
}

fn read_secret_stdin() -> ErResult<String, CliError> {
    let mut buf = String::new();
    io::stdin()
        .read_to_string(&mut buf)
        .er(|| CliError::new("can't read secret from stdin"))?;
    Ok(buf.trim_end_matches(['\r', '\n']).to_owned())
}

fn prompt_secret(prompt: &str) -> ErResult<String, CliError> {
    eprint!("{prompt}");
    let _ = io::stderr().flush();
    let echo_off = cfg!(unix)
        && Command::new("stty")
            .arg("-echo")
            .status()
            .is_ok_and(|s| s.success());
    let mut line = String::new();
    let read_res = io::stdin().read_line(&mut line);
    if echo_off {
        let _ = Command::new("stty").arg("echo").status();
        eprintln!();
    }
    read_res.er(|| CliError::new("can't read secret"))?;
    Ok(line.trim_end_matches(['\r', '\n']).to_owned())
}
