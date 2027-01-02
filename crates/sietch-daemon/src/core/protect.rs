//! Preview and apply one scoped rule through normal configuration history.
use super::Core;
use crate::{Host, Runner, settings};
use sietch_proto::{Failure, Response};
use sietch_rules::{Action, EvalContext, FileKind, MatcherSpec, RuleSpec};
use sietch_types::PlanId;
use sietch_walk::{PathInfo, Walker};
use std::hash::{DefaultHasher, Hash, Hasher};

impl<H: Host, R: Runner> Core<H, R> {
    pub(super) fn protect(
        &mut self,
        reply: &super::Replier,
        path: &str,
        plan: &PlanId,
        new_destination: Option<&sietch_types::DestinationId>,
        schedule: Option<&str>,
        expected: Option<&str>,
    ) -> Result<Option<Response>, Failure> {
        let home = &self.paths.home;
        let path = crate::ops::absolute(path, home)?;
        let current = settings::local_files(&self.paths.config_dir, home)?;
        let before = settings::load_files(&current, home)?;
        let mount = before
            .config
            .plan
            .values()
            .filter_map(|p| p.source_volume.as_ref())
            .filter(|v| sietch_rules::is_within(&path, &v.mount))
            .max_by_key(|v| v.mount.len());
        crate::volume::require_path(&before.config, &path)?;
        let mut writes = std::collections::BTreeMap::new();
        if let Some(destination) = new_destination {
            if before.config.plan.contains_key(plan) {
                return Err(Failure::new("Choose a new plan name"));
            }
            let mut text = sietch_config::add_plan(
                &current[settings::MAIN],
                plan.as_str(),
                destination.as_str(),
                schedule.unwrap_or("manual"),
                &[],
            )
            .map_err(|e| Failure::new(e.to_string()))?;
            if let Some(volume) = mount {
                text = sietch_config::enroll_volume(&text, plan.as_str(), false, None, volume)
                    .map_err(|e| Failure::new(e.to_string()))?;
            }
            writes.insert(settings::MAIN.to_owned(), text);
        } else {
            if schedule.is_some() {
                return Err(Failure::new(
                    "Choose a new destination to create a schedule",
                ));
            }
            let target = before
                .config
                .plan
                .get(plan)
                .ok_or_else(|| crate::ops::unknown_plan(&before.config, plan))?;
            if target.source_volume.as_ref() != mount {
                return Err(Failure::new("Use a separate plan for this drive"));
            }
        }
        let copies = self
            .shared
            .copy_targets()
            .map_err(|e| super::shared_failed(&e))?;
        if copies.contains(&path) {
            return Err(Failure::new(
                "This is a received copy. Back up the original on its home device.",
            ));
        }
        let ctx = EvalContext {
            now: self.host.now(),
        };
        let chain = Walker::new(&before.engine, ctx, None).chain(&path);
        let info = chain
            .last()
            .filter(|i| i.exists)
            .ok_or_else(|| Failure::new("Cannot read the selected path"))?;
        if chain
            .iter()
            .any(|i| i.kind == FileKind::Symlink && i.path != path)
        {
            return Err(Failure::new(
                "Choose the original folder instead of following a symbolic link",
            ));
        }
        let folder = info.kind == FileKind::Dir;
        if folder
            && before
                .config
                .plan
                .values()
                .filter_map(|p| p.source_volume.as_ref())
                .any(|v| v.mount != path && sietch_rules::is_within(&v.mount, &path))
        {
            return Err(Failure::new(
                "This folder contains a removable drive. Choose separate folders for each drive.",
            ));
        }
        let metas: Vec<_> = chain.iter().map(PathInfo::meta).collect();
        let old = before.engine.explain(&metas, &ctx);
        let already_scanned = before
            .engine
            .roots()
            .paths
            .iter()
            .any(|r| sietch_rules::is_within(&path, r));
        if already_scanned && old.plans.iter().any(|p| &p.plan == plan) {
            return Err(Failure::new(
                "Already covered. Run the existing plan instead.",
            ));
        }
        // Earlier folder rules leave all subsequent exclusions intact.
        // Individual files may explicitly override an earlier exclusion.
        let (file, index) = if folder {
            ("sietch.toml".to_owned(), 0)
        } else {
            before.rule_origins.last().map_or_else(
                || ("sietch.toml".to_owned(), 0),
                |r| (r.at.file.clone(), r.index_in_file + 1),
            )
        };
        let mut rule = RuleSpec::new(format!("path:{path}"), Action::Include);
        if !folder {
            rule.matcher = MatcherSpec::All {
                all: vec![
                    rule.matcher,
                    MatcherSpec::Expr(format!("type:{}", info.kind.as_str())),
                ],
            };
        }
        if folder || (already_scanned && !old.plans.is_empty()) {
            // Adding another copy cannot drop coverage at existing destinations.
            rule.to_add.push(plan.clone());
        } else {
            // Do not reactivate old routing left behind by an exclusion.
            rule.to = Some(vec![plan.clone()]);
        }
        let base = writes.get(&file).unwrap_or(&current[&file]);
        let text = sietch_config::insert_rule(base, index, &rule)
            .map_err(|err| Failure::new(err.to_string()))?;
        writes.insert(file, text);
        let edits: Vec<_> = writes
            .iter()
            .map(|(k, v)| (k.clone(), Some(v.clone())))
            .collect();
        let after = self.check_after(&current, &edits, true)?;
        let target = &after.config.plan[plan];
        let explanation = after.engine.explain(&metas, &ctx);
        if !explanation.plans.iter().any(|p| &p.plan == plan)
            || !after
                .engine
                .roots()
                .paths
                .iter()
                .any(|r| sietch_rules::is_within(&path, r))
        {
            return Err(Failure::new(
                "Another rule prevents coverage. Review the matching rules before saving.",
            ));
        }
        let mut hash = DefaultHasher::new();
        (&current, &writes, info.kind.as_str(), info.size, info.mtime).hash(&mut hash);
        let revision = format!("{:016x}", hash.finish());
        let Some(expected) = expected else {
            let index = after.engine.plan_index(plan).expect("validated plan");
            let destination = target.destination.clone();
            let schedule = target.schedule.to_string();
            let retention = crate::ops::local::retention(target);
            return self.off_core(reply, move |paths| {
                let mut selection = Walker::new(&after.engine, ctx, None)
                    .select(std::slice::from_ref(&path), index);
                if !selection.unreadable.is_empty() {
                    return Err(Failure::new(
                        "Some selected paths could not be read. Check permissions and preview again.",
                    ));
                }
                let intos: Vec<_> = after.receives.iter().map(|r| r.into.as_str()).collect();
                crate::receiving::skip_copies(&mut selection.paths, &copies, &intos);
                if selection.paths.is_empty() {
                    return Err(Failure::new("The proposed plan would not back up this path."));
                }
                crate::volume::require_path(&after.config, &path)?;
                if settings::local_files(&paths.config_dir, &paths.home)? != current {
                    return Err(Failure::new("Settings changed while previewing. Review again."));
                }
                selection.paths.sort();
                let selected_paths = selection.paths.len();
                selection.paths.truncate(12);
                Ok(Response::ProtectionPreview {
                    selected_paths,
                    sample: selection.paths,
                    revision,
                    explanation,
                    folder,
                    destination,
                    schedule,
                    retention,
                    overrides_exclusion: old.verdict == sietch_rules::Verdict::Excluded,
                })
            });
        };
        if revision != expected {
            return Err(Failure::new(
                "The configuration or file changed. Preview again before saving.",
            ));
        }
        crate::volume::require_path(&before.config, &path)?;
        self.save_reviewed(&current, edits, format!("Back up {path} with {plan}"))
            .map(Some)
    }

