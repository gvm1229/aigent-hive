//! Strict, reloadable role configuration. No host or credential access.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// Map a legacy 0.16.x role name to its canonical 0.17.0 3-role name.
/// Non-legacy names (including custom roles) are returned unchanged.
#[must_use]
pub fn canonical_role_name(name: &str) -> &str {
    match name {
        "hive-complex-implementer" => "orchestrator",
        "hive-routine-implementer" | "hive-article-writer" | "hive-design-specialist" => "worker",
        "hive-research-specialist" | "hive-independent-judge" => "advisor",
        other => other,
    }
}

/// The roster table name used before 0.17.0-test.9 (OV170-072).
pub const LEGACY_TABLE: &str = "gods";
/// The roster table name for sub-function roles.
pub const TABLE: &str = "sub_functions";
/// Load notice for a roster that still uses the old table name.
pub const LEGACY_TABLE_NOTICE: &str = "roster.toml uses the old [gods] table; it is read as [sub_functions]. `hive update` renames it in the user roster and `hive project sync` in the project roster";

/// The provider policy key used before 0.17.0 (OV170-112).
pub const LEGACY_LOOP_KEY: &str = "overnight";
/// The provider policy key for autonomous loops.
pub const LOOP_KEY: &str = "autonomous_loop";
/// Load notice for a roster that still uses the old provider policy key.
pub const LEGACY_LOOP_KEY_NOTICE: &str = "roster.toml uses the old overnight key under [providers.<name>]; it is read as autonomous_loop. `hive update` renames it in the user roster and `hive project sync` in the project roster";

/// Whether roster text has the old `[gods]` table at the top level.
#[must_use]
pub fn has_legacy_table(text: &str) -> bool {
    toml::from_str::<toml::Table>(text).is_ok_and(|table| table.contains_key(LEGACY_TABLE))
}

/// Whether some `[providers.<name>]` table still uses the old `overnight` key.
#[must_use]
pub fn has_legacy_loop_key(text: &str) -> bool {
    toml::from_str::<toml::Table>(text).is_ok_and(|table| legacy_loop_providers(&table) > 0)
}

/// Every old name the roster text still uses, as `(old, new)` pairs for reports.
#[must_use]
pub fn legacy_names(text: &str) -> Vec<(&'static str, &'static str)> {
    let mut names = Vec::new();
    if has_legacy_table(text) {
        names.push(("[gods]", "[sub_functions]"));
    }
    if toml::from_str::<toml::Table>(text)
        .is_ok_and(|table| !providers_with_old_key(&table, true).is_empty())
    {
        names.push((LEGACY_LOOP_KEY, LOOP_KEY));
    }
    names
}

fn legacy_loop_providers(table: &toml::Table) -> usize {
    providers_with_old_key(table, false).len()
}

/// Provider names whose table holds the old `overnight` key; with `renamable`, only those
/// without the new key too (a table with both is left for the person to keep one).
fn providers_with_old_key(table: &toml::Table, renamable: bool) -> Vec<String> {
    table
        .get("providers")
        .and_then(toml::Value::as_table)
        .map_or_else(Vec::new, |providers| {
            providers
                .iter()
                .filter(|(_, provider)| {
                    provider.as_table().is_some_and(|provider| {
                        provider.contains_key(LEGACY_LOOP_KEY)
                            && !(renamable && provider.contains_key(LOOP_KEY))
                    })
                })
                .map(|(name, _)| name.clone())
                .collect()
        })
}

