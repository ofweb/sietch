//! `sietch invite`, `sietch join` and `sietch devices`: pairing computers,
//! each with its own repositories, so each can read the others' backups.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::PathBuf;

use clap::{Args, Subcommand};
use er::*;
use sietch_proto::{DevicesView, Request, Response};
use sietch_types::{DestinationId, DeviceId, SecretRef};

use crate::client::{answer, unexpected};
use crate::status_cmd::relative;
use crate::table::Table;
use crate::{CliError, Env};

#[derive(Debug, Args)]
pub struct InviteArgs {
    /// The id the new computer joins as, such as `desk`.
    pub device: DeviceId,
    /// Where to write the invite; `-` prints it [default:
    /// ./sietch-invite-<device>.toml]
    #[arg(long, value_name = "FILE")]
    pub out: Option<PathBuf>,
}

impl InviteArgs {
    pub fn request(&self) -> Request {
        Request::Invite {
            device: self.device.clone(),
        }
    }
}

#[derive(Debug, Args)]
pub struct JoinArgs {
    /// The invite file `sietch invite` wrote.
    pub invite: PathBuf,
    /// Where a destination is on this computer, when not where the invite
    /// says: `nas=/mnt/nas`.
    #[arg(long = "path", value_name = "DEST=PATH", value_parser = pair::<String>)]
    pub paths: Vec<(DestinationId, String)>,
    /// Where this computer's repository password for a destination is
    /// kept, instead of one derived from its key:
    /// `nas=op://Family/nas/password`.
    #[arg(long = "password", value_name = "DEST=REF", value_parser = pair::<SecretRef>)]
    pub passwords: Vec<(DestinationId, SecretRef)>,
    /// Inspect the invite's secret providers and verify references live without
    /// modifying config.
    #[arg(long)]
    pub inspect: bool,
    /// Print JSON instead of text (with `--inspect`).
    #[arg(long)]
    pub json: bool,
}

fn pair<T: std::str::FromStr>(text: &str) -> Result<(DestinationId, T), String>
where
    T::Err: std::fmt::Display,
{
    let (dest, value) = text
        .split_once('=')
        .ok_or_else(|| format!("`{text}` isn't DEST=VALUE"))?;
    Ok((
        dest.parse().map_err(|err| format!("{err}"))?,
        value.parse().map_err(|err| format!("{err}"))?,
    ))
}

impl JoinArgs {
    pub fn request(&self) -> ErResult<Request, CliError> {
        let invite = std::fs::read_to_string(&self.invite)
            .er(|| CliError::new(format!("can't read {}", self.invite.display())))?;
        if self.inspect {
            return Ok(Request::JoinInspect { invite });
        }
        Ok(Request::Join {
            invite,
            paths: self.paths.iter().cloned().collect::<BTreeMap<_, _>>(),
            passwords: self.passwords.iter().cloned().collect::<BTreeMap<_, _>>(),
        })
    }
}

#[derive(Debug, Args)]
pub struct DevicesArgs {
    #[command(subcommand)]
    pub command: Option<DevicesCommand>,
    /// Print JSON instead of text.
    #[arg(long, global = true)]
    pub json: bool,
}

#[derive(Debug, Subcommand)]
pub enum DevicesCommand {
    /// List the devices paired with this one, directly or through another,
    /// and when each was last heard from.
    Ls,
    /// Unpair a device, such as a lost laptop: what it writes from now on
    /// doesn't count, and every device takes back the keys it gave it to
    /// read its backups. Its own backups stay, readable from here.
    Rm { device: DeviceId },
}

impl DevicesArgs {
    pub fn request(&self) -> Request {
        match &self.command {
            None | Some(DevicesCommand::Ls) => Request::Devices,
            Some(DevicesCommand::Rm { device }) => Request::DeviceRemove {
                device: device.clone(),
            },
        }
    }
}

