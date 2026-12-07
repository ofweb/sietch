//! Who cleans up what: once a setup has an administrator, only it does,
//! for every device's plans, each by its own retention and only among the
//! snapshots from that device. Before that, each device cleans up its own.

use sietch_config::PlanConfig;
use sietch_proto::Failure;
use sietch_sched::{JobKind, cleanup_due};
use sietch_types::{DeviceId, JobPriority, PlanId, Retention, UnixTime};

use super::{Core, shared_failed};
use crate::host::Host;
use crate::ops;
use crate::runner::Runner;

impl<H: Host, R: Runner> Core<H, R> {
    /// The administrator that isn't this device, if there is one.
    pub(super) fn other_administrator(&self) -> Result<Option<DeviceId>, Failure> {
        let this = self.shared.device();
        Ok(self
            .shared
            .administrator()
            .map_err(|e| shared_failed(&e))?
            .map(|(administrator, _)| administrator)
            .filter(|administrator| administrator != this))
    }

    /// A plan of another device, from its settings.
    fn member_plan(&self, device: &DeviceId, plan: &PlanId) -> Result<PlanConfig, Failure> {
        let config = self
            .device_config(device)
            .ok_or_else(|| Failure::new(format!("`{device}` hasn't published its settings yet")))?;
        config.plan.get(plan).cloned().ok_or_else(|| {
            Failure::new(format!(
                "`{device}` has no plan `{plan}`; its plans: {}",
                config
                    .plan
                    .keys()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        })
    }

    /// Checks a cleanup asked for: this device's plans when it may clean up,
    /// another device's on the administrator.
    pub(super) fn checked_cleanup(
        &self,
        plan: PlanId,
        device: Option<DeviceId>,
        dry_run: bool,
    ) -> Result<(JobKind, JobPriority), Failure> {
        let no_retention = |plan: &PlanId| {
            Failure::new(format!(
                "plan `{plan}` has no retention, so cleanup would remove nothing; add one, like \
                 `retention = {{ daily = 7, weekly = 4 }}`"
            ))
        };
        let Some(device) = self.other_device(device) else {
            if !dry_run && let Some(administrator) = self.other_administrator()? {
                return Err(Failure::new(format!(
                    "cleanup runs on the setup's administrator, `{administrator}`, which cleans \
                     up every device's plans; there, `sietch cleanup {plan} --device {}` cleans \
                     up this one now",
                    self.shared.device()
                )));
            }
            let loaded = self.loaded()?;
            let config = loaded
                .config
                .plan
                .get(&plan)
                .ok_or_else(|| ops::unknown_plan(&loaded.config, &plan))?;
            if config.retention.is_none() {
                return Err(no_retention(&plan));
            }
            let priority = config.priority;
            return Ok((
                JobKind::Cleanup {
                    plan,
                    device: None,
                    destination: None,
                    dry_run,
                },
                priority,
            ));
        };
        if let Some(administrator) = self.other_administrator()? {
            return Err(Failure::new(format!(
                "only the setup's administrator, `{administrator}`, cleans up other devices' plans"
            )));
        }
        if self
            .shared
            .administrator()
            .map_err(|e| shared_failed(&e))?
            .is_none()
        {
            return Err(Failure::new(
                "each device cleans up its own plans until the setup has an administrator",
            ));
        }
        let config = self.member_plan(&device, &plan)?;
        if config.retention.is_none() {
            return Err(no_retention(&plan));
        }
        let loaded = self.loaded()?;
        if !loaded.config.destination.contains_key(&config.destination) {
            return Err(Failure::new(format!(
                "`{device}` backs up plan `{plan}` to `{}`, which this device has no \
                 destination for",
                config.destination
            )));
        }
        Ok((
            JobKind::Cleanup {
                plan,
                device: Some(device),
                destination: Some(config.destination),
                dry_run,
            },
            JobPriority::Background,
        ))
    }

    /// The retention another device's cleanup applies, from its settings.
    pub(super) fn cleanup_retention(&self, kind: &JobKind) -> Result<Option<Retention>, Failure> {
        match kind {
            JobKind::Cleanup {
                plan,
                device: Some(device),
                ..
            } => self
                .member_plan(device, plan)?
                .retention
                .map(Some)
                .ok_or_else(|| Failure::new(format!("plan `{plan}` has no retention any more"))),
            _ => Ok(None),
        }
    }

    /// On the administrator: queues a cleanup of each member's plan that
    /// has backed up and hasn't been cleaned up for a day.
    pub(super) fn enqueue_member_cleanups(&mut self, now: UnixTime) -> Result<(), Failure> {
        let this = self.shared.device().clone();
        match self.shared.administrator().map_err(|e| shared_failed(&e))? {
            Some((administrator, _)) if administrator == this => {}
            _ => return Ok(()),
        }
        let Some(loaded) = self.config.loaded.clone() else {
            return Ok(());
        };
        let members = self.shared.members().map_err(|e| shared_failed(&e))?;
        for member in members {
            if member.device == this || member.removed.is_some() {
                continue;
            }
            let Some(config) = self.device_config(&member.device) else {
                continue;
            };
            for (plan, plan_config) in &config.plan {
                if plan_config.retention.is_none()
                    || !loaded
                        .config
                        .destination
                        .contains_key(&plan_config.destination)
                {
                    continue;
                }
                let ran = self
                    .shared
                    .plan_status(&member.device, plan)
                    .map_err(|e| shared_failed(&e))?
                    .last_success
                    .is_some();
                let last = self
                    .shared
                    .cleaned_up_by_administrator(&member.device, plan)
                    .map_err(|e| shared_failed(&e))?;
                let kind = JobKind::Cleanup {
                    plan: plan.clone(),
                    device: Some(member.device.clone()),
                    destination: Some(plan_config.destination.clone()),
                    dry_run: false,
                };
                if ran && cleanup_due(last, now) && !self.queue.has(&kind) {
                    self.enqueue(kind, JobPriority::Background)?;
                }
            }
        }
        Ok(())
    }
}