/// Rename the old `[gods]` table to `[sub_functions]` and the old provider key `overnight` to
/// `autonomous_loop`, keeping every other byte, comments included. `Ok(None)` when there is
/// nothing to rename.
/// # Errors
/// Refuses a roster that is not valid TOML, already has both names, or whose old name is
/// written in a form this text rewrite cannot prove it renamed exactly.
pub fn rename_legacy_table(text: &str) -> Result<Option<String>, String> {
    let before: toml::Table =
        toml::from_str(text).map_err(|error| format!("roster.toml is not valid TOML: {error}"))?;
    let mut expected = before.clone();
    let mut changed = false;
    if let Some(roles) = expected.remove(LEGACY_TABLE) {
        if before.contains_key(TABLE) {
            return Err("roster.toml has both [gods] and [sub_functions]; keep one".into());
        }
        expected.insert(TABLE.to_owned(), roles);
        changed = true;
    }
    if let Some(providers) = expected
        .get_mut("providers")
        .and_then(toml::Value::as_table_mut)
    {
        for (_, provider) in providers.iter_mut() {
            let Some(provider) = provider.as_table_mut() else {
                continue;
            };
            // A table with both keys stays as it is (the new key wins when read); it does not
            // block the other renames.
            if provider.contains_key(LOOP_KEY) {
                continue;
            }
            let Some(policy) = provider.remove(LEGACY_LOOP_KEY) else {
                continue;
            };
            provider.insert(LOOP_KEY.to_owned(), policy);
            changed = true;
        }
    }
    if !changed {
        return Ok(None);
    }
    let header = regex::Regex::new(r#"^(\s*\[\s*)(gods|"gods"|'gods')(\s*\])"#)
        .map_err(|error| error.to_string())?;
    let key = regex::Regex::new(r#"^(\s*)(gods|"gods"|'gods')(\s*[.=])"#)
        .map_err(|error| error.to_string())?;
    let any_header = regex::Regex::new(r"^\s*\[").map_err(|error| error.to_string())?;
    let both = providers_with_old_key(&before, false)
        .into_iter()
        .filter(|name| !providers_with_old_key(&before, true).contains(name))
        .collect::<Vec<_>>();
    let provider_header = regex::Regex::new(r"^\s*\[\s*providers\s*\.\s*([A-Za-z0-9_-]+)\s*\]")
        .map_err(|error| error.to_string())?;
    let loop_key = regex::Regex::new(r#"^(\s*)(overnight|"overnight"|'overnight')(\s*=)"#)
        .map_err(|error| error.to_string())?;
    let mut renamed = String::with_capacity(text.len() + 16);
    let mut in_provider = false;
    for line in text.split_inclusive('\n') {
        if any_header.is_match(line) {
            in_provider = provider_header
                .captures(line)
                .is_some_and(|caps| !both.iter().any(|name| name == &caps[1]));
        }
        let line = header.replace(line, |caps: &regex::Captures<'_>| {
            format!("{}{TABLE}{}", &caps[1], &caps[3])
        });
        let line = key.replace(&line, |caps: &regex::Captures<'_>| {
            format!("{}{TABLE}{}", &caps[1], &caps[3])
        });
        let line = if in_provider {
            loop_key.replace(&line, |caps: &regex::Captures<'_>| {
                format!("{}{LOOP_KEY}{}", &caps[1], &caps[3])
            })
        } else {
            line
        };
        renamed.push_str(&line);
    }
    match toml::from_str::<toml::Table>(&renamed) {
        Ok(after) if after == expected => Ok(Some(renamed)),
        _ => Err(
            "roster.toml writes an old name ([gods] or overnight) in a form Hive cannot rename safely; rename it by hand to [sub_functions] or autonomous_loop"
                .into(),
        ),
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Workspace {
    pub provider: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Provider {
    pub minimum_version: Option<String>,
    /// Whether autonomous loops may use this provider (OV170-005). Unset means allow.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub autonomous_loop: Option<OvernightPolicy>,
    /// Old name of `autonomous_loop`, still read (OV170-008); the new key wins when both exist.
    #[serde(skip_serializing)]
    pub overnight: Option<OvernightPolicy>,
    pub roles: BTreeMap<String, Role>,
}

/// Per-provider autonomous-loop policy: `autonomous_loop = "deny"` (old key `overnight`) gives
/// the provider zero loop work.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum OvernightPolicy {
    Allow,
    Deny,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Role {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// `[model_table]` in the user roster.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ModelTableSettings {
    /// `auto` (default) refreshes when the model is chosen; `off` only with `--refresh`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh: Option<crate::model_table::store::RefreshMode>,
}

impl ModelTableSettings {
    fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

/// Notice when a project roster sets `[model_table]`, which only the user roster may set.
pub const PROJECT_MODEL_TABLE_NOTICE: &str = "the project roster's [model_table] is ignored; model table refresh is a user setting in ~/.hive/roster.toml";

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Roster {
    /// U3: `1` from 0.17.0. A roster without it is the unversioned format before 0.17.0 and
    /// reads the same way; people may add it, and Hive never needs it to read the file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schema_version: Option<u32>,
    pub workspace: Workspace,
    pub providers: BTreeMap<String, Provider>,
    pub roles: BTreeMap<String, Role>,
    /// Role per sub-function. Rosters written before 0.17.0-test.9 name this table `[gods]`; it
    /// is read as an alias and renamed by `hive update` and `hive project sync` (OV170-072).
    #[serde(alias = "gods")]
    pub sub_functions: BTreeMap<String, String>,
    /// User limits on model choice per provider (OV170-156). Empty by default.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub model_policy: BTreeMap<String, crate::model_table::select::ModelPolicy>,
    /// Signed model table settings; read from the user roster only.
    #[serde(skip_serializing_if = "ModelTableSettings::is_default")]
    pub model_table: ModelTableSettings,
    /// Which roster layer set a model, effort or policy value: `user-roster` or
    /// `project-roster`. Values from `defaults.toml` have no entry.
    #[serde(skip)]
    origins: BTreeMap<String, &'static str>,
    /// Load-time notices, such as an ignored Antigravity/Gemini provider table.
    #[serde(skip)]
    pub notices: Vec<String>,
    /// Roles whose Antigravity/Gemini selection was ignored at load, with that provider name.
    /// Such a role is kept; it is refused only when it is resolved without a usable model.
    #[serde(skip)]
    restricted_selections: BTreeMap<String, String>,
}

impl Roster {
    /// Read defaults, then user and project overrides, for every invocation.
    /// # Errors
    /// Rejects malformed TOML, unknown keys, unsafe paths and invalid references.
    pub fn load(user_root: &Path, target: &Path) -> Result<Self, String> {
        let mut roster = Self::defaults()?;
        for (root, layer) in [(user_root, "user-roster"), (target, "project-roster")] {
            let relative = Path::new(".hive/roster.toml");
            crate::ensure_no_symlink_ancestors(root, relative).map_err(|e| e.to_string())?;
            match fs::read_to_string(root.join(relative)) {
                Ok(text) => {
                    let mut patch: Self =
                        toml::from_str(&text).map_err(|e| format!("roster: {e}"))?;
                    if has_legacy_table(&text) {
                        patch.notices.push(LEGACY_TABLE_NOTICE.to_owned());
                    }
                    if has_legacy_loop_key(&text) {
                        patch.notices.push(LEGACY_LOOP_KEY_NOTICE.to_owned());
                    }
                    roster.drop_terms_restricted_selections(&mut patch);
                    roster.ignore_terms_restricted_providers(&mut patch);
                    if layer == "project-roster"
                        && patch.model_table != ModelTableSettings::default()
                        && root != user_root
                    {
                        patch.model_table = ModelTableSettings::default();
                        patch.notices.push(PROJECT_MODEL_TABLE_NOTICE.to_owned());
                    }
                    roster.record_origins(&patch, layer);
                    roster.merge(patch);
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        roster.validate()?;
        Ok(roster)
    }

    /// Drop provider tables for Antigravity or Gemini left in user/project roster files.
    ///
    /// They can never be routed for automated work, so keeping them in user/project overrides
    /// would only fail the whole roster. Embedded `defaults.toml` may still carry
    /// `[providers.antigravity]` as a human-interactive reference table.
    fn ignore_terms_restricted_providers(&mut self, patch: &mut Self) {
        let restricted: Vec<String> = patch
            .providers
            .keys()
            .filter(|name| crate::automation_terms::is_terms_restricted(name))
            .cloned()
            .collect();
        for name in restricted {
            patch.providers.remove(&name);
            self.notice(format!(
                "ignored [providers.{name}] in roster.toml: {}",
                crate::automation_terms::ANTIGRAVITY_AUTOMATION_REFUSAL
            ));
        }
    }

    /// Read a 0.16.x roster layer whose workspace or role still selects Antigravity or Gemini.
    ///
    /// Settings are read leniently and refused only when sending (OV170-038). Only the
    /// restricted layer's selection is dropped, with a notice, so an earlier layer's provider
    /// (the user roster under a project roster, or the defaults) stays (OV170-045). The model and
    /// effort beside a restricted role selection are dropped too: they named that provider's
    /// models.
    fn drop_terms_restricted_selections(&mut self, patch: &mut Self) {
        let restricted = |provider: Option<&str>| {
            provider.is_some_and(crate::automation_terms::is_terms_restricted)
        };
        if restricted(patch.workspace.provider.as_deref()) {
            self.notice(format!(
                "roster.toml workspace provider {} is not used for automated work; using {} instead",
                patch.workspace.provider.as_deref().unwrap_or_default(),
                self.workspace
                    .provider
                    .as_deref()
                    .unwrap_or("the default provider")
            ));
            patch.workspace.provider = None;
        }
        for (name, role) in &mut patch.roles {
            if let Some(provider) = role.provider.clone().filter(|p| restricted(Some(p))) {
                self.notice(format!(
                    "roster.toml role {name} selects {provider}, which is not used for automated work; its provider, model and effort there are ignored"
                ));
                role.provider = None;
                role.model = None;
                role.effort = None;
                self.restricted_selections.insert(name.clone(), provider);
            }
        }
    }

    /// Add a load notice once; the same file read as the user and project roster says it once.
    fn notice(&mut self, text: String) {
        if !self.notices.contains(&text) {
            self.notices.push(text);
        }
    }

    /// Embedded role defaults; legacy role files remain the initial source.
    /// # Errors
    /// Returns an error for an invalid embedded profile.
    pub fn defaults() -> Result<Self, String> {
        let mut roster: Self = toml::from_str(include_str!("../../../harness/roles/defaults.toml"))
            .map_err(|e| e.to_string())?;
        for sub_function in crate::sub_functions::SUB_FUNCTIONS {
            roster
                .sub_functions
                .insert(sub_function.name.into(), sub_function.role.into());
        }
        Ok(roster)
    }

    fn merge(&mut self, patch: Self) {
        for notice in &patch.notices {
            self.notice(notice.clone());
        }
        if patch.workspace.provider.is_some() {
            self.workspace = patch.workspace;
        }
        for (name, provider) in patch.providers {
            let current = self.providers.entry(name).or_default();
            let explicit_roles: std::collections::BTreeSet<String> =
                provider.roles.keys().cloned().collect();
            for (role_name, role_patch) in provider.roles {
                let canonical = canonical_role_name(&role_name).to_owned();
                let should_alias = matches!(
                    role_name.as_str(),
                    "hive-complex-implementer" | "hive-routine-implementer"
                ) && !explicit_roles.contains(&canonical);
                let role = current.roles.entry(role_name).or_default();
                if role_patch.provider.is_some() {
                    role.provider.clone_from(&role_patch.provider);
                }
                if role_patch.model.is_some() {
                    role.model.clone_from(&role_patch.model);
                }
                if role_patch.effort.is_some() {
                    role.effort.clone_from(&role_patch.effort);
                }
                if should_alias {
                    let aliased = current.roles.entry(canonical).or_default();
                    if role_patch.provider.is_some() {
                        aliased.provider = role_patch.provider;
                    }
                    if role_patch.model.is_some() {
                        aliased.model = role_patch.model;
                    }
                    if role_patch.effort.is_some() {
                        aliased.effort = role_patch.effort;
                    }
                }
            }
            if provider.minimum_version.is_some() {
                current.minimum_version = provider.minimum_version;
            }
            if let Some(policy) = provider.autonomous_loop.or(provider.overnight) {
                current.autonomous_loop = Some(policy);
                current.overnight = None;
            }
        }
        let explicit_roles: std::collections::BTreeSet<String> =
            patch.roles.keys().cloned().collect();
        for (name, role) in patch.roles {
            let canonical = canonical_role_name(&name).to_owned();
            let should_alias = matches!(
                name.as_str(),
                "hive-complex-implementer" | "hive-routine-implementer"
            ) && !explicit_roles.contains(&canonical);
            let current = self.roles.entry(name).or_default();
            if role.provider.is_some() {
                current.provider.clone_from(&role.provider);
            }
            if role.model.is_some() {
                current.model.clone_from(&role.model);
            }
            if role.effort.is_some() {
                current.effort.clone_from(&role.effort);
            }
            if should_alias {
                let aliased = self.roles.entry(canonical).or_default();
                if role.provider.is_some() {
                    aliased.provider = role.provider;
                }
                if role.model.is_some() {
                    aliased.model = role.model;
                }
                if role.effort.is_some() {
                    aliased.effort = role.effort;
                }
            }
        }
        for (name, role) in patch.sub_functions {
            self.sub_functions.insert(name, role);
        }
        for (provider, policy) in patch.model_policy {
            self.model_policy
                .entry(provider)
                .or_default()
                .narrow(policy);
        }
        if patch.model_table.refresh.is_some() {
            self.model_table = patch.model_table;
        }
    }

    /// Remember which layer set each model, effort and policy value.
    fn record_origins(&mut self, patch: &Self, layer: &'static str) {
        let mut mark = |key: String| {
            self.origins.insert(key, layer);
        };
        for (name, role) in &patch.roles {
            for name in [name.as_str(), canonical_role_name(name)] {
                if role.model.is_some() {
                    mark(format!("roles.{name}.model"));
                }
                if role.effort.is_some() {
                    mark(format!("roles.{name}.effort"));
                }
            }
        }
        for (provider, entry) in &patch.providers {
            for (name, role) in &entry.roles {
                for name in [name.as_str(), canonical_role_name(name)] {
                    if role.model.is_some() {
                        mark(format!("providers.{provider}.roles.{name}.model"));
                    }
                    if role.effort.is_some() {
                        mark(format!("providers.{provider}.roles.{name}.effort"));
                    }
                }
            }
        }
        for (provider, policy) in &patch.model_policy {
            if policy.default_tier.is_some() {
                mark(format!("model_policy.{provider}.default_tier"));
            }
        }
    }

    /// The layer that set `[model_policy.<provider>].<key>`.
    #[must_use]
    pub fn policy_source(&self, provider: &str, key: &str) -> &'static str {
        self.origins
            .get(&format!("model_policy.{provider}.{key}"))
            .copied()
            .unwrap_or("default")
    }

    /// A model the user or project roster names for `role` on `host`, with its effort when the
    /// roster names one too. A model from `defaults.toml` is not a direct choice.
    #[must_use]
    pub fn direct_model(
        &self,
        host: &str,
        role: &str,
    ) -> Option<crate::model_table::select::Direct> {
        let origin = |key: String| self.origins.get(&key).copied();
        let role_entry = self.roles.get(role);
        let same_provider = role_entry
            .and_then(|r| r.provider.as_deref())
            .is_none_or(|p| p == host);
        let from_role = |field: &str, value: Option<&String>| {
            let source = origin(format!("roles.{role}.{field}"))?;
            same_provider.then_some((value?.clone(), source))
        };
        let from_provider = |field: &str| {
            let entry = self.providers.get(host)?.roles.get(role)?;
            let value = if field == "model" {
                entry.model.as_ref()
            } else {
                entry.effort.as_ref()
            };
            let source = origin(format!("providers.{host}.roles.{role}.{field}"))?;
            Some((value?.clone(), source))
        };
        let model = from_role("model", role_entry.and_then(|r| r.model.as_ref()))
            .or_else(|| from_provider("model"))?;
        let effort = from_role("effort", role_entry.and_then(|r| r.effort.as_ref()))
            .or_else(|| from_provider("effort"));
        Some(crate::model_table::select::Direct::new(
            model.0, model.1, effort,
        ))
    }

    /// The model and effort `defaults.toml` gives `role` on `host`: the seed of last resort.
    #[must_use]
    pub fn seed_role(&self, host: &str, role: &str) -> Option<(String, String)> {
        let defaults = Self::defaults().ok()?;
        let entry = defaults.providers.get(host)?.roles.get(role)?;
        Some((entry.model.clone()?, entry.effort.clone()?))
    }

    /// Whether autonomous loops may give work to `provider`; only `"deny"` refuses.
    #[must_use]
    pub fn overnight_allowed(&self, provider: &str) -> bool {
        self.providers
            .get(provider)
            .and_then(|provider| provider.autonomous_loop.or(provider.overnight))
            != Some(OvernightPolicy::Deny)
    }

    fn validate(&self) -> Result<(), String> {
        if let Some(provider) = self.workspace.provider.as_deref() {
            crate::automation_terms::refuse_automated(provider)?;
        }
        for role in self.roles.values() {
            if let Some(provider) = role.provider.as_deref() {
                crate::automation_terms::refuse_automated(provider)?;
            }
        }
        if self
            .providers
            .keys()
            .any(|p| !matches!(p.as_str(), "codex" | "claude" | "antigravity"))
        {
            return Err("unknown provider".into());
        }
        for name in self.roles.keys() {
            // A role whose restricted selection was dropped stays listed; it is refused with a
            // clear error only when it is resolved for work (OV170-045).
            if let Err(error) = self.resolve(name) {
                if !self.restricted_selections.contains_key(name) {
                    return Err(error);
                }
            }
        }
        for provider in self.providers.values() {
            if provider.roles.values().any(|role| role.provider.is_some()) {
                return Err("provider role default cannot select another provider".into());
            }
        }
        if let Some(name) = self
            .model_policy
            .keys()
            .find(|p| !matches!(p.as_str(), "codex" | "claude" | "antigravity"))
        {
            return Err(format!("unknown provider in [model_policy.{name}]"));
        }
        if self.model_policy.values().any(|p| {
            [p.default_tier, p.max_tier]
                .iter()
                .flatten()
                .any(|t| !(1..=9).contains(t))
        }) {
            return Err("[model_policy] tiers must be 1 to 9".into());
        }
        if self.sub_functions.keys().any(|name| {
            !crate::sub_functions::SUB_FUNCTIONS
                .iter()
                .any(|sub_function| sub_function.name == name)
        }) {
            return Err("[sub_functions] keys must use canonical sub-function names".into());
        }
        if self.sub_functions.values().any(|role| {
            !self.roles.contains_key(role) && !self.roles.contains_key(canonical_role_name(role))
        }) {
            return Err("unknown sub-function role".into());
        }
        Ok(())
    }

    /// Resolve a role or configured sub-function without selecting a replacement model.
    /// # Errors
    /// Rejects missing roles or incomplete configuration.
    pub fn resolve(&self, name: &str) -> Result<(&str, Role), String> {
        self.resolve_named(name)
            .map(|(_, provider, role)| (provider, role))
    }

    /// Resolve a sub-function or role once, including the canonical role ID.
    /// # Errors
    /// Rejects missing roles or incomplete configuration.
    pub fn resolve_named(&self, name: &str) -> Result<(&str, &str, Role), String> {
        let name = self.role_name(name);
        let (name, _) = self
            .roles
            .get_key_value(name)
            .or_else(|| self.roles.get_key_value(canonical_role_name(name)))
            .ok_or_else(|| format!("unknown role: {name}"))?;
        let (provider, role) = self.resolve_role(name)?;
        Ok((name, provider, role))
    }

    /// Resolve a role or sub-function with an explicitly selected provider.
    /// # Errors
    /// Rejects missing roles, providers or provider-specific model settings.
    pub fn resolve_named_for<'a>(
        &'a self,
        name: &str,
        provider: &'a str,
    ) -> Result<(&'a str, &'a str, Role), String> {
        let name = self.role_name(name);
        let (name, _) = self
            .roles
            .get_key_value(name)
            .or_else(|| self.roles.get_key_value(canonical_role_name(name)))
            .ok_or_else(|| format!("unknown role: {name}"))?;
        let (provider, role) = self.resolve_role_for(name, provider)?;
        Ok((name, provider, role))
    }

    fn role_name<'a>(&'a self, name: &'a str) -> &'a str {
        let name = crate::sub_functions::find(name).map_or(name, |sub_function| sub_function.name);
        self.sub_functions.get(name).map_or(name, String::as_str)
    }

    fn resolve_role(&self, name: &str) -> Result<(&str, Role), String> {
        let role = self
            .roles
            .get(name)
            .ok_or_else(|| format!("unknown role: {name}"))?;
        let provider = role
            .provider
            .as_deref()
            .or(self.workspace.provider.as_deref())
            .ok_or("missing provider")?;
        self.resolve_role_for(name, provider)
    }

    fn resolve_role_for<'a>(
        &'a self,
        name: &str,
        provider: &'a str,
    ) -> Result<(&'a str, Role), String> {
        crate::automation_terms::refuse_automated(provider)?;
        let role = self
            .roles
            .get(name)
            .ok_or_else(|| format!("unknown role: {name}"))?;
        let provider_entry = self.providers.get(provider).ok_or("unknown provider")?;
        let defaults = provider_entry
            .roles
            .get(name)
            .or_else(|| provider_entry.roles.get(canonical_role_name(name)));
        let use_role_defaults = role
            .provider
            .as_deref()
            .is_none_or(|selected| selected == provider);
        let resolved = Role {
            provider: Some(provider.into()),
            model: role
                .model
                .clone()
                .filter(|_| use_role_defaults)
                .or_else(|| defaults.and_then(|d| d.model.clone())),
            effort: role
                .effort
                .clone()
                .filter(|_| use_role_defaults)
                .or_else(|| defaults.and_then(|d| d.effort.clone())),
        };
        if resolved.model.as_deref().is_none_or(str::is_empty)
            || resolved.effort.as_deref().is_none_or(str::is_empty)
        {
            if let Some(selected) = self.restricted_selections.get(name) {
                return Err(format!(
                    "role {name} selected {selected}, which is not used for automated work, and {provider} has no default model for it; set provider, model and effort under [roles.{name}] in roster.toml"
                ));
            }
            return Err("role requires exact model and effort for its provider".into());
        }
        Ok((provider, resolved))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overnight_policy_merges_and_only_deny_refuses() {
        let user = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        for root in [user.path(), project.path()] {
            fs::create_dir(root.join(".hive")).unwrap();
        }
        assert!(Roster::load(user.path(), project.path())
            .unwrap()
            .overnight_allowed("codex"));
        fs::write(
            user.path().join(".hive/roster.toml"),
            "[providers.codex]\novernight = \"deny\"\n[providers.claude]\novernight = \"allow\"\n",
        )
        .unwrap();
        let roster = Roster::load(user.path(), project.path()).unwrap();
        assert!(!roster.overnight_allowed("codex"));
        assert!(roster.overnight_allowed("claude"));
        // The project layer overrides the user layer; an unknown value is refused.
        fs::write(
            project.path().join(".hive/roster.toml"),
            "[providers.codex]\novernight = \"allow\"\n",
        )
        .unwrap();
        assert!(Roster::load(user.path(), project.path())
            .unwrap()
            .overnight_allowed("codex"));
        fs::write(
            project.path().join(".hive/roster.toml"),
            "[providers.codex]\novernight = \"maybe\"\n",
        )
        .unwrap();
        assert!(Roster::load(user.path(), project.path()).is_err());
        // OV170-008: the new key is read, and it wins over the old key in the same table.
        fs::write(
            project.path().join(".hive/roster.toml"),
            "[providers.codex]\nautonomous_loop = \"deny\"\novernight = \"allow\"\n",
        )
        .unwrap();
        assert!(!Roster::load(user.path(), project.path())
            .unwrap()
            .overnight_allowed("codex"));
        fs::write(
            project.path().join(".hive/roster.toml"),
            "[providers.claude]\nautonomous_loop = \"deny\"\n",
        )
        .unwrap();
        assert!(!Roster::load(user.path(), project.path())
            .unwrap()
            .overnight_allowed("claude"));
    }
    #[test]
    fn roster_merge_reload_and_defaults() {
        let user = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        for root in [user.path(), project.path()] {
            fs::create_dir(root.join(".hive")).unwrap();
        }
        fs::write(
            user.path().join(".hive/roster.toml"),
            "[roles.hive-routine-implementer]\nmodel='exact-user'\neffort='low'\n",
        )
        .unwrap();
        fs::write(
            project.path().join(".hive/roster.toml"),
            "[roles.hive-routine-implementer]\neffort='high'\n",
        )
        .unwrap();
        let roster = Roster::load(user.path(), project.path()).unwrap();
        let (_, role) = roster.resolve("hive-routine-implementer").unwrap();
        assert_eq!(role.model.as_deref(), Some("exact-user"));
        assert_eq!(role.effort.as_deref(), Some("high"));
        assert_eq!(roster.roles.len(), 4);
        assert!(roster.roles.contains_key("orchestrator"));
        assert!(roster.roles.contains_key("worker"));
        assert!(roster.roles.contains_key("advisor"));
        fs::write(
            project.path().join(".hive/roster.toml"),
            "[roles.hive-routine-implementer]\neffort='low'\n",
        )
        .unwrap();
        assert_eq!(
            Roster::load(user.path(), project.path())
                .unwrap()
                .resolve("hive-routine-implementer")
                .unwrap()
                .1
                .effort
                .as_deref(),
            Some("low")
        );
    }
    /// Host spawn ID that `harness/roles/model-tiers.toml` gives a role: the tier model of
    /// `[roles]`, through the host's `id_template` when it has one. Read at test time only; the
    /// table is never embedded in the executable.
    fn table_role_model(provider: &str, role: &str) -> (String, String) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../harness/roles/model-tiers.toml");
        let table: toml::Value = toml::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        let spec = &table["roles"][role];
        let tier = spec["tier"].as_integer().unwrap();
        let effort = spec["effort"].as_str().unwrap().to_owned();
        let host = &table["hosts"][provider];
        let model = host["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["tier"].as_integer() == Some(tier))
            .unwrap()["model"]
            .as_str()
            .unwrap()
            .to_owned();
        let id = host
            .get("id_template")
            .and_then(toml::Value::as_str)
            .map_or(model.clone(), |template| {
                template
                    .replace("{model}", &model)
                    .replace("{effort}", &effort)
            });
        (id, effort)
    }
    #[test]
    fn roster_defaults_match_model_table_roles() {
        let roster = Roster::defaults().unwrap();
        for provider in ["codex", "claude", "antigravity"] {
            for role in ["orchestrator", "worker", "advisor"] {
                let (model, effort) = table_role_model(provider, role);
                let entry = &roster.providers[provider].roles[role];
                assert_eq!(
                    entry.model.as_deref(),
                    Some(model.as_str()),
                    "{provider}.{role}"
                );
                assert_eq!(
                    entry.effort.as_deref(),
                    Some(effort.as_str()),
                    "{provider}.{role}"
                );
            }
        }
    }
    #[test]
    fn roster_provider_defaults_do_not_cross_providers() {
        let mut roster = Roster::defaults().unwrap();
        roster.workspace.provider = Some("claude".into());
        assert_eq!(
            roster
                .resolve("hive-routine-implementer")
                .unwrap()
                .1
                .model
                .as_deref(),
            Some(table_role_model("claude", "worker").0.as_str())
        );
        assert_eq!(
            roster.resolve("advisor").unwrap().1.model.as_deref(),
            Some(table_role_model("claude", "advisor").0.as_str())
        );
        roster.workspace.provider = Some("gemini".into());
        assert_eq!(
            roster.resolve("hive-routine-implementer").unwrap_err(),
            crate::automation_terms::ANTIGRAVITY_AUTOMATION_REFUSAL
        );
        assert_eq!(
            roster
                .resolve_named_for("hive-routine-implementer", "antigravity")
                .unwrap_err(),
            crate::automation_terms::ANTIGRAVITY_AUTOMATION_REFUSAL
        );
        // Embedded Antigravity/Gemini reference table is present for interactive hosts while automated routing stays refused.
        for role in ["orchestrator", "worker", "advisor"] {
            assert_eq!(
                roster.providers["antigravity"].roles[role].model.as_deref(),
                Some(table_role_model("antigravity", role).0.as_str())
            );
        }
        roster.workspace.provider = Some("codex".into());
        let (minerva, _, _) = roster.resolve_named("Minerva").unwrap();
        assert_eq!(
            roster.resolve("Minerva").unwrap().1.model.as_deref(),
            Some(table_role_model("codex", minerva).0.as_str())
        );
        let (name, provider, role) = roster
            .resolve_named_for("hive-routine-implementer", "claude")
            .unwrap();
        assert_eq!(name, "worker");
        assert_eq!(provider, "claude");
        assert_eq!(
            role.model.as_deref(),
            Some(table_role_model("claude", "worker").0.as_str())
        );
    }
    #[test]
    fn roster_rejects_unknown_keys_and_references() {
        for text in [
            "other=true",
            "[workspace]\nother=true",
            "[roles.x]\nother=true",
            "[providers.codex]\nother=true",
        ] {
            assert!(toml::from_str::<Roster>(text).is_err());
        }
        let mut roster = Roster::defaults().unwrap();
        roster
            .sub_functions
            .insert("hades".into(), "missing".into());
        assert!(roster.validate().is_err());
    }

    #[test]
    fn roster_ignores_legacy_gemini_provider_and_refuses_gemini_routes() {
        let user = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        fs::create_dir(user.path().join(".hive")).unwrap();
        fs::create_dir(project.path().join(".hive")).unwrap();
        fs::write(
            user.path().join(".hive/roster.toml"),
            "[providers.gemini]\nminimum_version='0.35.3'\n\n[providers.gemini.roles.hive-routine-implementer]\nmodel='gemini-3-pro-preview'\neffort='high'\n",
        )
        .unwrap();
        let roster = Roster::load(user.path(), project.path()).unwrap();
        assert!(!roster.providers.contains_key("gemini"));
        assert_eq!(roster.notices.len(), 1);
        assert!(roster.notices[0].contains("[providers.gemini]"));
        assert!(roster.notices[0].contains(crate::automation_terms::ANTIGRAVITY_AUTOMATION_REFUSAL));
        roster.worker_profile("hive-routine-implementer").unwrap();
        for text in [
            "[workspace]\nprovider='gemini'\n",
            "[roles.hive-routine-implementer]\nprovider='gemini'\nmodel='gemini-3-pro-preview'\neffort='high'\n",
            "[roles.hive-routine-implementer]\nprovider='antigravity'\n",
        ] {
            // OV170-038: a 0.16.x roster still loads; the restricted selection falls back to
            // the default provider with a notice, and sending to it is refused.
            fs::write(project.path().join(".hive/roster.toml"), text).unwrap();
            let roster = Roster::load(user.path(), project.path()).unwrap();
            assert!(
                roster.notices.iter().any(|notice| notice.contains("not used for automated work")),
                "{text}: {:?}",
                roster.notices
            );
            let (provider, role) = roster.resolve("hive-routine-implementer").unwrap();
            assert_eq!(provider, "codex");
            assert_ne!(role.model.as_deref(), Some("gemini-3-pro-preview"));
            roster.worker_profile("hive-routine-implementer").unwrap();
            assert_eq!(
                roster
                    .resolve_named_for("hive-routine-implementer", "gemini")
                    .unwrap_err(),
                crate::automation_terms::ANTIGRAVITY_AUTOMATION_REFUSAL
            );
        }
    }

    /// OV170-045: a custom role that selected Gemini in a 0.16.x roster keeps the roster usable;
    /// only resolving that role is refused, with a clear way to fix it.
    #[test]
    fn custom_gemini_role_is_refused_only_when_resolved() {
        let user = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        fs::create_dir(project.path().join(".hive")).unwrap();
        fs::write(
            project.path().join(".hive/roster.toml"),
            "[roles.my-reviewer]\nprovider='gemini'\nmodel='gemini-3-pro-preview'\neffort='high'\n",
        )
        .unwrap();
        let roster = Roster::load(user.path(), project.path()).unwrap();
        assert!(roster.roles.contains_key("my-reviewer"));
        assert!(roster
            .notices
            .iter()
            .any(|notice| notice.contains("my-reviewer") && notice.contains("gemini")));
        roster.resolve("hive-routine-implementer").unwrap();
        roster.worker_profile("hive-routine-implementer").unwrap();
        let error = roster.resolve("my-reviewer").unwrap_err();
        assert!(error.contains("my-reviewer"), "{error}");
        assert!(error.contains("set provider, model and effort"), "{error}");
        assert!(roster.worker_profile("my-reviewer").is_err());
        // Choosing a provider and model makes the role usable again.
        fs::write(
            project.path().join(".hive/roster.toml"),
            "[roles.my-reviewer]\nprovider='claude'\nmodel='claude-exact'\neffort='high'\n",
        )
        .unwrap();
        let roster = Roster::load(user.path(), project.path()).unwrap();
        assert_eq!(roster.resolve("my-reviewer").unwrap().0, "claude");
        // An incomplete custom role that never selected Gemini still fails the load.
        fs::write(
            project.path().join(".hive/roster.toml"),
            "[roles.my-reviewer]\nprovider='codex'\n",
        )
        .unwrap();
        assert!(Roster::load(user.path(), project.path()).is_err());
    }

    /// OV170-045: a project roster that selects Gemini drops only its own selection, so the user
    /// roster's provider stays instead of falling back to the default.
    #[test]
    fn restricted_project_selection_keeps_the_user_provider() {
        let user = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        for root in [user.path(), project.path()] {
            fs::create_dir(root.join(".hive")).unwrap();
        }
        fs::write(
            user.path().join(".hive/roster.toml"),
            "[workspace]\nprovider='claude'\n\n[roles.hive-routine-implementer]\nprovider='claude'\n",
        )
        .unwrap();
        fs::write(
            project.path().join(".hive/roster.toml"),
            "[workspace]\nprovider='gemini'\n\n[roles.hive-routine-implementer]\nprovider='gemini'\nmodel='gemini-3-pro-preview'\n",
        )
        .unwrap();
        let roster = Roster::load(user.path(), project.path()).unwrap();
        assert_eq!(roster.workspace.provider.as_deref(), Some("claude"));
        assert!(roster
            .notices
            .iter()
            .any(|notice| notice.contains("using claude instead")));
        let (provider, role) = roster.resolve("hive-routine-implementer").unwrap();
        assert_eq!(provider, "claude");
        assert_ne!(role.model.as_deref(), Some("gemini-3-pro-preview"));
    }

    #[test]
    fn roster_rejects_noncanonical_sub_function_keys_after_merge() {
        let user = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        fs::create_dir(project.path().join(".hive")).unwrap();
        for name in ["invented", "Minerva", "아테나", "Athena"] {
            fs::write(
                project.path().join(".hive/roster.toml"),
                format!("[sub_functions]\n'{name}'='hive-independent-judge'\n"),
            )
            .unwrap();
            let error = Roster::load(user.path(), project.path()).unwrap_err();
            assert_eq!(
                error,
                "[sub_functions] keys must use canonical sub-function names"
            );
        }
        fs::write(
            project.path().join(".hive/roster.toml"),
            "[sub_functions]\nathena='hive-independent-judge'\n",
        )
        .unwrap();
        let roster = Roster::load(user.path(), project.path()).unwrap();
        let (name, provider, role) = roster.resolve_named("Minerva").unwrap();
        assert_eq!(name, "advisor");
        let profile = Roster::worker_profile_resolved(name, provider, &role).unwrap();
        assert!(profile
            .argv
            .windows(2)
            .any(|p| p == ["--sandbox", "read-only"]));
    }

    #[test]
    fn a_gpt_6_2_model_never_gets_a_worker_profile() {
        for model in ["gpt-6.2-sol", "gpt-6.2-astra", "GPT-6.2 Sol"] {
            let role = Role {
                provider: Some("codex".into()),
                model: Some(model.into()),
                effort: Some("medium".into()),
            };
            let error = Roster::worker_profile_resolved("worker", "codex", &role).unwrap_err();
            assert!(error.contains("GPT-6.2 family"), "{error}");
            assert!(error.contains("faulty"), "{error}");
        }
        let role = Role {
            provider: Some("codex".into()),
            model: Some("gpt-6.1-sol".into()),
            effort: Some("medium".into()),
        };
        assert!(Roster::worker_profile_resolved("worker", "codex", &role).is_ok());
        // The built-in defaults never name the prohibited family.
        let defaults = Roster::defaults().unwrap();
        for provider in defaults.providers.values() {
            for role in provider.roles.values() {
                let model = role.model.as_deref().unwrap_or_default();
                assert!(
                    !crate::model_table::select::is_prohibited_model(model),
                    "{model}"
                );
            }
        }
    }

    #[test]
    fn roster_reads_the_old_gods_table_as_sub_functions_with_a_notice() {
        let user = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        fs::create_dir(user.path().join(".hive")).unwrap();
        fs::create_dir(project.path().join(".hive")).unwrap();
        // A 0.17.0-test.8 user roster and a project roster committed by a 0.16.1 teammate.
        fs::write(
            user.path().join(".hive/roster.toml"),
            "[gods]\nhades = 'hive-independent-judge'\n",
        )
        .unwrap();
        fs::write(
            project.path().join(".hive/roster.toml"),
            "# team choice\n[gods]\nathena = \"hive-independent-judge\"\n",
        )
        .unwrap();
        let roster = Roster::load(user.path(), project.path()).unwrap();
        assert_eq!(roster.sub_functions["hades"], "hive-independent-judge");
        assert_eq!(roster.sub_functions["athena"], "hive-independent-judge");
        assert_eq!(
            roster
                .notices
                .iter()
                .filter(|n| *n == LEGACY_TABLE_NOTICE)
                .count(),
            1
        );
        let shown = serde_json::to_value(&roster).unwrap();
        assert!(shown.get("gods").is_none());
        assert_eq!(shown["sub_functions"]["athena"], "hive-independent-judge");
        fs::write(
            project.path().join(".hive/roster.toml"),
            "[gods]\nathena='hive-independent-judge'\n[sub_functions]\nhades='hive-independent-judge'\n",
        )
        .unwrap();
        assert!(Roster::load(user.path(), project.path()).is_err());
    }

    #[test]
    fn roster_rename_keeps_every_other_byte_and_refuses_unsafe_forms() {
        let text = "# roles\n[workspace]\nprovider = \"codex\"\n\n[ gods ] # chosen by the team\nathena = 'hive-independent-judge'\r\n";
        assert_eq!(
            rename_legacy_table(text).unwrap().unwrap(),
            "# roles\n[workspace]\nprovider = \"codex\"\n\n[ sub_functions ] # chosen by the team\nathena = 'hive-independent-judge'\r\n"
        );
        assert_eq!(
            rename_legacy_table("gods.hades = 'hive-independent-judge'\n")
                .unwrap()
                .unwrap(),
            "sub_functions.hades = 'hive-independent-judge'\n"
        );
        assert_eq!(
            rename_legacy_table("gods = { hades = 'x' }\n")
                .unwrap()
                .unwrap(),
            "sub_functions = { hades = 'x' }\n"
        );
        assert_eq!(
            rename_legacy_table("[sub_functions]\nhades='x'\n").unwrap(),
            None
        );
        assert_eq!(rename_legacy_table("").unwrap(), None);
        assert!(rename_legacy_table("[gods]\nhades='x'\n[sub_functions]\nathena='y'\n").is_err());
        assert!(rename_legacy_table("[gods\n").is_err());
        // A `gods` key inside another table is not the old table; the proof step refuses it.
        assert!(rename_legacy_table("[gods]\nhades='x'\n[workspace]\ngods = 'y'\n").is_err());
        assert!(has_legacy_table("[gods]\n") && !has_legacy_table("[sub_functions]\n"));
    }

    /// OV170-112: the old provider key `overnight` becomes `autonomous_loop` only inside
    /// `[providers.<name>]`, every other byte stays, and unsafe forms are refused.
    #[test]
    fn the_old_loop_key_is_renamed_only_in_provider_tables() {
        let old = "# team\n[providers.codex]\novernight = \"deny\" # no loops\n\n[providers.claude]\n  'overnight'='allow'\n";
        assert!(has_legacy_loop_key(old));
        assert_eq!(legacy_names(old), vec![("overnight", "autonomous_loop")]);
        assert_eq!(
            rename_legacy_table(old).unwrap().unwrap(),
            "# team\n[providers.codex]\nautonomous_loop = \"deny\" # no loops\n\n[providers.claude]\n  autonomous_loop='allow'\n"
        );
        assert_eq!(
            rename_legacy_table("[providers.codex]\nautonomous_loop = \"deny\"\n").unwrap(),
            None
        );
        assert!(!has_legacy_loop_key("[workspace]\nprovider = 'codex'\n"));
        // Both keys in one table: left as it is (the reader prefers the new key), and it does
        // not block the [gods] rename or another provider's key.
        let both_keys = "[providers.codex]\novernight = \"allow\"\nautonomous_loop = \"deny\"\n";
        assert_eq!(rename_legacy_table(both_keys).unwrap(), None);
        assert_eq!(legacy_names(both_keys), Vec::new());
        assert!(has_legacy_loop_key(both_keys));
        let mixed =
            format!("[gods]\nhades = 'x'\n{both_keys}[providers.claude]\novernight = 'deny'\n");
        assert_eq!(
            rename_legacy_table(&mixed).unwrap().unwrap(),
            format!("[sub_functions]\nhades = 'x'\n{both_keys}[providers.claude]\nautonomous_loop = 'deny'\n")
        );
        // An inline table cannot be rewritten line by line: refused, still readable.
        let inline = "[providers]\ncodex = { overnight = \"deny\" }\n";
        assert!(has_legacy_loop_key(inline));
        assert!(rename_legacy_table(inline).is_err());
        // Table and key together.
        let both = "[gods]\nhades = 'x'\n[providers.codex]\novernight = 'deny'\n";
        assert_eq!(
            legacy_names(both),
            vec![
                ("[gods]", "[sub_functions]"),
                ("overnight", "autonomous_loop")
            ]
        );
        assert_eq!(
            rename_legacy_table(both).unwrap().unwrap(),
            "[sub_functions]\nhades = 'x'\n[providers.codex]\nautonomous_loop = 'deny'\n"
        );
    }

    #[test]
    fn a_roster_with_the_old_loop_key_loads_with_a_notice() {
        let user = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        fs::create_dir_all(project.path().join(".hive")).unwrap();
        fs::write(
            project.path().join(".hive/roster.toml"),
            "[providers.codex]\novernight = \"deny\"\n",
        )
        .unwrap();
        let roster = Roster::load(user.path(), project.path()).unwrap();
        assert!(!roster.overnight_allowed("codex"));
        assert!(roster.notices.contains(&LEGACY_LOOP_KEY_NOTICE.to_owned()));
    }
}

/// Host-supplied official output, not an execution or activation authority.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityReport {
    pub provider: String,
    pub version: String,
    pub version_output: String,
    pub help_output: String,
    pub login_status_output: String,
    pub models: BTreeMap<String, Vec<String>>,
    pub project_hook_events: Vec<String>,
}

impl CapabilityReport {
    /// Parse host observations with the same schema contract at every entry point.
    /// # Errors
    /// Rejects malformed JSON and reports outside the capability schema.
    pub fn from_json_bytes(bytes: &[u8]) -> Result<Self, String> {
        let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if let Some(provider) = value.get("provider").and_then(serde_json::Value::as_str) {
            crate::automation_terms::refuse_automated(provider)?;
        }
        crate::validate_json_schema(
            include_str!("../../../schemas/roster-capability-report.schema.json"),
            &value,
            "roster capability report",
        )?;
        serde_json::from_value(value).map_err(|e| e.to_string())
    }
}

impl Roster {
    /// Check exact role support from explicit host observations. Never launches a process.
    /// # Errors
    /// Rejects unknown versions, models, efforts, login states or missing official hooks.
    pub fn check(&self, name: &str, report: &CapabilityReport) -> Result<(), String> {
        let (provider, role) = self.resolve(name)?;
        self.check_resolved(provider, &role, report)
    }

    /// Check host observations against an already resolved role.
    /// # Errors
    /// Rejects unsupported versions, models, efforts, login states or official hooks.
    pub fn check_resolved(
        &self,
        provider: &str,
        role: &Role,
        report: &CapabilityReport,
    ) -> Result<(), String> {
        crate::automation_terms::refuse_automated(provider)?;
        crate::automation_terms::refuse_automated(&report.provider)?;
        if report.provider != provider
            || !report
                .version_output
                .split_whitespace()
                .any(|v| v == report.version)
        {
            return Err("provider/version output mismatch".into());
        }
        let version = version_tuple(&report.version).ok_or("unknown installed version")?;
        let minimum = self
            .providers
            .get(provider)
            .ok_or("unknown provider")?
            .minimum_version
            .as_deref()
            .ok_or("missing minimum version in provider configuration")?;
        if version < version_tuple(minimum).ok_or("invalid minimum version")? {
            return Err("unsupported installed version".into());
        }
        let model = role.model.as_ref().ok_or("missing model")?;
        let effort = role.effort.as_ref().ok_or("missing effort")?;
        if !report
            .models
            .get(model)
            .is_some_and(|efforts| efforts.contains(effort))
        {
            return Err("unsupported exact model/effort; no fallback".into());
        }
        if provider == "claude" {
            let status: serde_json::Value = serde_json::from_str(&report.login_status_output)
                .map_err(|_| "invalid official Claude auth status JSON")?;
            if status["loggedIn"] != true
                || status["authMethod"] != "claude.ai"
                || !status["subscriptionType"].is_string()
            {
                return Err("Claude subscription login unverified".into());
            }
        }
        let (login, flags, events): (&str, &[&str], &[&str]) = match provider {
            "codex" => (
                "Logged in using ChatGPT",
                &[
                    "--model",
                    "--output-last-message",
                    "--sandbox",
                    "--skip-git-repo-check",
                    "--ephemeral",
                    "--cd",
                ],
                &["UserPromptSubmit", "Stop"],
            ),
            "claude" => (
                "\"subscriptionType\"",
                &["--model"],
                &["UserPromptSubmit", "Stop"],
            ),
            _ => return Err("unknown provider".into()),
        };
        if !report.login_status_output.contains(login)
            || report.login_status_output.contains("Not logged in")
        {
            return Err("subscription login unverified from official status output".into());
        }
        if flags.iter().any(|flag| !report.help_output.contains(flag))
            || events
                .iter()
                .any(|event| !report.project_hook_events.iter().any(|e| e == event))
        {
            return Err("official command or project hook support unverified".into());
        }
        Ok(())
    }
}

fn version_tuple(text: &str) -> Option<(u32, u32, u32)> {
    let parts = text
        .split('.')
        .map(str::parse)
        .collect::<Result<Vec<u32>, _>>()
        .ok()?;
    match parts.as_slice() {
        [major, minor, patch] => Some((*major, *minor, *patch)),
        _ => None,
    }
}

#[cfg(test)]
mod capability_tests {
    use super::*;
    #[test]
    fn roster_official_output_checks_fail_closed() {
        let roster = Roster::defaults().unwrap();
        let (_, role) = roster.resolve("hive-routine-implementer").unwrap();
        let report = CapabilityReport {
            provider: "codex".into(),
            version: "0.167.2".into(),
            version_output: "codex-cli 0.167.2".into(),
            help_output: "--model -o, --output-last-message --sandbox --skip-git-repo-check --ephemeral -C, --cd".into(),
            login_status_output: "Logged in using ChatGPT".into(),
            models: BTreeMap::from([(
                role.model.clone().unwrap(),
                vec![role.effort.clone().unwrap()],
            )]),
            project_hook_events: vec!["Stop".into(), "UserPromptSubmit".into()],
        };
        roster.check("hive-routine-implementer", &report).unwrap();
        let mut bad = report.clone();
        bad.models.clear();
        assert!(roster.check("hive-routine-implementer", &bad).is_err());
        let mut bad = report.clone();
        bad.models.values_mut().next().unwrap().clear();
        assert!(roster.check("hive-routine-implementer", &bad).is_err());
        let mut bad = report.clone();
        bad.project_hook_events.clear();
        assert!(roster.check("hive-routine-implementer", &bad).is_err());
        let mut bad = report.clone();
        bad.login_status_output = "Not logged in".into();
        assert!(roster.check("hive-routine-implementer", &bad).is_err());
        let mut bad = report.clone();
        bad.version = "0.100.0".into();
        assert!(roster.check("hive-routine-implementer", &bad).is_err());
        let mut gemini = report;
        gemini.provider = "gemini".into();
        assert_eq!(
            CapabilityReport::from_json_bytes(&serde_json::to_vec(&gemini).unwrap()).unwrap_err(),
            crate::automation_terms::ANTIGRAVITY_AUTOMATION_REFUSAL
        );
        assert_eq!(
            roster.check_resolved("gemini", &role, &gemini).unwrap_err(),
            crate::automation_terms::ANTIGRAVITY_AUTOMATION_REFUSAL
        );
    }
}

/// Declarative host instructions. Hive never executes these arguments.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkerProfile {
    pub provider: String,
    pub model: String,
    pub effort: String,
    pub argv: Vec<String>,
    pub input_mode: String,
    pub result_format: String,
    pub supported: bool,
    pub round_trip_verified: bool,
    pub guidance: String,
}

impl Roster {
    /// Prepare a profile without a model call or implicit fallback.
    /// # Errors
    /// Rejects unknown roles, floating models and unsupported effort values.
    pub fn worker_profile(&self, name: &str) -> Result<WorkerProfile, String> {
        let (role_name, provider, role) = self.resolve_named(name)?;
        Self::worker_profile_resolved(role_name, provider, &role)
    }

    /// Convert an already resolved role without resolving a sub-function mapping again.
    /// # Errors
    /// Rejects missing or floating models and unsupported providers or efforts.
    pub fn worker_profile_resolved(
        role_name: &str,
        provider: &str,
        role: &Role,
    ) -> Result<WorkerProfile, String> {
        crate::automation_terms::refuse_automated(provider)?;
        let model = role.model.clone().ok_or("missing model")?;
        let effort = role.effort.clone().ok_or("missing effort")?;
        if model.is_empty()
            || matches!(model.as_str(), "auto" | "default" | "latest")
            || model.chars().any(char::is_control)
        {
            return Err("exact model required".into());
        }
        if crate::model_table::select::is_prohibited_model(&model) {
            return Err(crate::model_table::select::prohibited_model_message(&model));
        }
        let mut profile = WorkerProfile {
            provider: provider.into(),
            model: model.clone(),
            effort: effort.clone(),
            argv: Vec::new(),
            input_mode: "interactive-role-guidance".into(),
            result_format: "host-receipt".into(),
            supported: true,
            round_trip_verified: false,
            guidance: String::new(),
        };
        match provider {
            "codex" => {
                if !matches!(effort.as_str(), "low" | "medium" | "high" | "xhigh" | "max") {
                    return Err("unsupported Codex effort".into());
                }
                profile.argv = [
                    "codex".into(),
                    "exec".into(),
                    "--model".into(),
                    model,
                    "-c".into(),
                    format!("model_reasoning_effort=\"{effort}\""),
                    "-c".into(),
                    "forced_login_method=\"chatgpt\"".into(),
                    "--sandbox".into(),
                    if matches!(canonical_role_name(role_name), "advisor") {
                        "read-only".into()
                    } else {
                        "workspace-write".into()
                    },
                    "-o".into(),
                    "{result_path}".into(),
                    "--skip-git-repo-check".into(),
                    "--ephemeral".into(),
                    "-C".into(),
                    "{target}".into(),
                    "-".into(),
                ]
                .into();
                profile.input_mode = "stdin-task".into();
                profile.result_format = "text".into();
                profile.guidance="Codex CLI 0.167.2: host binds {target} to the authenticated project and {result_path} to its bound result file, supplies the task on stdin, reads the final text from -o, and issues a bound HostReceipt. Check exact model/effort and ChatGPT login first. Service tier stays in the user's Codex configuration. This profile has no qualified runtime round trip.".into();
            }
            "claude" => {
                if !matches!(effort.as_str(), "low" | "medium" | "high" | "max") {
                    return Err("unsupported Claude effort".into());
                }
                profile.guidance=format!("Use the subscribed interactive Claude host. Select model {model} and effort {effort} in that host. Follow its official hooks and issue bound receipts; no non-interactive Claude invocation.");
            }
            _ => return Err("unknown provider".into()),
        }
        Ok(profile)
    }
}

#[cfg(test)]
mod worker_tests {
    use super::*;
    #[test]
    fn codex_profile_binds_paths_and_role_sandbox_without_tier_override() {
        let mut roster = Roster::defaults().unwrap();
        for (name, sandbox) in [
            ("hive-routine-implementer", "workspace-write"),
            ("hive-complex-implementer", "workspace-write"),
            ("hive-design-specialist", "workspace-write"),
            ("hive-article-writer", "workspace-write"),
            ("hive-independent-judge", "read-only"),
            ("hive-research-specialist", "read-only"),
        ] {
            let profile = roster.worker_profile(name).unwrap();
            assert!(profile.argv.windows(2).any(|p| p == ["--sandbox", sandbox]));
            assert!(profile
                .argv
                .windows(2)
                .any(|p| p == ["-o", "{result_path}"]));
            assert!(profile.argv.windows(2).any(|p| p == ["-C", "{target}"]));
            assert!(profile.argv.iter().any(|a| a == "--skip-git-repo-check"));
            assert!(profile.argv.iter().any(|a| a == "--ephemeral"));
            assert!(!profile.argv.iter().any(|a| a.contains("service_tier")));
            assert!(!profile.argv.iter().any(|a| a == "--json"));
            assert_eq!(profile.argv.last().map(String::as_str), Some("-"));
        }
        roster
            .sub_functions
            .insert("athena".into(), "hive-independent-judge".into());
        assert!(roster
            .worker_profile("Minerva")
            .unwrap()
            .argv
            .windows(2)
            .any(|p| p == ["--sandbox", "read-only"]));
    }

    #[test]
    fn roster_four_role_profiles_and_provider_boundaries() {
        let mut roster = Roster::defaults().unwrap();
        for name in [
            "hive-routine-implementer",
            "hive-complex-implementer",
            "hive-design-specialist",
            "hive-independent-judge",
        ] {
            let p = roster.worker_profile(name).unwrap();
            let (_, role) = roster.resolve(name).unwrap();
            assert_eq!(
                p.argv[0..4],
                ["codex", "exec", "--model", role.model.as_deref().unwrap()]
            );
            assert_eq!(
                p.argv[5],
                format!(
                    "model_reasoning_effort=\"{}\"",
                    role.effort.as_deref().unwrap()
                )
            );
            assert_eq!(p.result_format, "text");
            assert!(!p.round_trip_verified);
            assert!(p.supported);
            assert_eq!(
                serde_json::from_str::<WorkerProfile>(&serde_json::to_string(&p).unwrap()).unwrap(),
                p
            );
        }
        let role = roster.roles.get_mut("worker").unwrap();
        role.provider = Some("claude".into());
        let p = roster.worker_profile("worker").unwrap();
        assert_eq!(p.argv, Vec::<String>::new());
        assert_eq!(p.input_mode, "interactive-role-guidance");
        roster.roles.get_mut("worker").unwrap().provider = Some("gemini".into());
        roster.roles.get_mut("worker").unwrap().model = Some("gemini-3-pro-preview".into());
        roster.roles.get_mut("worker").unwrap().effort = Some("high".into());
        assert_eq!(
            roster.worker_profile("worker").unwrap_err(),
            crate::automation_terms::ANTIGRAVITY_AUTOMATION_REFUSAL
        );
        roster.roles.get_mut("worker").unwrap().provider = None;
        roster.roles.get_mut("worker").unwrap().model = Some("auto".into());
        assert!(roster.worker_profile("worker").is_err());
    }
}