    fn save_reviewed(
        &mut self,
        current: &std::collections::BTreeMap<String, String>,
        writes: Vec<crate::history::Write>,
        summary: String,
    ) -> Result<Response, Failure> {
        let saved = crate::history::save_checked(
            &self.paths.config_dir,
            &self.paths.home,
            writes,
            summary,
            self.host.now(),
            Some(current),
        )?
        .ok_or_else(crate::history::unchanged)?;
        self.refresh_config();
        Ok(Response::ConfigSaved(saved))
    }
}

impl<H: Host, R: Runner> Core<H, R> {
    pub(super) fn enroll_drive(
        &mut self,
        mount: &str,
        target: &str,
        destination: bool,
        split: Option<&PlanId>,
        expected: Option<&str>,
    ) -> Result<Response, Failure> {
        let mount = crate::ops::absolute(mount, &self.paths.home)?;
        let uuid = sietch_os::volume_uuid(&mount)
            .map_err(|e| crate::failure("Cannot identify this drive", &e))?;
        let volume = sietch_config::Volume {
            mount: mount.clone(),
            uuid: uuid.clone(),
        };
        let current = settings::local_files(&self.paths.config_dir, &self.paths.home)?;
        let before = settings::load_files(&current, &self.paths.home)?;
        let (file, text) = current
            .iter()
            .find(|(_, text)| {
                if destination {
                    sietch_config::defines_destination(text, target)
                } else {
                    sietch_config::defines_plan(text, target)
                }
            })
            .ok_or_else(|| Failure::new("Choose an existing destination or plan"))?;
        let mut writes = std::collections::BTreeMap::new();
        let updated = sietch_config::enroll_volume(
            text,
            target,
            destination,
            split.map(PlanId::as_str),
            &volume,
        )
        .map_err(|err| Failure::new(err.to_string()))?;
        writes.insert(file.clone(), updated);
        let mut affected = 0;
        if !destination {
            let original = PlanId::new(target).map_err(|err| Failure::new(err.to_string()))?;
            if !before
                .engine
                .roots()
                .paths
                .iter()
                .any(|r| sietch_rules::is_within(&mount, r) || sietch_rules::is_within(r, &mount))
            {
                return Err(Failure::new(
                    "This drive is outside the configured scan roots",
                ));
            }
            affected = self
                .shared
                .current_versions(&original)
                .map_err(|e| super::shared_failed(&e))?
                .into_iter()
                .filter(|v| {
                    sietch_rules::is_within(&v.version.path, &mount)
                        && v.version.kind != sietch_catalog::FileKind::Dir
                })
                .count();
            if let Some(new) = split {
                if before.config.plan.contains_key(new) {
                    return Err(Failure::new("Choose a new plan name"));
                }
                let (rule_file, index) = before.rule_origins.last().map_or_else(
                    || ("sietch.toml".to_owned(), 0),
                    |r| (r.at.file.clone(), r.index_in_file + 1),
                );
                let mut rule = RuleSpec::new(format!("path:{mount}"), Action::Include);
                rule.action = None;
                rule.if_routed_to = Some(original.clone());
                rule.to_remove.push(original);
                rule.to_add.push(new.clone());
                let text = writes.get(&rule_file).unwrap_or(&current[&rule_file]);
                let updated = sietch_config::insert_rule(text, index, &rule)
                    .map_err(|e| Failure::new(e.to_string()))?;
                writes.insert(rule_file, updated);
            }
        }
        let changes: Vec<_> = writes
            .iter()
            .map(|(k, v)| (k.clone(), Some(v.clone())))
            .collect();
        self.check_after(&current, &changes, true)?;
        let mut hash = DefaultHasher::new();
        (&current, &writes, affected).hash(&mut hash);
        let revision = format!("{:016x}", hash.finish());
        let Some(expected) = expected else {
            return Ok(Response::DrivePreview {
                revision,
                mount,
                uuid,
                affected,
            });
        };
        if revision != expected {
            return Err(Failure::new(
                "Drive or configuration changed. Review again before saving.",
            ));
        }
        crate::volume::require(Some(&volume))?;
        self.save_reviewed(&current, changes, format!("Enrolled {mount} for {target}"))
    }
}