pub fn invite(env: &Env, args: &InviteArgs) -> ErResult<(), CliError> {
    let response = answer(env, args.request())?;
    let Response::Invited { device, invite, .. } = response else {
        return Err(unexpected(&response));
    };
    let out = args
        .out
        .clone()
        .unwrap_or_else(|| PathBuf::from(format!("sietch-invite-{device}.toml")));
    if out.as_os_str() == "-" {
        print!("{invite}");
        return Ok(());
    }
    write_private(&out, &invite).er(|| CliError::new(format!("can't write {}", out.display())))?;
    println!(
        "Wrote the invite for `{device}` to {}. On that computer, run\n\n    sietch join {}\n\n\
         then delete the file. The two are paired once this device reads that one's records: \
         within ten minutes, or at the next `sietch sync`.",
        out.display(),
        out.file_name().map_or_else(
            || out.display().to_string(),
            |name| name.to_string_lossy().into_owned()
        ),
    );
    Ok(())
}

/// Writes a file only its owner can read: an invite lets a computer join.
fn write_private(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path)?.write_all(text.as_bytes())
}

pub fn join(env: &Env, args: &JoinArgs) -> ErResult<(), CliError> {
    let response = answer(env, args.request()?)?;
    if let Response::JoinInspect(view) = response {
        if args.json {
            return crate::print_json(&view);
        }
        println!(
            "Invite for `{}` from `{}` ({} destination(s)):",
            view.device,
            view.from,
            view.destinations.len()
        );
        if !view.missing_providers.is_empty() {
            println!(
                "  Missing secret providers on this computer: {}",
                view.missing_providers.join(", ")
            );
            println!("  Configure them with `sietch secrets setup <provider>` before joining.");
        }
        for check in &view.checks {
            let status = if check.resolvable {
                format!("OK ({} bytes)", check.resolved_bytes.unwrap_or(0))
            } else {
                check
                    .error
                    .clone()
                    .unwrap_or_else(|| "cannot resolve".to_owned())
            };
            println!(
                "  {}.{} ({}): {status}",
                check.destination, check.field, check.reference
            );
        }
        return Ok(());
    }
    let Response::Joined {
        device,
        inviter,
        file,
    } = response
    else {
        return Err(unexpected(&response));
    };
    println!(
        "This computer is `{device}` now, and {file} has `{inviter}`'s destinations. \
         `sietch dest init <dest>` makes this device's own repository in each; the two are \
         paired once `{inviter}` reads its records. `sietch devices` shows them."
    );
    Ok(())
}

pub fn devices(env: &Env, args: &DevicesArgs) -> ErResult<(), CliError> {
    let response = answer(env, args.request())?;
    let Response::Devices(view) = response else {
        return Err(unexpected(&response));
    };
    if args.json {
        return crate::print_json(&view);
    }
    print!("{}", render(&view));
    Ok(())
}

fn render(view: &DevicesView) -> String {
    let mut table = Table::new(["DEVICE", "VIA", "SEEN", "PLANS", "STATE"]);
    for device in &view.devices {
        let name = if device.this {
            format!("{} (this)", device.device)
        } else {
            device.device.to_string()
        };
        let state = if let Some(removed) = device.removed_at {
            let by: Vec<String> = device.removed_by.iter().map(|d| format!("`{d}`")).collect();
            format!(
                "removed {} by {}",
                relative(removed, view.now),
                by.join(", ")
            )
        } else if device.stale {
            "stale: not heard from for over two days".to_owned()
        } else if device.failing > 0 {
            format!(
                "{} failing",
                crate::count(u64::from(device.failing), "plan")
            )
        } else if device.stale_plans > 0 {
            format!(
                "{} overdue",
                crate::count(u64::from(device.stale_plans), "plan")
            )
        } else {
            "ok".to_owned()
        };
        table.row([
            name,
            device
                .via
                .as_ref()
                .map_or_else(|| "-".to_owned(), ToString::to_string),
            device
                .seen_at
                .map_or_else(|| "never".to_owned(), |seen| relative(seen, view.now)),
            device.plans.to_string(),
            state,
        ]);
    }
    let mut out = table.render();
    if view.devices.len() == 1 {
        out.push_str("\nNo other devices yet: `sietch invite <device>` pairs one.\n");
    }
    for invited in &view.invited {
        out.push_str(&format!("\nInvited, not joined yet: `{invited}`\n"));
    }
    out
}
