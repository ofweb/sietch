//! A missing enrolled volume waits in the queue. An unexpected filesystem
//! or failed probe must be visible and must never be used for a backup.
use sietch_config::{Config, Volume};
use sietch_os::{VolumeState, volume_state};
use sietch_proto::Failure;
use sietch_types::PlanId;

pub(crate) fn absent(volume: &Volume) -> bool {
    matches!(
        volume_state(&volume.mount, &volume.uuid),
        Ok(VolumeState::Disconnected)
    )
}

pub(crate) fn plan_waits(config: &Config, id: &PlanId) -> bool {
    config.plan.get(id).is_some_and(|p| {
        p.source_volume.as_ref().is_some_and(absent)
            || config
                .destination
                .get(&p.destination)
                .and_then(|d| d.volume.as_ref())
                .is_some_and(absent)
    })
}

pub(crate) fn require(volume: Option<&Volume>) -> Result<(), Failure> {
    let Some(v) = volume else { return Ok(()) };
    let mount = &v.mount;
    match volume_state(mount, &v.uuid) {
        Ok(VolumeState::Connected) => Ok(()),
        Ok(VolumeState::Disconnected) => {
            Err(Failure::new(format!("Drive disconnected at {mount}")))
        }
        Ok(VolumeState::WrongVolume) => Err(Failure::new(format!(
            "A different drive is mounted at {mount}"
        ))),
        Err(err) => Err(crate::failure(
            format!("Cannot verify the drive at {mount}"),
            &err,
        )),
    }
}

/// Never scan the directory that becomes visible underneath a missing drive.
pub(crate) fn unavailable_sources(config: &Config) -> Vec<String> {
    config
        .plan
        .values()
        .filter_map(|p| p.source_volume.as_ref())
        .filter(|v| require(Some(v)).is_err())
        .map(|v| v.mount.clone())
        .collect()
}

pub(crate) fn require_path(config: &Config, path: &str) -> Result<(), Failure> {
    for volume in config
        .plan
        .values()
        .filter_map(|p| p.source_volume.as_ref())
    {
        if sietch_rules::is_within(path, &volume.mount) {
            require(Some(volume))?;
        }
    }
    Ok(())
}
