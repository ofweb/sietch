//! `sietch invite`, `sietch join` and `sietch devices`: the computers in a
//! setup.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::PathBuf;

use clap::{Args, Subcommand};
use exn::{Exn, ResultExt};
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
    /// How this computer gets a destination's password, when not as the
    /// invite says: `nas=op://Family/nas/password`.
    #[arg(long = "password", value_name = "DEST=REF", value_parser = pair::<SecretRef>)]
    pub passwords: Vec<(DestinationId, SecretRef)>,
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
    pub fn request(&self) -> Result<Request, Exn<CliError>> {
        let file = std::path::absolute(&self.invite)
            .or_raise(|| CliError::new(format!("can't find {}", self.invite.display())))?;
        Ok(Request::Join {
            file: file.to_string_lossy().into_owned(),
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
    /// List the devices in the setup, and when each was last heard from.
    Ls,
    /// Take a device out of the setup: what it writes from now on doesn't
    /// count. Its backups stay.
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

pub fn invite(env: &Env, args: &InviteArgs) -> Result<(), Exn<CliError>> {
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
    write_private(&out, &invite)
        .or_raise(|| CliError::new(format!("can't write {}", out.display())))?;
    println!(
        "Wrote the invite for `{device}` to {}. On that computer, run\n\n    sietch join {}\n\n\
         then delete the file. It joins once this device reads its records: within ten \
         minutes, or at the next `sietch sync`.",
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

pub fn join(env: &Env, args: &JoinArgs) -> Result<(), Exn<CliError>> {
    let response = answer(env, args.request()?)?;
    let Response::Joined {
        device,
        administrator,
        file,
    } = response
    else {
        return Err(unexpected(&response));
    };
    println!(
        "This computer is `{device}` now, and {file} has the setup's destinations. It is a \
         member once `{administrator}` reads its records; `sietch devices` shows the setup."
    );
    Ok(())
}

pub fn devices(env: &Env, args: &DevicesArgs) -> Result<(), Exn<CliError>> {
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
    let mut table = Table::new(["DEVICE", "ROLE", "SEEN", "PLANS", "STATE"]);
    for device in &view.devices {
        let name = if device.this {
            format!("{} (this)", device.device)
        } else {
            device.device.to_string()
        };
        let state = if let Some(removed) = device.removed_at {
            format!("removed {}", relative(removed, view.now))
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
                .role
                .map_or_else(|| "-".to_owned(), |role| role.to_string()),
            device
                .seen_at
                .map_or_else(|| "never".to_owned(), |seen| relative(seen, view.now)),
            device.plans.to_string(),
            state,
        ]);
    }
    let mut out = table.render();
    if view.administrator.is_none() {
        out.push_str(
            "\nThe setup has no administrator yet: the first device to `sietch invite` \
             another becomes it.\n",
        );
    }
    for invited in &view.invited {
        out.push_str(&format!("\nInvited, not joined yet: `{invited}`\n"));
    }
    out
}
