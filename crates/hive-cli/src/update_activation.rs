mod completion;
mod direct_replacement;
mod launcher;
mod output;
#[cfg(debug_assertions)]
pub(crate) mod qualification;
mod removal;
mod rescue;
mod retired_images;
mod turn;
pub(crate) use direct_replacement::defer_after_handoff as defer_replacement_cleanup;
pub(crate) use direct_replacement::run_scope as run_replacement_scope;
pub(crate) use direct_replacement::run_worker as run_replacement_cleanup;
pub(crate) use direct_replacement::settle_at as settle_replacement;
pub(crate) use removal::remove_owned_core;
pub(crate) use retired_images::{
    sweep_at as sweep_retired_images, Item as RetiredItem, State as RetiredImage,
    UNFINISHED as REPLACEMENT_UNFINISHED,
};

use crate::usage::{CommandRunner, SystemCommandRunner};
use hive_core::setup::{InteractionMode, InteractionRequest};
use hive_core::sha256_digest;
use hive_update::SemVersion;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_BINARY_BYTES: u64 = 128 * 1024 * 1024;
const MAX_INSTALLER_BYTES: usize = 1024 * 1024;
const INSTALL_TIMEOUT: Duration = Duration::from_mins(10);
const INSTALL_OUTPUT_LIMIT: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum PackageChannel {
    /// Bare `-test` is the default prerelease; a number is only for a
    /// follow-up immutable test publication.
    Test(Option<u64>),
    Stable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum UpdateChannel {
    Stable,
    Test,
}

struct UpdateArguments {
    channel: UpdateChannel,
    confirm: bool,
    handoff_executable: Option<PathBuf>,
    user_root: Option<PathBuf>,
    interaction: InteractionRequest,
}

#[derive(Clone, Copy)]
struct UpdateSelection {
    channel: UpdateChannel,
    confirmed: bool,
}

const UPDATE_USAGE: &str = "\
Update the installed Aigent Hive package and its authenticated user projections.

USAGE:
    hive update [--channel stable|test] [--user-root <absolute-dir>] [--confirm]
                [--interactive | --non-interactive] [--output json]

The default channel is stable. The test channel requires explicit --channel test.
--confirm accepts only the software update. It does not answer setup questions,
so in a terminal the update can still ask and wait.
--non-interactive and [--output json] never wait for input. An AI agent adds
--non-interactive --confirm after the user approves the update.
--interactive requires a terminal and conflicts with non-interactive or JSON output.
";

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct PackageVersion {
    product: SemVersion,
    channel: PackageChannel,
    exact: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum InstallOwner {
    Npm {
        package_version: PackageVersion,
    },
    Direct {
        package_version: PackageVersion,
        prefix: PathBuf,
    },
}

impl InstallOwner {
    fn package_version(&self) -> &PackageVersion {
        match self {
            Self::Npm { package_version }
            | Self::Direct {
                package_version, ..
            } => package_version,
        }
    }

    const fn label(&self) -> &'static str {
        match self {
            Self::Npm { .. } => "npm",
            Self::Direct { .. } => "direct",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Language {
    En,
    Ko,
}

#[derive(Debug, Eq, PartialEq)]
enum FlowOutcome {
    Declined,
    Installed,
    Reconciled,
}

struct UpdateFlowContext<'a> {
    executable: &'a Path,
    user_root: &'a Path,
    language: Language,
    /// Held while the program is replaced (OV170-363).
    turn: &'a turn::Turn,
}

trait ProjectionRefresher {
    fn requires_host_selection(&self) -> bool {
        true
    }
    /// OV170-103 A1: the newly installed program reads, repairs and refreshes the saved user
    /// state itself, so this (older) program never reads it after the install either.
    fn completes_in_new_program(&self) -> bool {
        false
    }
    /// The new program may ask a person; the next update does not wait for the answers.
    fn may_ask(&self) -> bool {
        false
    }
    fn summary(&self, language: Language, hosts: &[String]) -> (Language, Vec<String>) {
        (language, hosts.to_vec())
    }

    fn authenticated_hosts(&self, user_root: &Path) -> Result<Vec<String>, String>;

    fn refresh_and_validate(
        &self,
        executable: &Path,
        user_root: &Path,
        hosts: &[String],
    ) -> Result<(), String>;

    fn bootstrap_and_validate(
        &self,
        executable: &Path,
        user_root: &Path,
        hosts: &[String],
    ) -> Result<(), String>;
}

struct LiveProjectionRefresher {
    interactive: bool,
    report: std::cell::RefCell<Option<completion::Report>>,
}

impl LiveProjectionRefresher {
    fn new(interactive: bool) -> Self {
        Self {
            interactive,
            report: std::cell::RefCell::new(None),
        }
    }
    fn complete(&self, executable: &Path, root: &Path) -> Result<(), String> {
        let report = completion::run(executable, root, self.interactive)?;
        let success = report.succeeded();
        let message = format!("{} [{}]", report.message, report.code);
        *self.report.borrow_mut() = Some(report);
        if success {
            Ok(())
        } else {
            Err(message)
        }
    }
}

impl ProjectionRefresher for LiveProjectionRefresher {
    fn requires_host_selection(&self) -> bool {
        false
    }
    fn completes_in_new_program(&self) -> bool {
        true
    }
    fn may_ask(&self) -> bool {
        self.interactive
    }
    fn summary(&self, language: Language, hosts: &[String]) -> (Language, Vec<String>) {
        self.report.borrow().as_ref().map_or_else(
            || (language, hosts.to_vec()),
            |report| report.summary(language, hosts),
        )
    }
    fn authenticated_hosts(&self, user_root: &Path) -> Result<Vec<String>, String> {
        crate::user_install::authenticated_saved_projection_hosts(user_root)
    }
    fn refresh_and_validate(
        &self,
        executable: &Path,
        user_root: &Path,
        _hosts: &[String],
    ) -> Result<(), String> {
        self.complete(executable, user_root)
    }
    fn bootstrap_and_validate(
        &self,
        executable: &Path,
        user_root: &Path,
        _hosts: &[String],
    ) -> Result<(), String> {
        self.complete(executable, user_root)
    }
}

#[cfg(test)]
struct NoopProjectionRefresher;

#[cfg(test)]
impl ProjectionRefresher for NoopProjectionRefresher {
    fn authenticated_hosts(&self, _user_root: &Path) -> Result<Vec<String>, String> {
        Ok(vec!["codex".to_owned()])
    }

    fn refresh_and_validate(
        &self,
        _executable: &Path,
        _user_root: &Path,
        _hosts: &[String],
    ) -> Result<(), String> {
        Ok(())
    }

    fn bootstrap_and_validate(
        &self,
        _executable: &Path,
        _user_root: &Path,
        _hosts: &[String],
    ) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
#[derive(Deserialize)]
struct ChildActionResult {
    action: String,
    status: String,
    exit_code: u8,
}

#[cfg(test)]
fn projection_refresh_action(operation: &str, mode: &str) -> &'static str {
    match (operation, mode) {
        ("install", "--apply") => "InstallHiveUser",
        ("update", "--apply") => "UpdateHiveUser",
        (_, "--validate") => "ValidateHiveUser",
        _ => unreachable!("unsupported user projection operation or mode"),
    }
}

#[cfg(test)]
fn projection_refresh_reported_success(expected_action: &str, result: &ChildActionResult) -> bool {
    result.status == "success" && result.exit_code == 0 && result.action == expected_action
}

trait RegistrySource {
    fn fetch(&self) -> Result<Vec<u8>, String>;
}

#[derive(Default)]
struct LiveRegistry(std::cell::OnceCell<Result<Vec<u8>, String>>);

impl RegistrySource for LiveRegistry {
    fn fetch(&self) -> Result<Vec<u8>, String> {
        self.0
            .get_or_init(crate::update_discovery::fetch_registry_metadata)
            .clone()
    }
}

trait Installer {
    fn install(&self, owner: &InstallOwner, target: &PackageVersion) -> Result<(), String>;
}

struct LiveInstaller<'a> {
    defer_loaded_image: bool,
    turn: &'a turn::Turn,
}

impl Installer for LiveInstaller<'_> {
    fn install(&self, owner: &InstallOwner, target: &PackageVersion) -> Result<(), String> {
        match owner {
            InstallOwner::Npm { .. } => install_with_npm(target, &turn::InstallRunner(self.turn)),
            InstallOwner::Direct { prefix, .. } => install_direct(
                prefix,
                target,
                &turn::InstallRunner(self.turn),
                self.defer_loaded_image,
            ),
        }
    }
}

#[derive(Deserialize)]
struct RegistryMetadata {
    #[serde(rename = "dist-tags")]
    dist_tags: DistTags,
    versions: BTreeMap<String, RegistryPackage>,
}

#[derive(Deserialize)]
struct DistTags {
    latest: String,
    test: Option<String>,
}

#[derive(Deserialize)]
struct RegistryPackage {
    #[serde(rename = "aigentHive")]
    aigent_hive: ProductBinding,
}

#[derive(Deserialize)]
struct ProductBinding {
    #[serde(rename = "productVersion")]
    product_version: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DirectReceipt {
    schema_version: u32,
    owner: String,
    product: String,
    version: String,
    package_version: String,
    artifact_sha256: String,
}

#[derive(Deserialize)]
struct NpmManifest {
    name: String,
    version: String,
    #[serde(rename = "aigentHive")]
    aigent_hive: ProductBinding,
}

#[allow(clippy::too_many_lines)]
pub(crate) fn run(arguments: &[String]) -> ExitCode {
    if arguments == ["--help"] {
        out!("{UPDATE_USAGE}");
        return ExitCode::SUCCESS;
    }
    let json_output = arguments
        .windows(2)
        .any(|pair| pair == ["--output", "json"]);
    let arguments = match parse_arguments(arguments) {
        Ok(arguments) => arguments,
        Err(message) => {
            return output::error(json_output, message);
        }
    };
    let mode = arguments
        .interaction
        .resolve(io::stdin().is_terminal(), io::stderr().is_terminal())
        .expect("parsed interaction contract");
    if mode == InteractionMode::NeedsInput {
        return output::needs_input(json_output, "--interactive requires a usable terminal");
    }
    let interactive = mode == InteractionMode::Terminal;
    let user_root = match arguments
        .user_root
        .as_deref()
        .map_or_else(crate::user_install::resolve_user_root_path, |path| {
            Ok(path.to_path_buf())
        }) {
        Ok(root) => root,
        Err(message) => {
            return output::error(json_output, message);
        }
    };
    let current_executable = match env::current_exe() {
        Ok(path) => path,
        Err(error) => {
            return output::error(
                json_output,
                format!("cannot resolve the running Hive executable: {error}"),
            )
        }
    };
    // Upgrade contract U1: before the newest program is downloaded and handed off, local
    // state never stops the update. A record that cannot be finished or read is reported and
    // left for the program that runs after the handoff. scripts/check-update-first.py keeps
    // this part of `run` on an allow-list.
    let language = selected_language(&user_root);
    let running = launcher::settled(
        arguments
            .handoff_executable
            .as_deref()
            .unwrap_or(&current_executable),
    );
    let folder = if rescue::in_npx_cache(&running) {
        rescue::turn_folder()
    } else {
        launcher::turn_folder(&running)
    };
    let turn = turn::Turn::new(folder.as_deref(), language);
    // An update that runs now finishes its own replacement.
    if arguments.handoff_executable.is_none() && turn.try_take() {
        resume_direct_replacement(&rescue::replaced_program(&running));
        turn.release();
    }
    // An interrupted setup is finished after the handoff: the newest program's update
    // completion (`__complete-user-update`) routes Applying or RecoverableFailure progress to
    // recovery and asks for missing input there (U1). Software --confirm never supplies
    // answers to the setup engine.
    if !interactive && !arguments.confirm {
        return output::needs_input(json_output,
            "Software update approval is required. Run in a terminal, or after the user approves pass --non-interactive --confirm; no update was installed.");
    }
    // OV170-363: one update at a time per install. The next one waits here, before it looks at
    // the program, and then finds the work done.
    if let Err(error) = turn.take() {
        return output::error(json_output, error);
    }
    let running = launcher::settled(&running);
    let executable = running.as_path();
    let registry = LiveRegistry::default();
    let defer_loaded_image = cfg!(windows)
        && arguments.handoff_executable.is_none()
        && match direct_replacement_required(executable, arguments.channel, &registry) {
            Ok(required) => required,
            Err(error) => return output::error(json_output, error),
        };
    let installer = LiveInstaller {
        defer_loaded_image,
        turn: &turn,
    };
    if arguments.handoff_executable.is_some() {
        if let Err(error) = wait_for_windows_direct_unlock(executable) {
            return output::error(json_output, error);
        }
    }
    let mut output = crate::console::stderr();
    let refresher = LiveProjectionRefresher::new(interactive);
    let mut core_update = output::CoreUpdate::default();
    let outcome = if arguments.confirm {
        let mut input = io::Cursor::new(b"y\n".as_slice());
        update_flow_with_projection_channel(
            &UpdateFlowContext {
                executable,
                user_root: &user_root,
                language,
                turn: &turn,
            },
            &registry,
            &installer,
            &refresher,
            UpdateSelection {
                channel: arguments.channel,
                confirmed: true,
            },
            &mut input,
            &mut output,
            &mut core_update,
        )
    } else {
        let mut input = io::stdin().lock();
        update_flow_with_projection_channel(
            &UpdateFlowContext {
                executable,
                user_root: &user_root,
                language,
                turn: &turn,
            },
            &registry,
            &installer,
            &refresher,
            UpdateSelection {
                channel: arguments.channel,
                confirmed: false,
            },
            &mut input,
            &mut output,
            &mut core_update,
        )
    };
    let mut result = output::finished(
        outcome,
        refresher.report.borrow().as_ref(),
        language,
        &core_update,
    );
    if core_update.status == "verified" && turn.take().is_ok() {
        let replaced = rescue::replaced_program(executable);
        match direct_replacement::finish(&replaced, None, false) {
            Ok(Some(view)) => {
                let failure = if view["state"] == "after-process-exit" {
                    direct_replacement::spawn(&replaced, &view).err()
                } else {
                    None
                };
                output::cleanup(&mut result, language, view, failure);
            }
            Ok(None) => {}
            Err(error) => output::cleanup(
                &mut result,
                language,
                serde_json::json!({"state":"unverified","scope":"direct-install-prefix"}),
                Some(error),
            ),
        }
    }
    supply_resume(&mut result, &user_root, &core_update);
    output::emit(json_output, result)
}

/// U8 (OV170-090): the new program names its own next step. Where it gave none, this one never
/// answers with the bare `hive update` that just failed.
fn supply_resume(
    result: &mut crate::ActionResult,
    user_root: &Path,
    core_update: &output::CoreUpdate,
) {
    if result.exit_code != 0
        && matches!(core_update.status, "verified" | "unchanged")
        && result.next_action.is_none()
    {
        let korean = result
            .data
            .as_ref()
            .is_some_and(|data| data["interface_language"] == "ko");
        result.next_action = Some(crate::update_advice::after_handoff(
            user_root, result, korean,
        ));
        result.data.as_mut().expect("update result data")["resume_command"] =
            serde_json::json!(result.next_action);
    }
}

/// One line on stderr for state that the pre-handoff stage skipped (U1). JSON output on
/// stdout is unchanged.
fn pre_handoff_notice(what: &str, detail: &str) {
    errln!("hive update: {what}; the update continues: {detail}");
}

/// Finish an earlier Windows direct replacement: remove the retired image and its record. A
/// replacement that is still pending (the retired image is locked) or a record that cannot be
/// read never blocks the update (U1, OV170-085 B6): it is retried after this update. Nothing
/// else happens here (#407 defect 17): the approval gate and the registry check that follow
/// still decide whether anything changes, and a finished replacement continues as an ordinary
/// update (an unchanged program reconciles the user level there).
fn resume_direct_replacement(executable: &Path) {
    match direct_replacement::finish(executable, None, false) {
        Ok(Some(view)) if view["state"] != "complete" => pre_handoff_notice(
            "an earlier direct replacement is still pending",
            view["state"].as_str().unwrap_or("pending"),
        ),
        Ok(_) => {}
        Err(error) => pre_handoff_notice(
            "an earlier direct replacement could not be finished",
            &error,
        ),
    }
}

/// U7 contract check for the handoff result table (OV170-103).
#[cfg(test)]
pub(crate) fn accepted_by_older_parent(result: &crate::ActionResult) -> Result<(), String> {
    completion::accepted_by_older_parent(result)
}

pub(crate) fn result_guidance(result: &crate::ActionResult) -> Vec<String> {
    output::guidance(result)
}

pub(crate) fn uninstall_owner_preview(executable: &Path) -> Result<serde_json::Value, String> {
    let version = env!("CARGO_PKG_VERSION")
        .parse()
        .map_err(|_| "invalid compiled version")?;
    let owner = discover_owner(executable, version)?;
    let binary = fs::read(executable).map_err(|_| "cannot fingerprint the installed program")?;
    let receipt = match &owner {
        InstallOwner::Direct { prefix, .. } => Some(sha256_digest(
            &fs::read(prefix.join("share/aigent-hive/install-receipt.json"))
                .map_err(|_| "cannot fingerprint the direct receipt")?,
        )),
        InstallOwner::Npm { .. } => None,
    };
    Ok(
        serde_json::json!({"owner":owner.label(),"package_version":owner.package_version().exact,
        "executable":executable.canonicalize().map_err(|_|"cannot resolve installed program")?,
        "executable_digest":sha256_digest(&binary),"receipt_digest":receipt,
        "prefix":match &owner { InstallOwner::Direct {prefix,..}=>Some(prefix), InstallOwner::Npm {..}=>None }}),
    )
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
pub(crate) fn is_npm_installation(executable: &Path) -> bool {
    env!("CARGO_PKG_VERSION").parse().is_ok_and(|version| {
        matches!(
            discover_owner(executable, version),
            Ok(InstallOwner::Npm { .. })
        )
    })
}

/// Whether the parser of `hive update` accepts the arguments. Nothing runs.
#[cfg(test)]
pub(crate) fn check_arguments(arguments: &[String]) -> Result<(), String> {
    parse_arguments(arguments).map(drop)
}

fn parse_arguments(arguments: &[String]) -> Result<UpdateArguments, String> {
    let mut channel = UpdateChannel::Stable;
    let mut channel_seen = false;
    let mut confirm = false;
    let mut handoff_executable = None;
    let mut user_root = None;
    let mut interaction = InteractionRequest::default();
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--channel" if !channel_seen => {
                let value = arguments
                    .get(index + 1)
                    .ok_or_else(|| "missing value for --channel".to_owned())?;
                channel = match value.as_str() {
                    "stable" => UpdateChannel::Stable,
                    "test" => UpdateChannel::Test,
                    _ => return Err("--channel must be stable or test".to_owned()),
                };
                channel_seen = true;
                index += 2;
            }
            "--confirm" if !confirm => {
                confirm = true;
                index += 1;
            }
            "--interactive" if !interaction.interactive => {
                interaction.interactive = true;
                index += 1;
            }
            "--non-interactive" if !interaction.non_interactive => {
                interaction.non_interactive = true;
                index += 1;
            }
            "--output" if !interaction.json => {
                if arguments.get(index + 1).map(String::as_str) != Some("json") {
                    return Err("--output must be json".into());
                }
                interaction.json = true;
                index += 2;
            }
            "--direct-handoff" if handoff_executable.is_none() => {
                let value = arguments
                    .get(index + 1)
                    .ok_or_else(|| "missing value for --direct-handoff".to_owned())?;
                let path = PathBuf::from(value);
                if !path.is_absolute() {
                    return Err("--direct-handoff must be an absolute executable path".to_owned());
                }
                handoff_executable = Some(path);
                index += 2;
            }
            "--user-root" if user_root.is_none() => {
                let value = arguments
                    .get(index + 1)
                    .ok_or_else(|| "missing value for --user-root".to_owned())?;
                let path = PathBuf::from(value);
                let absolute = if path.is_absolute() {
                    path
                } else {
                    env::current_dir()
                        .map_err(|error| format!("cannot resolve current directory: {error}"))?
                        .join(path)
                };
                let path = hive_core::normalize_platform_root(&absolute);
                user_root = Some(path);
                index += 2;
            }
            option => return Err(format!("unknown or duplicate update option: {option}")),
        }
    }
    interaction.resolve(false, false)?;
    Ok(UpdateArguments {
        channel,
        confirm,
        handoff_executable,
        user_root,
        interaction,
    })
}

fn direct_replacement_required(
    executable: &Path,
    channel: UpdateChannel,
    registry: &impl RegistrySource,
) -> Result<bool, String> {
    let expected: SemVersion = env!("CARGO_PKG_VERSION")
        .parse()
        .map_err(|_| "invalid compiled version")?;
    // #407 defect 13: an `npx` rescue replaces the global install, not the cache program it
    // runs from, so the decision follows the rescue owner.
    if rescue::in_npx_cache(executable) {
        let target = target_package(&registry.fetch()?, channel)?;
        let owner = rescue::global_owner(executable, &target);
        return Ok(rescue_defers_loaded_image(
            owner.as_ref(),
            &target,
            &expected,
        ));
    }
    let Ok(owner @ InstallOwner::Direct { .. }) = discover_owner(executable, expected) else {
        return Ok(false);
    };
    let target = target_package(&registry.fetch()?, channel)?;
    // Only an actual compatible replacement needs the installer's locked-image protocol.
    // The same cached metadata is used by the normal flow after this decision.
    Ok(target.product.major == expected.major && target > *owner.package_version())
}

/// The locked-image decision for an `npx` rescue (#407 defect 13). Only a direct install
/// owner runs the Windows installer whose image another Hive process may hold; npm and an
/// owner that could not be determined do not. The rescue always installs (the flow skips the
/// "unchanged" check for it), so a compatible target is enough; another major is refused by
/// the flow before any install.
fn rescue_defers_loaded_image(
    owner: Option<&InstallOwner>,
    target: &PackageVersion,
    expected: &SemVersion,
) -> bool {
    matches!(owner, Some(InstallOwner::Direct { .. })) && target.product.major == expected.major
}

pub(crate) fn wait_for_windows_direct_unlock(executable: &Path) -> Result<(), String> {
    if !cfg!(windows) {
        return Ok(());
    }
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match fs::OpenOptions::new().write(true).open(executable) {
            Ok(file) => {
                drop(file);
                return Ok(());
            }
            Err(error)
                if error.kind() == io::ErrorKind::PermissionDenied && Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(50));
            }
            Err(error) => return Err(format!("direct update executable remained locked: {error}")),
        }
    }
}

/// Display language only (U1 allows it). Settings are not validated here: any read or parse
/// failure, or an unknown value, falls back to English, so broken settings never stop the
/// update before the handoff.
fn selected_language(user_root: &Path) -> Language {
    let bytes = crate::user_install::open_user_root_for_setup(user_root)
        .and_then(|root| {
            crate::user_install::read_user_setup_file(
                &root,
                Path::new(".hive/config/user-setup.yml"),
                crate::user_setup::MAX_USER_SETUP_BYTES,
            )
        })
        .ok()
        .flatten();
    let language = bytes
        .and_then(|bytes| serde_yaml::from_slice::<serde_yaml::Value>(&bytes).ok())
        .and_then(|value| {
            value
                .get("interface_language")
                .and_then(serde_yaml::Value::as_str)
                .map(str::to_owned)
        });
    if language.as_deref() == Some("ko") {
        Language::Ko
    } else {
        Language::En
    }
}

#[cfg(test)]
fn update_flow(
    executable: &Path,
    language: Language,
    registry: &impl RegistrySource,
    installer: &impl Installer,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> Result<FlowOutcome, String> {
    update_flow_with_projection(
        &UpdateFlowContext {
            executable,
            user_root: Path::new(""),
            language,
            turn: &turn::Turn::none(),
        },
        registry,
        installer,
        &NoopProjectionRefresher,
        input,
        output,
    )
}

#[cfg(test)]
fn update_flow_with_projection(
    context: &UpdateFlowContext<'_>,
    registry: &impl RegistrySource,
    installer: &impl Installer,
    refresher: &impl ProjectionRefresher,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> Result<FlowOutcome, String> {
    update_flow_with_projection_channel(
        context,
        registry,
        installer,
        refresher,
        UpdateSelection {
            channel: UpdateChannel::Stable,
            confirmed: false,
        },
        input,
        output,
        &mut output::CoreUpdate::default(),
    )
}

#[allow(clippy::too_many_arguments)]
fn update_flow_with_projection_channel(
    context: &UpdateFlowContext<'_>,
    registry: &impl RegistrySource,
    installer: &impl Installer,
    refresher: &impl ProjectionRefresher,
    selection: UpdateSelection,
    input: &mut impl BufRead,
    output: &mut impl Write,
    core_update: &mut output::CoreUpdate,
) -> Result<FlowOutcome, String> {
    let current_product: SemVersion = env!("CARGO_PKG_VERSION")
        .parse()
        .map_err(|error| format!("compiled Hive version is invalid: {error}"))?;
    let Installed {
        mut program,
        owner,
        incomplete,
    } = installed_now(context, current_product)?;
    core_update.from_version = Some(owner.package_version().exact.clone());
    core_update.to_version.clone_from(&core_update.from_version);
    let metadata = registry.fetch()?;
    let mut target = target_package(&metadata, selection.channel)?;
    if incomplete && target < *owner.package_version() {
        // A repair never goes back to an older version, such as the stable one of a test install.
        target = owner.package_version().clone();
    }
    core_update.requested_version = Some(target.exact.clone());
    if target.product.major != current_product.major {
        return Err(format!(
            "the npm distribution targets product {} and requires explicit major-version authority",
            target.product
        ));
    }
    // OV170-089 3.4: from an `npx` cache, the global install is the one to replace.
    let mut rescue = rescue::global_owner(context.executable, &target);
    if let Some(global) = rescue
        .as_ref()
        .and_then(|owner| updated_meanwhile(context, owner, &target))
    {
        program = global;
        rescue = None;
    }
    if target <= *owner.package_version() && rescue.is_none() && !incomplete {
        core_update.status = "unchanged";
        return reconcile_current(context, &program, refresher, input, output);
    }
    // OV170-103 A1 (U1): no saved state is read before the install. A broken record never
    // stops the new program from being installed; the saved hosts are read after it.
    let installed_owner = rescue.as_ref().unwrap_or(&owner);
    let asks = !selection.confirmed;
    write_prompt(output, context.language, installed_owner, &target, asks)?;
    if !selection.confirmed {
        // Nobody waits while a person reads the question.
        context.turn.release();
        let mut answer = String::new();
        let read = input
            .read_line(&mut answer)
            .map_err(|error| format!("cannot read update confirmation: {error}"))?;
        if read == 0 || !accepted(context.language, &answer) {
            write_declined(output, context.language)?;
            return Ok(FlowOutcome::Declined);
        }
        if context.turn.take()? {
            // Another update ran in the meantime: look again at what is installed now.
            return update_flow_with_projection_channel(
                context,
                registry,
                installer,
                refresher,
                UpdateSelection {
                    confirmed: true,
                    ..selection
                },
                input,
                output,
                core_update,
            );
        }
    }
    core_update.status = "unverified";
    core_update.to_version = None;
    // OV170-204: where the running program sat before the install. On Windows npm moves the
    // locked old program aside, so its own path can lead to the old package afterwards.
    let installed_from = program.canonicalize().ok().or(Some(program));
    write_installing(output, context.language)?;
    let replacing = context.turn.replacing();
    installer.install(installed_owner, &target)?;
    let program = installed_program(context, installed_from.as_deref(), &owner, rescue.as_ref())?;
    let activated_owner = discover_owner(&program, target.product)?;
    if activated_owner.label() != installed_owner.label()
        || activated_owner.package_version() != &target
    {
        return Err("the install owner did not activate the exact requested package".to_owned());
    }
    drop(replacing);
    core_update.status = "verified";
    core_update.to_version = Some(target.exact.clone());
    if refresher.completes_in_new_program() {
        if refresher.may_ask() {
            context.turn.release();
        }
        return finish_in_new_program(context, &program, refresher, &target, output);
    }
    finish_with_saved_hosts(context, &program, refresher, &target, input, output)
}

/// The installed program is current; only the user level is checked and completed.
///
/// OV170-391: the installed program does that itself, under the setup lock. Nothing is read
/// here first, because another Hive command may be replacing the saved files at this moment.
fn reconcile_current(
    context: &UpdateFlowContext<'_>,
    program: &Path,
    refresher: &impl ProjectionRefresher,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> Result<FlowOutcome, String> {
    if refresher.may_ask() {
        context.turn.release();
    }
    if refresher.completes_in_new_program() {
        return finish_current_program(context, program, refresher, output);
    }
    let mut hosts = refresher.authenticated_hosts(context.user_root)?;
    let bootstrap = hosts.is_empty();
    if !bootstrap {
        refresher
            .refresh_and_validate(program, context.user_root, &hosts)
            .map_err(|error| {
                format!("authenticated user projection reconciliation failed: {error}")
            })?;
        let (language, hosts) = refresher.summary(context.language, &hosts);
        write_reconciled(output, language, &hosts)?;
        return Ok(FlowOutcome::Reconciled);
    }
    if refresher.requires_host_selection() {
        hosts = select_bootstrap_hosts(context.language, input, output)?;
    }
    refresher
        .bootstrap_and_validate(program, context.user_root, &hosts)
        .map_err(|error| format!("initial user projection bootstrap failed: {error}"))?;
    let (language, hosts) = refresher.summary(context.language, &hosts);
    write_bootstrapped(output, language, &hosts)?;
    Ok(FlowOutcome::Reconciled)
}

fn finish_with_saved_hosts(
    context: &UpdateFlowContext<'_>,
    program: &Path,
    refresher: &impl ProjectionRefresher,
    target: &PackageVersion,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> Result<FlowOutcome, String> {
    let mut hosts = refresher.authenticated_hosts(context.user_root).map_err(|error| {
        format!(
            "Aigent Hive binary update completed, but the saved user projection hosts could not be read: {error}"
        )
    })?;
    let bootstrap = hosts.is_empty();
    if bootstrap && refresher.requires_host_selection() {
        hosts = select_bootstrap_hosts(context.language, input, output)?;
    }
    if bootstrap {
        refresher
            .bootstrap_and_validate(program, context.user_root, &hosts)
            .map_err(|error| {
                format!(
                    "Aigent Hive binary update completed, but initial user projection bootstrap failed: {error}"
                )
            })?;
    } else {
        refresher
            .refresh_and_validate(program, context.user_root, &hosts)
            .map_err(|error| {
                format!(
                    "Aigent Hive binary update completed, but the authenticated user projection refresh failed: {error}"
                )
            })?;
    }
    let (language, hosts) = refresher.summary(context.language, &hosts);
    write_installed(output, language, target, &hosts)?;
    Ok(FlowOutcome::Installed)
}

struct Installed {
    program: PathBuf,
    owner: InstallOwner,
    /// An update was killed while it replaced the program; the install owner writes it again.
    incomplete: bool,
}

/// What is installed now. Another update may have replaced the program since this one started.
fn installed_now(
    context: &UpdateFlowContext<'_>,
    current_product: SemVersion,
) -> Result<Installed, String> {
    let program = launcher::settled(context.executable);
    let owner = discover_owner(&program, current_product);
    if context.turn.interrupted() {
        let owner = match owner {
            Ok(owner) => owner,
            Err(error) => owner_by_place(&program, current_product).ok_or(error)?,
        };
        return Ok(Installed {
            program,
            owner,
            incomplete: true,
        });
    }
    let owner = match owner {
        Ok(owner) => owner,
        // A program of a newer product than the running one: an update before this one put it
        // there.
        Err(error) => installed_product(&program)
            .filter(|product| *product > current_product)
            .and_then(|product| discover_owner(&program, product).ok())
            .ok_or(error)?,
    };
    Ok(Installed {
        program,
        owner,
        incomplete: false,
    })
}

/// The product version the package files at `program` name; `discover_owner` checks it.
fn installed_product(program: &Path) -> Option<SemVersion> {
    let prefix = program.parent()?.parent()?;
    let read = |path: PathBuf| {
        read_optional_regular(&path, MAX_MANIFEST_BYTES)
            .ok()
            .flatten()
    };
    if let Some(bytes) = read(prefix.join("share/aigent-hive/install-receipt.json")) {
        let receipt: DirectReceipt = serde_json::from_slice(&bytes).ok()?;
        return receipt.version.parse().ok();
    }
    let manifest: NpmManifest = serde_json::from_slice(&read(prefix.join("package.json"))?).ok()?;
    manifest.aigent_hive.product_version.parse().ok()
}

/// The install owner of an incomplete program, by where it belongs.
fn owner_by_place(program: &Path, product: SemVersion) -> Option<InstallOwner> {
    let package_version =
        parse_package_version(env!("HIVE_PACKAGE_VERSION")).unwrap_or_else(|_| PackageVersion {
            channel: PackageChannel::Stable,
            exact: product.to_string(),
            product,
        });
    if launcher::npm_umbrella(program).is_some() {
        return Some(InstallOwner::Npm { package_version });
    }
    launcher::turn_folder(program)?;
    Some(InstallOwner::Direct {
        package_version,
        prefix: program.parent()?.parent()?.to_path_buf(),
    })
}

/// The global program an `npx` rescue would replace, when the update it waited for already
/// installed this version (OV170-363).
fn updated_meanwhile(
    context: &UpdateFlowContext<'_>,
    owner: &InstallOwner,
    target: &PackageVersion,
) -> Option<PathBuf> {
    if !context.turn.waited() {
        return None;
    }
    let program = rescue::installed_program(owner)?;
    let installed = discover_owner(&program, target.product).ok()?;
    (installed.label() == owner.label() && installed.package_version() == target).then_some(program)
}

/// The program in place is the wanted one, also when another update just put it there. It reads,
/// repairs and refreshes the saved user state itself, as after an install.
fn finish_current_program(
    context: &UpdateFlowContext<'_>,
    program: &Path,
    refresher: &impl ProjectionRefresher,
    output: &mut impl Write,
) -> Result<FlowOutcome, String> {
    refresher
        .refresh_and_validate(program, context.user_root, &[])
        .map_err(|error| {
            format!(
                "Aigent Hive is current, but the user settings update could not be finished: {error}"
            )
        })?;
    let (language, hosts) = refresher.summary(context.language, &[]);
    write_reconciled(output, language, &hosts)?;
    Ok(FlowOutcome::Reconciled)
}

/// The program to check and hand off to after the install. The `npx` rescue uses the global
/// install it replaced, never the cache program it runs from (#407 defect 13).
fn installed_program(
    context: &UpdateFlowContext<'_>,
    installed_from: Option<&Path>,
    owner: &InstallOwner,
    rescue: Option<&InstallOwner>,
) -> Result<PathBuf, String> {
    match rescue {
        Some(rescue_owner) => rescue::installed_program(rescue_owner).ok_or_else(|| {
            format!(
                "the {} install was updated from the npx cache, but its program was not found; open a new terminal and run `hive update`",
                rescue_owner.label()
            )
        }),
        None => Ok(launcher::activated_program(
            context.executable,
            installed_from,
            owner,
            false,
        )),
    }
}

/// OV170-103 A1: the newly installed program reads, repairs and refreshes the saved user state.
/// `program` is the program the install activated, not the running one (OV170-204).
fn finish_in_new_program(
    context: &UpdateFlowContext<'_>,
    program: &Path,
    refresher: &impl ProjectionRefresher,
    target: &PackageVersion,
    output: &mut impl Write,
) -> Result<FlowOutcome, String> {
    refresher
        .refresh_and_validate(program, context.user_root, &[])
        .map_err(|error| {
            format!(
                "Aigent Hive binary update completed, but the new version could not finish the user settings update: {error}"
            )
        })?;
    let (language, hosts) = refresher.summary(context.language, &[]);
    write_installed(output, language, target, &hosts)?;
    Ok(FlowOutcome::Installed)
}

fn target_package(bytes: &[u8], channel: UpdateChannel) -> Result<PackageVersion, String> {
    let metadata: RegistryMetadata = serde_json::from_slice(bytes)
        .map_err(|error| format!("registry response is malformed JSON: {error}"))?;
    let tagged = match channel {
        UpdateChannel::Stable => &metadata.dist_tags.latest,
        UpdateChannel::Test => metadata.dist_tags.test.as_deref().ok_or_else(|| {
            "npm registry does not publish an aigent-hive test channel".to_owned()
        })?,
    };
    let target = parse_package_version(tagged)?;
    let package = metadata.versions.get(&target.exact).ok_or_else(|| {
        "registry latest tag does not name a published package version".to_owned()
    })?;
    let bound_product: SemVersion = package
        .aigent_hive
        .product_version
        .parse()
        .map_err(|error| format!("registry product version is invalid: {error}"))?;
    if bound_product != target.product {
        return Err("registry package version and embedded product version disagree".to_owned());
    }
    Ok(target)
}

/// What `hive update --check` compares the installed package with (OV170-202).
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct CheckTarget {
    /// The exact npm package version, such as `0.17.0-test.22`.
    pub(crate) exact: String,
    /// The target is a numbered test release, installed with `hive update --channel test`.
    pub(crate) test_channel: bool,
    /// The target is newer than the installed package.
    pub(crate) newer: bool,
}

/// A test install compares with the npm `test` dist-tag (or a newer stable `latest`); any other
/// install compares with `latest`. These are the tags `hive update` itself installs.
pub(crate) fn check_target(metadata: &[u8], installed: &str) -> Result<CheckTarget, String> {
    #[derive(Deserialize)]
    struct Tags {
        #[serde(rename = "dist-tags")]
        dist_tags: DistTags,
    }
    let tags: Tags = serde_json::from_slice(metadata)
        .map_err(|error| format!("registry response has no readable dist-tags: {error}"))?;
    let installed = installed_package_version(installed)?;
    let latest = parse_package_version(&tags.dist_tags.latest)?;
    let target = match (&installed.channel, tags.dist_tags.test.as_deref()) {
        (PackageChannel::Test(_), Some(test)) => parse_package_version(test)?.max(latest),
        _ => latest,
    };
    Ok(compare_check_target(target, &installed))
}

/// A target recorded by an earlier check, compared again without the network.
pub(crate) fn recorded_check_target(
    recorded: &str,
    installed: &str,
) -> Result<CheckTarget, String> {
    let installed = installed_package_version(installed)?;
    Ok(compare_check_target(
        parse_package_version(recorded)?,
        &installed,
    ))
}

fn compare_check_target(target: PackageVersion, installed: &PackageVersion) -> CheckTarget {
    CheckTarget {
        newer: target > *installed,
        test_channel: matches!(target.channel, PackageChannel::Test(_)),
        exact: target.exact,
    }
}

fn installed_package_version(installed: &str) -> Result<PackageVersion, String> {
    match installed.strip_suffix("-dev") {
        // A local developer build compares by its product version only.
        Some(product) => Ok(PackageVersion {
            product: product
                .parse()
                .map_err(|error| format!("installed product version is invalid: {error}"))?,
            channel: PackageChannel::Stable,
            exact: installed.to_owned(),
        }),
        None => parse_package_version(installed),
    }
}

fn parse_package_version(value: &str) -> Result<PackageVersion, String> {
    let (product, channel) = if let Some(product) = value.strip_suffix("-test") {
        (product, PackageChannel::Test(None))
    } else if let Some((product, revision)) = value.split_once("-test.") {
        if revision.is_empty()
            || revision.starts_with('0')
            || !revision.bytes().all(|byte| byte.is_ascii_digit())
        {
            return Err("npm test package revision must be a positive integer".to_owned());
        }
        let revision = revision
            .parse()
            .map_err(|_| "npm test package revision is out of range".to_owned())?;
        (product, PackageChannel::Test(Some(revision)))
    } else {
        (value, PackageChannel::Stable)
    };
    let product: SemVersion = product
        .parse()
        .map_err(|error| format!("npm package product version is invalid: {error}"))?;
    Ok(PackageVersion {
        product,
        channel,
        exact: value.to_owned(),
    })
}

fn discover_owner(executable: &Path, expected_product: SemVersion) -> Result<InstallOwner, String> {
    let executable = executable
        .canonicalize()
        .map_err(|error| format!("cannot resolve the running Hive executable: {error}"))?;
    ensure_regular(&executable, MAX_BINARY_BYTES)?;
    let expected_executable = if cfg!(windows) { "hive.exe" } else { "hive" };
    if executable.file_name().and_then(|name| name.to_str()) != Some(expected_executable)
        || executable
            .parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            != Some("bin")
    {
        return Err("the running Hive executable is outside a supported install layout".to_owned());
    }
    let prefix = executable
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| "the running Hive executable has no installation prefix".to_owned())?;
    let receipt = prefix.join("share/aigent-hive/install-receipt.json");
    match read_optional_regular(&receipt, MAX_MANIFEST_BYTES)? {
        Some(bytes) => discover_direct(&executable, prefix, &bytes, expected_product),
        None => discover_npm(&executable, expected_product),
    }
}

fn discover_direct(
    executable: &Path,
    prefix: &Path,
    bytes: &[u8],
    expected_product: SemVersion,
) -> Result<InstallOwner, String> {
    let receipt: DirectReceipt = serde_json::from_slice(bytes)
        .map_err(|error| format!("direct install receipt is malformed: {error}"))?;
    let version: SemVersion = receipt
        .version
        .parse()
        .map_err(|error| format!("direct install product version is invalid: {error}"))?;
    let package_version = parse_package_version(&receipt.package_version)?;
    if receipt.schema_version != 1
        || receipt.owner != "direct"
        || receipt.product != "aigent-hive"
        || version != expected_product
        || package_version.product != version
    {
        return Err("direct install receipt does not authenticate this Hive version".to_owned());
    }
    let expected_digest = receipt
        .artifact_sha256
        .strip_prefix("sha256:")
        .filter(|digest| digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or_else(|| "direct install receipt contains an invalid artifact digest".to_owned())?;
    let binary = fs::read(executable)
        .map_err(|error| format!("cannot read the running Hive executable: {error}"))?;
    if sha256_digest(&binary) != format!("sha256:{}", expected_digest.to_ascii_lowercase()) {
        return Err("direct install receipt does not match the running Hive executable".to_owned());
    }
    Ok(InstallOwner::Direct {
        package_version,
        prefix: prefix.to_path_buf(),
    })
}

fn discover_npm(executable: &Path, expected_product: SemVersion) -> Result<InstallOwner, String> {
    let package_root = executable
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| "npm native executable has no package root".to_owned())?;
    let manifest_path = package_root.join("package.json");
    let bytes = read_optional_regular(&manifest_path, MAX_MANIFEST_BYTES)?
        .ok_or_else(|| "no authenticated direct or npm install owner was found".to_owned())?;
    let manifest: NpmManifest = serde_json::from_slice(&bytes)
        .map_err(|error| format!("npm platform package manifest is malformed: {error}"))?;
    let expected_name = platform_package_name()?;
    let product: SemVersion = manifest
        .aigent_hive
        .product_version
        .parse()
        .map_err(|error| format!("npm platform product version is invalid: {error}"))?;
    let package_version = parse_package_version(&manifest.version)?;
    if manifest.name != expected_name
        || product != expected_product
        || package_version.product != product
    {
        return Err("npm platform package does not authenticate this Hive executable".to_owned());
    }
    Ok(InstallOwner::Npm { package_version })
}

fn platform_package_name() -> Result<&'static str, String> {
    match (env::consts::OS, env::consts::ARCH) {
        ("macos", "aarch64") => Ok("@aigent-hive/darwin-arm64"),
        ("macos", "x86_64") => Ok("@aigent-hive/darwin-x64"),
        ("linux", "aarch64") => Ok("@aigent-hive/linux-arm64"),
        ("linux", "x86_64") => Ok("@aigent-hive/linux-x64"),
        ("windows", "x86_64") => Ok("@aigent-hive/win32-x64"),
        (operating_system, architecture) => Err(format!(
            "interactive update is unsupported on {operating_system}/{architecture}"
        )),
    }
}

fn ensure_regular(path: &Path, maximum: u64) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("cannot inspect {}: {error}", path.display()))?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || is_reparse_point(&metadata) {
        return Err(format!(
            "{} must be a regular non-link file",
            path.display()
        ));
    }
    if metadata.len() > maximum {
        return Err(format!("{} exceeds the size limit", path.display()));
    }
    Ok(())
}

fn read_optional_regular(path: &Path, maximum: u64) -> Result<Option<Vec<u8>>, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => {
            ensure_regular(path, maximum)?;
            fs::read(path)
                .map(Some)
                .map_err(|error| format!("cannot read {}: {error}", path.display()))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("cannot inspect {}: {error}", path.display())),
    }
}

#[cfg(windows)]
fn is_reparse_point(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    metadata.file_attributes() & 0x400 != 0
}

#[cfg(not(windows))]
const fn is_reparse_point(_metadata: &fs::Metadata) -> bool {
    false
}

fn install_with_npm(target: &PackageVersion, runner: &impl CommandRunner) -> Result<(), String> {
    let program_name = if cfg!(windows) { "npm.cmd" } else { "npm" };
    let program = runner
        .qualify(program_name)
        .map_err(|error| format!("cannot qualify npm install owner: {error}"))?;
    let package = format!("aigent-hive@{}", target.exact);
    // OV170-363: npm takes the old program away before it downloads the new one, and `hive` is
    // missing until the download ends. With the packages in npm's cache that takes about a second.
    // Whatever goes wrong here, the install below downloads them itself.
    if let Ok(platform) = platform_package_name() {
        let native = format!("{platform}@{}", target.exact);
        let _ = runner.run(
            &program,
            &["cache", "add", &package, &native],
            INSTALL_TIMEOUT,
            INSTALL_OUTPUT_LIMIT,
        );
    }
    let mut pauses = HELD_FILE_PAUSES.iter();
    loop {
        let output = runner
            .run(
                &program,
                &["install", "-g", &package],
                INSTALL_TIMEOUT,
                INSTALL_OUTPUT_LIMIT,
            )
            .map_err(|error| format!("npm update failed: {error}"))?;
        if output.success {
            return Ok(());
        }
        match pauses.next() {
            Some(pause) if held_by_a_command(&output.stderr) => thread::sleep(*pause),
            _ => return Err("npm install owner rejected the exact update".to_owned()),
        }
    }
}

/// How long npm's files are given back before npm tries again.
const HELD_FILE_PAUSES: [Duration; 4] = [
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
];

/// OV170-363: Windows refuses to move a file that another program has open, and `cmd.exe` opens
/// `hive.cmd` for a moment whenever somebody starts `hive`. npm then puts everything back and
/// ends with this error, so the install can run again.
fn held_by_a_command(errors: &[u8]) -> bool {
    let errors = String::from_utf8_lossy(errors);
    errors.contains("EBUSY") || (errors.contains("EPERM") && errors.contains("syscall rename"))
}

fn install_direct(
    prefix: &Path,
    target: &PackageVersion,
    runner: &impl CommandRunner,
    defer_loaded_image: bool,
) -> Result<(), String> {
    let extension = if cfg!(windows) { ".ps1" } else { ".sh" };
    let url = format!(
        "https://unpkg.com/aigent-hive@{}/install{}",
        target.exact, extension
    );
    let bytes = crate::update_discovery::fetch_https(&url, MAX_INSTALLER_BYTES)?;
    validate_direct_installer(&bytes, target)?;
    let mut installer = tempfile::Builder::new()
        .prefix("aigent-hive-update-")
        .suffix(extension)
        .tempfile()
        .map_err(|error| format!("cannot stage the direct installer: {error}"))?;
    installer
        .write_all(&bytes)
        .and_then(|()| installer.flush())
        .map_err(|error| format!("cannot write the direct installer: {error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        fs::set_permissions(installer.path(), fs::Permissions::from_mode(0o700))
            .map_err(|error| format!("cannot protect the staged direct installer: {error}"))?;
    }
    let installer_path_guard = installer.into_temp_path();
    let installer_path = installer_path_guard
        .to_str()
        .ok_or_else(|| "direct installer path is not UTF-8".to_owned())?;
    let prefix = prefix
        .to_str()
        .ok_or_else(|| "direct install prefix is not UTF-8".to_owned())?;
    let output = if cfg!(windows) {
        let program = runner
            .qualify("powershell.exe")
            .map_err(|error| format!("cannot qualify Windows PowerShell 5.1: {error}"))?;
        let product = target.product.to_string();
        let mut arguments = vec![
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            installer_path,
            "-Version",
            &product,
            "-PackageVersion",
            &target.exact,
            "-Prefix",
            prefix,
        ];
        if defer_loaded_image {
            arguments.push("-DeferLockedBackup");
        }
        runner.run(&program, &arguments, INSTALL_TIMEOUT, INSTALL_OUTPUT_LIMIT)
    } else {
        let program = runner
            .qualify("env")
            .map_err(|error| format!("cannot qualify the direct install environment: {error}"))?;
        let product = format!("AIGENT_HIVE_VERSION={}", target.product);
        let package = format!("AIGENT_HIVE_PACKAGE_VERSION={}", target.exact);
        let prefix = format!("AIGENT_HIVE_PREFIX={prefix}");
        runner.run(
            &program,
            &[&product, &package, &prefix, "sh", installer_path],
            INSTALL_TIMEOUT,
            INSTALL_OUTPUT_LIMIT,
        )
    }
    .map_err(|error| format!("direct update failed: {error}"))?;
    drop(installer_path_guard);
    if !output.success {
        return Err("direct install owner rejected the exact update".to_owned());
    }
    Ok(())
}

fn validate_direct_installer(bytes: &[u8], target: &PackageVersion) -> Result<(), String> {
    let text =
        std::str::from_utf8(bytes).map_err(|_| "direct installer is not valid UTF-8".to_owned())?;
    if unresolved_release_marker(text) {
        return Err("direct installer contains unresolved release markers".to_owned());
    }
    let expected_product = if cfg!(windows) {
        format!("[string]$Version = \"{}\"", target.product)
    } else {
        format!("embedded_product_version='{}'", target.product)
    };
    let expected_package = if cfg!(windows) {
        format!("[string]$PackageVersion = \"{}\"", target.exact)
    } else {
        format!("embedded_package_version='{}'", target.exact)
    };
    if !text.contains(&expected_product) || !text.contains(&expected_package) {
        return Err("direct installer does not bind the exact requested release".to_owned());
    }
    Ok(())
}

/// A release marker `__AIGENT_HIVE_<NAME>__` the release renderer left in place, in any quoting
/// (`'…'` in `install.sh`, `"…"` in `install.ps1`, bare in `install.cmd`). Only the optional
/// signer identities may stay unset; the installers check those themselves (#407 defect 23).
fn unresolved_release_marker(text: &str) -> bool {
    const OPTIONAL: [&str; 2] = ["APPLE_TEAM_ID", "WINDOWS_CERTIFICATE_THUMBPRINT"];
    const PREFIX: &str = "__AIGENT_HIVE_";
    let mut rest = text;
    while let Some(start) = rest.find(PREFIX) {
        let after = &rest[start + PREFIX.len()..];
        let name_len = after
            .bytes()
            .take_while(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || *byte == b'_')
            .count();
        let candidate = &after[..name_len];
        if let Some(name) = candidate.strip_suffix("__") {
            if !name.is_empty() && !OPTIONAL.contains(&name) {
                return true;
            }
        }
        rest = after;
    }
    false
}

fn accepted(language: Language, answer: &str) -> bool {
    let answer = answer.trim();
    match language {
        Language::En => answer.eq_ignore_ascii_case("y") || answer.eq_ignore_ascii_case("yes"),
        Language::Ko => {
            answer.eq_ignore_ascii_case("y")
                || answer.eq_ignore_ascii_case("yes")
                || matches!(answer, "예" | "네")
        }
    }
}

fn write_prompt(
    output: &mut impl Write,
    language: Language,
    owner: &InstallOwner,
    target: &PackageVersion,
    asks: bool,
) -> Result<(), String> {
    // An approved run asks nothing, so it says only what it does (OV170-405).
    let question = match (asks, language) {
        (false, _) => "",
        (true, Language::En) => "Proceed? [y/N]: ",
        (true, Language::Ko) => "진행할까요? [y/N]: ",
    };
    let command = match owner {
        InstallOwner::Npm { .. } => format!("npm install -g aigent-hive@{}", target.exact),
        InstallOwner::Direct { .. } if cfg!(windows) => format!(
            "download https://unpkg.com/aigent-hive@{}/install.ps1; powershell.exe -File install.ps1 -Version {} -PackageVersion {}",
            target.exact, target.product, target.exact
        ),
        InstallOwner::Direct { .. } => format!(
            "download https://unpkg.com/aigent-hive@{}/install.sh; sh install.sh with AIGENT_HIVE_VERSION={} AIGENT_HIVE_PACKAGE_VERSION={}",
            target.exact, target.product, target.exact
        ),
    };
    match language {
        Language::En => write!(
            output,
            "Aigent Hive update available: {} -> {}\nInstall owner: {}\nExact operation: {}\nUser projection refresh: {}\n{question}",
            owner.package_version().exact,
            target.exact,
            owner.label(),
            command,
            projection_scope_message(Language::En),
        ),
        Language::Ko => write!(
            output,
            "Aigent Hive 갱신 가능: {} -> {}\n설치 소유자: {}\n정확한 작업: {}\n사용자 투영 갱신: {}\n{question}",
            owner.package_version().exact,
            target.exact,
            owner.label(),
            command,
            projection_scope_message(Language::Ko),
        ),
    }
    .and_then(|()| output.flush())
    .map_err(|error| format!("cannot display the update confirmation: {error}"))
}

/// The download and install print nothing themselves, so say that they run.
fn write_installing(output: &mut impl Write, language: Language) -> Result<(), String> {
    writeln!(
        output,
        "\n{}",
        match language {
            Language::En =>
                "Downloading and installing the new version. This can take a minute or two.",
            Language::Ko => "새 버전을 내려받아 설치하는 중입니다. 1~2분 걸릴 수 있습니다.",
        }
    )
    .and_then(|()| output.flush())
    .map_err(|error| format!("cannot display the update progress: {error}"))
}

fn select_bootstrap_hosts(
    language: Language,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> Result<Vec<String>, String> {
    let prompt = match language {
        Language::En => "No authenticated Hive user installation was found. Select hosts to initialize (codex, claude, antigravity; comma-separated): ",
        Language::Ko => "인증된 Hive 사용자 설치가 없습니다. 초기화할 호스트를 선택하세요 (codex, claude, antigravity; 쉼표로 구분): ",
    };
    output
        .write_all(prompt.as_bytes())
        .and_then(|()| output.flush())
        .map_err(|error| format!("cannot display host selection: {error}"))?;
    let mut answer = String::new();
    let read = input
        .read_line(&mut answer)
        .map_err(|error| format!("cannot read host selection: {error}"))?;
    if read == 0 {
        return Err("initial user projection requires selecting at least one host".to_owned());
    }
    let mut hosts = answer
        .trim()
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    hosts.sort();
    hosts.dedup();
    if hosts.is_empty()
        || hosts
            .iter()
            .any(|host| !matches!(host.as_str(), "codex" | "claude" | "antigravity"))
    {
        return Err("select one or more of: codex, claude, antigravity".to_owned());
    }
    Ok(hosts)
}

fn write_reconciled(
    output: &mut impl Write,
    language: Language,
    hosts: &[String],
) -> Result<(), String> {
    let message = match language {
        Language::En => format!(
            "Aigent Hive is current; user guidance updated and verified for: {}.\n",
            hosts.join(", ")
        ),
        Language::Ko => format!(
            "Aigent Hive는 최신 상태이며 다음 앱의 사용자 지침을 갱신·검증했습니다: {}.\n",
            hosts.join(", ")
        ),
    };
    output
        .write_all(message.as_bytes())
        .map_err(|error| format!("cannot display update status: {error}"))
}

fn write_bootstrapped(
    output: &mut impl Write,
    language: Language,
    hosts: &[String],
) -> Result<(), String> {
    let message = match language {
        Language::En => format!("Aigent Hive is current; user settings and guidance installed and verified for: {}.\n", hosts.join(", ")),
        Language::Ko => format!("Aigent Hive는 최신 상태입니다. 다음 앱의 초기 설정과 사용자 지침 설치·검증을 마쳤습니다: {}.\n", hosts.join(", ")),
    };
    output
        .write_all(message.as_bytes())
        .map_err(|error| format!("cannot display update status: {error}"))
}

fn write_declined(output: &mut impl Write, language: Language) -> Result<(), String> {
    let message = match language {
        Language::En => "Update declined; no files were changed.\n",
        Language::Ko => "갱신 거절, 파일 변경 없음.\n",
    };
    output
        .write_all(message.as_bytes())
        .map_err(|error| format!("cannot display update status: {error}"))
}

fn write_installed(
    output: &mut impl Write,
    language: Language,
    target: &PackageVersion,
    hosts: &[String],
) -> Result<(), String> {
    let message = match language {
        Language::En if hosts.is_empty() => format!(
            "Aigent Hive update complete: {}. No authenticated user projection was present; no user files were changed.\n",
            target.exact
        ),
        Language::Ko if hosts.is_empty() => format!(
            "Aigent Hive 갱신 완료: {}. 인증된 사용자 투영이 없어 사용자 파일은 변경하지 않았습니다.\n",
            target.exact
        ),
        Language::En => format!(
            "Aigent Hive update complete: {}. User guidance updated and verified for: {}.\n",
            target.exact,
            hosts.join(", ")
        ),
        Language::Ko => format!(
            "Aigent Hive 갱신 완료: {}. 사용자 지침을 갱신·검증한 앱: {}.\n",
            target.exact,
            hosts.join(", ")
        ),
    };
    output
        .write_all(message.as_bytes())
        .map_err(|error| format!("cannot display update status: {error}"))
}

fn projection_scope_message(language: Language) -> &'static str {
    match language {
        Language::En => "the new version checks the saved settings after the install",
        Language::Ko => "설치 뒤 새 버전이 저장된 설정 확인",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::{CommandOutput, QualifiedExecutable, SensorError};
    use std::cell::RefCell;
    use std::io::Cursor;
    use tempfile::tempdir;

    /// Upgrade contract U1: the display language is read without validating settings, so
    /// broken or newer settings never stop the update before the handoff.
    #[test]
    fn language_falls_back_without_validating_settings() {
        let root = tempdir().unwrap();
        assert!(matches!(selected_language(root.path()), Language::En));
        let config = root.path().join(".hive/config/user-setup.yml");
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(
            &config,
            "interface_language: ko
unknown_future_field: 1
",
        )
        .unwrap();
        assert!(matches!(selected_language(root.path()), Language::Ko));
        fs::write(&config, "{{{ not yaml").unwrap();
        assert!(matches!(selected_language(root.path()), Language::En));
    }

    #[test]
    fn relative_user_root_is_resolved_from_current_directory() {
        let arguments =
            parse_arguments(&["--user-root".into(), ".".into()]).expect("relative user root");
        assert_eq!(
            arguments.user_root,
            Some(hive_core::normalize_platform_root(
                &std::env::current_dir().unwrap()
            ))
        );
    }

    struct FakeRegistry(Vec<u8>);

    impl RegistrySource for FakeRegistry {
        fn fetch(&self) -> Result<Vec<u8>, String> {
            Ok(self.0.clone())
        }
    }

    struct FakeInstaller {
        calls: RefCell<Vec<String>>,
        manifest: Option<PathBuf>,
    }

    impl Default for FakeInstaller {
        fn default() -> Self {
            Self {
                calls: RefCell::new(Vec::new()),
                manifest: None,
            }
        }
    }

    impl Installer for FakeInstaller {
        fn install(&self, _owner: &InstallOwner, target: &PackageVersion) -> Result<(), String> {
            self.calls.borrow_mut().push(target.exact.clone());
            if let Some(manifest) = &self.manifest {
                fs::write(
                    manifest,
                    format!(
                        r#"{{"name":"{}","version":"{}","aigentHive":{{"productVersion":"{}"}}}}"#,
                        platform_package_name().expect("supported test platform"),
                        target.exact,
                        target.product
                    ),
                )
                .map_err(|error| error.to_string())?;
            }
            Ok(())
        }
    }

    struct FakeProjectionRefresher {
        hosts: Result<Vec<String>, String>,
        refresh: Result<(), String>,
        calls: RefCell<Vec<(PathBuf, PathBuf, Vec<String>)>>,
    }

    impl FakeProjectionRefresher {
        fn ready(hosts: &[&str]) -> Self {
            Self {
                hosts: Ok(hosts.iter().map(|host| (*host).to_owned()).collect()),
                refresh: Ok(()),
                calls: RefCell::new(Vec::new()),
            }
        }
    }

    impl ProjectionRefresher for FakeProjectionRefresher {
        fn authenticated_hosts(&self, _user_root: &Path) -> Result<Vec<String>, String> {
            self.hosts.clone()
        }

        fn refresh_and_validate(
            &self,
            executable: &Path,
            user_root: &Path,
            hosts: &[String],
        ) -> Result<(), String> {
            self.calls.borrow_mut().push((
                executable.to_path_buf(),
                user_root.to_path_buf(),
                hosts.to_vec(),
            ));
            self.refresh.clone()
        }

        fn bootstrap_and_validate(
            &self,
            executable: &Path,
            user_root: &Path,
            hosts: &[String],
        ) -> Result<(), String> {
            self.calls.borrow_mut().push((
                executable.to_path_buf(),
                user_root.to_path_buf(),
                hosts.to_vec(),
            ));
            self.refresh.clone()
        }
    }

    fn metadata(version: &str) -> FakeRegistry {
        metadata_with_channels(version, None)
    }

    fn metadata_with_channels(stable: &str, test: Option<&str>) -> FakeRegistry {
        let versions = [Some(stable), test]
            .into_iter()
            .flatten()
            .map(|version| {
                let product = version
                    .strip_suffix("-test")
                    .or_else(|| version.split_once("-test.").map(|(product, _)| product))
                    .unwrap_or(version);
                format!(r#""{version}":{{"aigentHive":{{"productVersion":"{product}"}}}}"#)
            })
            .collect::<Vec<_>>()
            .join(",");
        let test_tag = test.map_or_else(String::new, |version| format!(r#","test":"{version}""#));
        FakeRegistry(
            format!(
                r#"{{"dist-tags":{{"latest":"{stable}"{test_tag}}},"versions":{{{versions}}}}}"#
            )
            .into_bytes(),
        )
    }

    fn package(revision: u64) -> String {
        format!("{}-test.{revision}", env!("CARGO_PKG_VERSION"))
    }

    fn stable_package() -> String {
        env!("CARGO_PKG_VERSION").to_owned()
    }

    fn fake_npm_install(package_version: &str) -> (tempfile::TempDir, PathBuf) {
        let root = tempdir().expect("package root");
        let binary = root
            .path()
            .join("bin")
            .join(if cfg!(windows) { "hive.exe" } else { "hive" });
        fs::create_dir_all(binary.parent().expect("bin parent")).expect("bin");
        fs::write(&binary, b"fake hive binary").expect("binary");
        fs::write(
            root.path().join("package.json"),
            format!(
                r#"{{"name":"{}","version":"{}","aigentHive":{{"productVersion":"{}"}}}}"#,
                platform_package_name().expect("supported test platform"),
                package_version,
                env!("CARGO_PKG_VERSION")
            ),
        )
        .expect("manifest");
        (root, binary)
    }

    #[test]
    fn package_versions_order_tests_before_stable_and_then_next_product() {
        let bare = parse_package_version("0.8.0-test").expect("bare test");
        let first = parse_package_version("0.8.0-test.1").expect("first");
        let second = parse_package_version("0.8.0-test.2").expect("second");
        let stable = parse_package_version("0.8.0").expect("stable");
        let next = parse_package_version("0.8.1-test.1").expect("next");
        assert!(bare < first);
        assert!(first < second);
        assert!(second < stable);
        assert!(stable < next);
        assert!(second < next);
        assert!(parse_package_version("0.8.0-test.0").is_err());
        assert!(parse_package_version("0.8.0-test.01").is_err());
        assert!(parse_package_version("0.8.0-preview.1").is_err());
    }

    #[test]
    fn npm_owner_accepts_the_default_bare_test_package_binding() {
        let current = format!("{}-test", env!("CARGO_PKG_VERSION"));
        let (_root, binary) = fake_npm_install(&current);
        let product: SemVersion = env!("CARGO_PKG_VERSION").parse().expect("product");
        let owner = discover_owner(&binary, product).expect("npm owner");
        assert_eq!(owner.label(), "npm");
        assert_eq!(owner.package_version().exact, current);
    }

    #[test]
    fn npm_owner_accepts_legacy_test_package_binding() {
        let current = package(1);
        let (_root, binary) = fake_npm_install(&current);
        let product: SemVersion = env!("CARGO_PKG_VERSION").parse().expect("product");
        let owner = discover_owner(&binary, product).expect("npm owner");
        assert_eq!(owner.label(), "npm");
        assert_eq!(owner.package_version().exact, current);
    }

    #[test]
    fn declined_update_does_not_invoke_the_install_owner() {
        let current = package(1);
        let target = stable_package();
        let (_root, binary) = fake_npm_install(&current);
        let installer = FakeInstaller::default();
        let mut input = Cursor::new(b"n\n");
        let mut output = Vec::new();
        let outcome = update_flow(
            &binary,
            Language::En,
            &metadata(&target),
            &installer,
            &mut input,
            &mut output,
        )
        .expect("declined");
        assert_eq!(outcome, FlowOutcome::Declined);
        assert_eq!(installer.calls.borrow().len(), 0);
        assert!(String::from_utf8(output)
            .expect("output")
            .contains("no files were changed"));
    }

    /// OV170-410: `--confirm` answers before the update starts, so no question is shown.
    #[test]
    fn a_confirmed_update_shows_no_question() {
        for language in [Language::En, Language::Ko] {
            let current = package(1);
            let target = stable_package();
            let (root, binary) = fake_npm_install(&current);
            let installer = FakeInstaller {
                calls: RefCell::new(Vec::new()),
                manifest: Some(root.path().join("package.json")),
            };
            let mut output = Vec::new();
            update_flow_with_projection_channel(
                &UpdateFlowContext {
                    executable: &binary,
                    user_root: Path::new(""),
                    language,
                    turn: &turn::Turn::none(),
                },
                &metadata(&target),
                &installer,
                &NoopProjectionRefresher,
                UpdateSelection {
                    channel: UpdateChannel::Stable,
                    confirmed: true,
                },
                &mut Cursor::new(Vec::new()),
                &mut output,
                &mut output::CoreUpdate::default(),
            )
            .expect("installed");
            let shown = String::from_utf8(output).expect("output");
            assert!(!shown.contains("[y/N]"), "{shown}");
            assert!(shown.contains(&target), "{shown}");
        }
    }

    #[test]
    fn current_package_reconciles_authenticated_user_projection() {
        let current = stable_package();
        let (_root, binary) = fake_npm_install(&current);
        let installer = FakeInstaller::default();
        let mut input = Cursor::new(Vec::<u8>::new());
        let mut output = Vec::new();
        let outcome = update_flow(
            &binary,
            Language::Ko,
            &metadata(&current),
            &installer,
            &mut input,
            &mut output,
        )
        .expect("current");
        assert_eq!(outcome, FlowOutcome::Reconciled);
        assert_eq!(installer.calls.borrow().len(), 0);
        assert!(String::from_utf8(output)
            .expect("output")
            .contains("사용자 지침을 갱신·검증"));
    }

    #[test]
    fn accepted_update_invokes_owner_once_and_revalidates_exact_package() {
        let current = package(1);
        let target = stable_package();
        let (root, binary) = fake_npm_install(&current);
        let installer = FakeInstaller {
            calls: RefCell::new(Vec::new()),
            manifest: Some(root.path().join("package.json")),
        };
        let mut input = Cursor::new("예\n".as_bytes());
        let mut output = Vec::new();
        let outcome = update_flow(
            &binary,
            Language::Ko,
            &metadata(&target),
            &installer,
            &mut input,
            &mut output,
        )
        .expect("installed");
        assert_eq!(outcome, FlowOutcome::Installed);
        assert_eq!(installer.calls.borrow().as_slice(), [target]);
        assert!(String::from_utf8(output)
            .expect("output")
            .contains("갱신 완료"));
    }

    #[test]
    fn explicit_test_channel_selects_only_the_test_tag() {
        let current = package(1);
        let target = package(2);
        let stable = stable_package();
        let (root, binary) = fake_npm_install(&current);
        let installer = FakeInstaller {
            calls: RefCell::new(Vec::new()),
            manifest: Some(root.path().join("package.json")),
        };
        let mut input = Cursor::new(b"y\n");
        let mut output = Vec::new();

        let outcome = update_flow_with_projection_channel(
            &UpdateFlowContext {
                executable: &binary,
                user_root: Path::new(""),
                language: Language::En,
                turn: &turn::Turn::none(),
            },
            &metadata_with_channels(&stable, Some(&target)),
            &installer,
            &NoopProjectionRefresher,
            UpdateSelection {
                channel: UpdateChannel::Test,
                confirmed: false,
            },
            &mut input,
            &mut output,
            &mut output::CoreUpdate::default(),
        )
        .expect("test update installed");

        assert_eq!(outcome, FlowOutcome::Installed);
        assert_eq!(installer.calls.borrow().as_slice(), [target]);
        assert!(String::from_utf8(output)
            .expect("output")
            .contains(&format!("-> {}", package(2))));
    }

    #[test]
    fn explicit_test_channel_requires_a_published_test_tag() {
        let current = package(1);
        let (_root, binary) = fake_npm_install(&current);
        let installer = FakeInstaller::default();
        let mut input = Cursor::new(Vec::<u8>::new());
        let mut output = Vec::new();

        let error = update_flow_with_projection_channel(
            &UpdateFlowContext {
                executable: &binary,
                user_root: Path::new(""),
                language: Language::En,
                turn: &turn::Turn::none(),
            },
            &metadata(&stable_package()),
            &installer,
            &NoopProjectionRefresher,
            UpdateSelection {
                channel: UpdateChannel::Test,
                confirmed: false,
            },
            &mut input,
            &mut output,
            &mut output::CoreUpdate::default(),
        )
        .expect_err("missing test channel");

        assert_eq!(
            error,
            "npm registry does not publish an aigent-hive test channel"
        );
        assert_eq!(installer.calls.borrow().len(), 0);
    }

    #[test]
    fn update_arguments_require_explicit_known_values() {
        assert_eq!(
            parse_arguments(&[
                "--channel".to_owned(),
                "test".to_owned(),
                "--confirm".to_owned()
            ])
            .expect("test arguments")
            .channel,
            UpdateChannel::Test
        );
        assert!(parse_arguments(&["--channel".to_owned(), "preview".to_owned()]).is_err());
        assert!(parse_arguments(&["--user-root".to_owned(), "relative".to_owned()]).is_ok());
        assert!(parse_arguments(&["--confirm".to_owned(), "--confirm".to_owned()]).is_err());
    }

    #[test]
    fn update_input_mode_is_independent_of_software_confirmation() {
        for confirmed in [false, true] {
            for stdin in [false, true] {
                for guidance in [false, true] {
                    let parse = |flags: &[&str]| {
                        let mut args: Vec<_> = flags.iter().map(ToString::to_string).collect();
                        if confirmed {
                            args.push("--confirm".into());
                        }
                        parse_arguments(&args)
                            .unwrap()
                            .interaction
                            .resolve(stdin, guidance)
                            .unwrap()
                    };
                    assert_eq!(
                        parse(&[]),
                        if stdin && guidance {
                            InteractionMode::Terminal
                        } else {
                            InteractionMode::NonInteractive
                        }
                    );
                    assert_eq!(
                        parse(&["--interactive"]),
                        if stdin && guidance {
                            InteractionMode::Terminal
                        } else {
                            InteractionMode::NeedsInput
                        }
                    );
                    assert_eq!(
                        parse(&["--non-interactive"]),
                        InteractionMode::NonInteractive
                    );
                    assert_eq!(
                        parse(&["--output", "json"]),
                        InteractionMode::NonInteractive
                    );
                }
            }
        }
        for flags in [
            vec!["--interactive", "--non-interactive"],
            vec!["--interactive", "--output", "json"],
            vec!["--output", "text"],
            vec!["--non-interactive", "--non-interactive"],
            vec!["--output", "json", "--output", "json"],
        ] {
            assert!(
                parse_arguments(&flags.into_iter().map(str::to_owned).collect::<Vec<_>>()).is_err()
            );
        }
    }

    #[test]
    fn projection_refresh_requires_the_action_for_each_install_mode() {
        assert_eq!(
            projection_refresh_action("install", "--apply"),
            "InstallHiveUser"
        );
        assert_eq!(
            projection_refresh_action("update", "--apply"),
            "UpdateHiveUser"
        );
        assert_eq!(
            projection_refresh_action("install", "--validate"),
            "ValidateHiveUser"
        );
        assert!(projection_refresh_reported_success(
            projection_refresh_action("install", "--apply"),
            &ChildActionResult {
                action: "InstallHiveUser".to_owned(),
                status: "success".to_owned(),
                exit_code: 0,
            },
        ));
        assert!(projection_refresh_reported_success(
            projection_refresh_action("update", "--validate"),
            &ChildActionResult {
                action: "ValidateHiveUser".to_owned(),
                status: "success".to_owned(),
                exit_code: 0,
            },
        ));
        assert!(!projection_refresh_reported_success(
            projection_refresh_action("update", "--validate"),
            &ChildActionResult {
                action: "InstallHiveUser".to_owned(),
                status: "success".to_owned(),
                exit_code: 0,
            },
        ));
    }

    #[cfg(windows)]
    #[test]
    fn direct_installer_allows_the_optional_signer_fallback_but_not_bound_markers() {
        let product = env!("CARGO_PKG_VERSION");
        let package = format!("{product}-test.2");
        let installer = format!(
            "[string]$Version = \"{product}\"\n[string]$PackageVersion = \"{package}\"\n$ExpectedArchiveSha256 = \"abc\"\nif ($AuthorizedSignerThumbprint -like \"__AIGENT_HIVE_*\") {{ }}\n"
        );
        let target = parse_package_version(&package).expect("test package");
        validate_direct_installer(installer.as_bytes(), &target).expect("optional signer fallback");
        let unresolved = installer.replace(
            "$ExpectedArchiveSha256 = \"abc\"",
            "$ExpectedArchiveSha256 = \"__AIGENT_HIVE_ARCHIVE__\"",
        );
        assert!(validate_direct_installer(unresolved.as_bytes(), &target).is_err());
    }

    #[test]
    fn accepted_update_refreshes_and_validates_only_the_authenticated_saved_hosts() {
        let current = package(1);
        let target = stable_package();
        let (root, binary) = fake_npm_install(&current);
        let installer = FakeInstaller {
            calls: RefCell::new(Vec::new()),
            manifest: Some(root.path().join("package.json")),
        };
        let user_root = tempdir().expect("user root");
        let refresher = FakeProjectionRefresher::ready(&["claude", "codex"]);
        let mut input = Cursor::new(b"y\n");
        let mut output = Vec::new();

        let outcome = update_flow_with_projection(
            &UpdateFlowContext {
                executable: &binary,
                user_root: user_root.path(),
                language: Language::En,
                turn: &turn::Turn::none(),
            },
            &metadata(&target),
            &installer,
            &refresher,
            &mut input,
            &mut output,
        )
        .expect("installed and refreshed");

        assert_eq!(outcome, FlowOutcome::Installed);
        assert_eq!(installer.calls.borrow().as_slice(), [target]);
        assert_eq!(
            refresher.calls.borrow().as_slice(),
            [(
                binary.clone(),
                user_root.path().to_path_buf(),
                vec!["claude".to_owned(), "codex".to_owned()]
            )]
        );
        let text = String::from_utf8(output).expect("output");
        assert!(text.contains(
            "User projection refresh: the new version checks the saved settings after the install"
        ));
        assert!(text.contains("User guidance updated and verified for: claude, codex"));
    }

    #[test]
    fn absent_saved_projection_scope_bootstraps_selected_hosts() {
        let current = package(1);
        let target = stable_package();
        let (root, binary) = fake_npm_install(&current);
        let installer = FakeInstaller {
            calls: RefCell::new(Vec::new()),
            manifest: Some(root.path().join("package.json")),
        };
        let user_root = tempdir().expect("user root");
        let refresher = FakeProjectionRefresher::ready(&[]);
        let mut input = Cursor::new(b"y\ncodex\n");
        let mut output = Vec::new();

        update_flow_with_projection(
            &UpdateFlowContext {
                executable: &binary,
                user_root: user_root.path(),
                language: Language::En,
                turn: &turn::Turn::none(),
            },
            &metadata(&target),
            &installer,
            &refresher,
            &mut input,
            &mut output,
        )
        .expect("bootstrap update");

        assert_eq!(
            refresher.calls.borrow().as_slice(),
            [(
                binary.clone(),
                user_root.path().to_path_buf(),
                vec!["codex".to_owned()]
            )]
        );
        assert!(String::from_utf8(output)
            .expect("output")
            .contains("Select hosts to initialize"));
    }

    #[test]
    fn invalid_saved_projection_scope_never_blocks_the_binary_install() {
        let current = package(1);
        let target = stable_package();
        let (root, binary) = fake_npm_install(&current);
        let installer = FakeInstaller {
            calls: RefCell::new(Vec::new()),
            manifest: Some(root.path().join("package.json")),
        };
        let user_root = tempdir().expect("user root");
        let refresher = FakeProjectionRefresher {
            hosts: Err(
                "installed ownership manifest is malformed: .hive/install/codex.json".to_owned(),
            ),
            refresh: Ok(()),
            calls: RefCell::new(Vec::new()),
        };
        let mut input = Cursor::new(b"y\n");
        let mut output = Vec::new();

        let error = update_flow_with_projection(
            &UpdateFlowContext {
                executable: &binary,
                user_root: user_root.path(),
                language: Language::En,
                turn: &turn::Turn::none(),
            },
            &metadata(&target),
            &installer,
            &refresher,
            &mut input,
            &mut output,
        )
        .expect_err("invalid scope is reported after the install");

        assert!(error.contains("binary update completed"));
        assert!(error.contains("ownership manifest is malformed"));
        assert_eq!(installer.calls.borrow().as_slice(), [target]);
        assert_eq!(refresher.calls.borrow().len(), 0);
        assert!(String::from_utf8(output)
            .expect("prompt output")
            .contains("checks the saved settings after the install"));
    }

    /// OV170-103 A1: the live handoff never reads saved state in this (older) program, before
    /// or after the install. The new program gets the whole user update.
    struct NewProgramRefresher {
        reads: RefCell<usize>,
        completions: RefCell<usize>,
    }

    impl ProjectionRefresher for NewProgramRefresher {
        fn requires_host_selection(&self) -> bool {
            false
        }
        fn completes_in_new_program(&self) -> bool {
            true
        }
        fn authenticated_hosts(&self, _user_root: &Path) -> Result<Vec<String>, String> {
            *self.reads.borrow_mut() += 1;
            Err("installed ownership manifest is malformed".to_owned())
        }
        fn refresh_and_validate(&self, _: &Path, _: &Path, hosts: &[String]) -> Result<(), String> {
            assert_eq!(hosts.len(), 0);
            *self.completions.borrow_mut() += 1;
            Ok(())
        }
        fn bootstrap_and_validate(&self, _: &Path, _: &Path, _: &[String]) -> Result<(), String> {
            unreachable!("the new program decides about the initial setup")
        }
    }

    #[test]
    fn broken_saved_state_is_left_to_the_new_program() {
        let current = package(1);
        let target = stable_package();
        let (root, binary) = fake_npm_install(&current);
        let installer = FakeInstaller {
            calls: RefCell::new(Vec::new()),
            manifest: Some(root.path().join("package.json")),
        };
        let user_root = tempdir().expect("user root");
        let refresher = NewProgramRefresher {
            reads: RefCell::new(0),
            completions: RefCell::new(0),
        };
        let mut input = Cursor::new(b"y\n");
        let mut output = Vec::new();

        let outcome = update_flow_with_projection(
            &UpdateFlowContext {
                executable: &binary,
                user_root: user_root.path(),
                language: Language::En,
                turn: &turn::Turn::none(),
            },
            &metadata(&target),
            &installer,
            &refresher,
            &mut input,
            &mut output,
        )
        .expect("the new program finishes");

        assert_eq!(outcome, FlowOutcome::Installed);
        assert_eq!(installer.calls.borrow().as_slice(), [target]);
        assert_eq!(*refresher.reads.borrow(), 0);
        assert_eq!(*refresher.completions.borrow(), 1);
    }

    #[test]
    fn post_install_projection_refresh_failure_is_reported_without_claiming_success() {
        let current = package(1);
        let target = stable_package();
        let (root, binary) = fake_npm_install(&current);
        let installer = FakeInstaller {
            calls: RefCell::new(Vec::new()),
            manifest: Some(root.path().join("package.json")),
        };
        let user_root = tempdir().expect("user root");
        let refresher = FakeProjectionRefresher {
            hosts: Ok(vec!["codex".to_owned()]),
            refresh: Err(
                "activated Hive user projection --validate command did not report success"
                    .to_owned(),
            ),
            calls: RefCell::new(Vec::new()),
        };
        let mut input = Cursor::new(b"y\n");
        let mut output = Vec::new();

        let mut core = output::CoreUpdate::default();
        let error = update_flow_with_projection_channel(
            &UpdateFlowContext {
                executable: &binary,
                user_root: user_root.path(),
                language: Language::En,
                turn: &turn::Turn::none(),
            },
            &metadata(&target),
            &installer,
            &refresher,
            UpdateSelection {
                channel: UpdateChannel::Stable,
                confirmed: false,
            },
            &mut input,
            &mut output,
            &mut core,
        )
        .expect_err("refresh failure");

        assert_eq!(core.status, "verified");
        assert_eq!(core.to_version.as_deref(), Some(target.as_str()));
        assert!(error.contains("binary update completed"));
        assert_eq!(installer.calls.borrow().as_slice(), [target]);
        assert_eq!(refresher.calls.borrow().len(), 1);
        assert!(!String::from_utf8(output)
            .expect("prompt output")
            .contains("update complete"));
    }

    #[test]
    fn direct_owner_requires_package_version_and_matching_binary_digest() {
        let root = tempdir().expect("direct prefix");
        let binary = root
            .path()
            .join("bin")
            .join(if cfg!(windows) { "hive.exe" } else { "hive" });
        fs::create_dir_all(binary.parent().expect("bin parent")).expect("bin");
        fs::write(&binary, b"direct hive binary").expect("binary");
        let receipt = root.path().join("share/aigent-hive/install-receipt.json");
        fs::create_dir_all(receipt.parent().expect("receipt parent")).expect("share");
        fs::write(
            &receipt,
            format!(
                r#"{{"schema_version":1,"owner":"direct","product":"aigent-hive","version":"{}","package_version":"{}-test.1","artifact_sha256":"{}"}}"#,
                env!("CARGO_PKG_VERSION"),
                env!("CARGO_PKG_VERSION"),
                sha256_digest(b"direct hive binary")
            ),
        )
        .expect("receipt");
        let product: SemVersion = env!("CARGO_PKG_VERSION").parse().expect("product");
        let owner = discover_owner(&binary, product).expect("direct owner");
        assert_eq!(owner.label(), "direct");
        assert_eq!(
            owner.package_version().exact,
            format!("{}-test.1", env!("CARGO_PKG_VERSION"))
        );
        let current = format!("{}-test.1", env!("CARGO_PKG_VERSION"));
        let newer = format!("{}-test.2", env!("CARGO_PKG_VERSION"));
        for (stable, test, channel, required) in [
            (
                "0.1.0",
                Some(current.as_str()),
                UpdateChannel::Stable,
                false,
            ),
            ("0.1.0", Some(current.as_str()), UpdateChannel::Test, false),
            ("0.1.0", Some(newer.as_str()), UpdateChannel::Test, true),
            (env!("CARGO_PKG_VERSION"), None, UpdateChannel::Stable, true),
            ("1.0.0", None, UpdateChannel::Stable, false),
        ] {
            assert_eq!(
                direct_replacement_required(
                    &binary,
                    channel,
                    &metadata_with_channels(stable, test)
                )
                .unwrap(),
                required,
            );
        }
        assert!(direct_replacement_required(
            &binary,
            UpdateChannel::Stable,
            &FakeRegistry(b"invalid".to_vec())
        )
        .is_err());
    }

    /// OV170-204: npm on Windows cannot overwrite the running `hive.exe`. This fake first does
    /// what Windows npm did to the old package (`retire`), then writes the new package where
    /// the launcher (`aigent-hive/bin/hive.cjs`) looks.
    struct LockedImageNpmInstaller<F: Fn()> {
        live: PathBuf,
        retire: F,
    }

    impl<F: Fn()> Installer for LockedImageNpmInstaller<F> {
        fn install(&self, _owner: &InstallOwner, target: &PackageVersion) -> Result<(), String> {
            (self.retire)();
            write_npm_platform_package(&self.live, &target.exact);
            Ok(())
        }
    }

    fn npm_platform_folder(modules: &Path) -> PathBuf {
        let (scope, platform) = platform_package_name()
            .expect("supported test platform")
            .split_once('/')
            .expect("scoped platform package");
        modules.join(scope).join(platform)
    }

    fn write_npm_platform_package(folder: &Path, package_version: &str) -> PathBuf {
        let binary = folder
            .join("bin")
            .join(if cfg!(windows) { "hive.exe" } else { "hive" });
        fs::create_dir_all(binary.parent().expect("bin parent")).expect("bin");
        fs::write(&binary, package_version).expect("binary");
        fs::write(
            folder.join("package.json"),
            format!(
                r#"{{"name":"{}","version":"{}","aigentHive":{{"productVersion":"{}"}}}}"#,
                platform_package_name().expect("supported test platform"),
                package_version,
                env!("CARGO_PKG_VERSION")
            ),
        )
        .expect("manifest");
        binary
    }

    fn locked_image_update(
        running: &Path,
        installer: &impl Installer,
        refresher: &FakeProjectionRefresher,
    ) -> Result<FlowOutcome, String> {
        let user_root = tempdir().expect("user root");
        update_flow_with_projection(
            &UpdateFlowContext {
                executable: running,
                user_root: user_root.path(),
                language: Language::En,
                turn: &turn::Turn::none(),
            },
            &metadata(&stable_package()),
            installer,
            refresher,
            &mut Cursor::new(b"y\n"),
            &mut Vec::new(),
        )
    }

    fn assert_new_program_finished(refresher: &FakeProjectionRefresher, live: &Path) {
        let calls = refresher.calls.borrow();
        assert_eq!(
            calls.len(),
            1,
            "the new program finishes the user level once"
        );
        assert_eq!(
            calls[0].0.canonicalize().expect("handed-off program"),
            live.join("bin")
                .join(if cfg!(windows) { "hive.exe" } else { "hive" })
                .canonicalize()
                .expect("live program"),
        );
    }

    /// The 0.17.0-test.18 → test.23 Windows report: npm installed the exact package and a new
    /// `hive` ran it, but the old program checked the copy it was running from and stopped with
    /// "the install owner did not activate the exact requested package".
    #[test]
    fn npm_update_checks_the_package_the_launcher_starts_not_the_locked_old_copy() {
        let root = tempdir().expect("npm global root");
        let modules = root.path().join("node_modules");
        let running = write_npm_platform_package(&npm_platform_folder(&modules), &package(1));
        let live = npm_platform_folder(&modules.join("aigent-hive/node_modules"));
        let installer = LockedImageNpmInstaller {
            live: live.clone(),
            retire: || {},
        };
        let refresher = FakeProjectionRefresher::ready(&["codex"]);

        let outcome = locked_image_update(&running, &installer, &refresher)
            .expect("the launcher's package is the exact target");

        assert_eq!(outcome, FlowOutcome::Installed);
        let product: SemVersion = env!("CARGO_PKG_VERSION").parse().expect("product");
        assert_eq!(
            discover_owner(&running, product)
                .expect("old copy")
                .package_version()
                .exact,
            package(1),
            "the running program's own package keeps the old version"
        );
        assert_new_program_finished(&refresher, &live);
    }

    /// The running program's path follows the package npm moved aside, as `/proc/self/exe`
    /// does on Linux and a moved Windows image can. The install location is the path taken
    /// before the install.
    #[cfg(unix)]
    #[test]
    fn npm_update_checks_the_install_location_after_the_running_program_moved() {
        let root = tempdir().expect("npm global root");
        let modules = root.path().join("lib/node_modules");
        let live = npm_platform_folder(&modules.join("aigent-hive/node_modules"));
        let old_program = write_npm_platform_package(&live, &package(1));
        let running = root.path().join("image/hive");
        fs::create_dir_all(running.parent().expect("image folder")).expect("image folder");
        std::os::unix::fs::symlink(&old_program, &running).expect("running image");
        let retired = modules.join(".aigent-hive-retired");
        let moved = npm_platform_folder(&retired.join("node_modules")).join("bin/hive");
        let installer = LockedImageNpmInstaller {
            live: live.clone(),
            retire: || {
                fs::rename(modules.join("aigent-hive"), &retired).expect("retire old package");
                fs::remove_file(&running).expect("old image link");
                std::os::unix::fs::symlink(&moved, &running).expect("moved image");
            },
        };
        let refresher = FakeProjectionRefresher::ready(&["codex"]);

        let outcome = locked_image_update(&running, &installer, &refresher)
            .expect("the install location holds the exact target");

        assert_eq!(outcome, FlowOutcome::Installed);
        let product: SemVersion = env!("CARGO_PKG_VERSION").parse().expect("product");
        assert_eq!(
            discover_owner(&running, product)
                .expect("moved old program")
                .package_version()
                .exact,
            package(1),
            "the running program's own path now leads to the retired package"
        );
        assert_new_program_finished(&refresher, &live);
    }

    /// OV170-363: what `npm install -g` and the direct installer do to one install, with the
    /// moment in which no program is there. Fails when two of them overlap, as the real ones do.
    struct SharedInstall {
        root: tempfile::TempDir,
        npm: bool,
        busy: std::sync::atomic::AtomicBool,
        installs: std::sync::atomic::AtomicUsize,
    }

    impl SharedInstall {
        fn new(npm: bool) -> Self {
            let install = Self {
                root: tempdir().expect("install root"),
                npm,
                busy: std::sync::atomic::AtomicBool::new(false),
                installs: std::sync::atomic::AtomicUsize::new(0),
            };
            install.write(&package(1), env!("CARGO_PKG_VERSION"));
            install
        }

        fn folder(&self) -> PathBuf {
            if self.npm {
                npm_platform_folder(
                    &self
                        .root
                        .path()
                        .join("node_modules/aigent-hive/node_modules"),
                )
            } else {
                self.root.path().to_path_buf()
            }
        }

        fn program(&self) -> PathBuf {
            self.folder()
                .join("bin")
                .join(if cfg!(windows) { "hive.exe" } else { "hive" })
        }

        fn write(&self, version: &str, product: &str) {
            let folder = self.folder();
            fs::create_dir_all(folder.join("bin")).expect("bin");
            fs::write(self.program(), version).expect("binary");
            if self.npm {
                fs::write(
                    folder.join("package.json"),
                    format!(
                        r#"{{"name":"{}","version":"{version}","aigentHive":{{"productVersion":"{product}"}}}}"#,
                        platform_package_name().expect("supported test platform"),
                    ),
                )
                .expect("manifest");
            } else {
                fs::create_dir_all(folder.join("share/aigent-hive")).expect("share");
                fs::write(
                    folder.join("share/aigent-hive/install-receipt.json"),
                    format!(
                        r#"{{"schema_version":1,"owner":"direct","product":"aigent-hive","version":"{product}","package_version":"{version}","artifact_sha256":"{}"}}"#,
                        sha256_digest(version.as_bytes())
                    ),
                )
                .expect("receipt");
            }
        }

        fn remove(&self) {
            if self.npm {
                fs::remove_dir_all(self.root.path().join("node_modules/aigent-hive"))
                    .expect("old package");
            } else {
                fs::remove_file(self.program()).expect("old program");
            }
        }

        fn update(&self, turn: &turn::Turn, target: &str) -> Result<FlowOutcome, String> {
            let refresher = NewProgramRefresher {
                reads: RefCell::new(0),
                completions: RefCell::new(0),
            };
            turn.take()?;
            let outcome = update_flow_with_projection_channel(
                &UpdateFlowContext {
                    executable: &self.program(),
                    user_root: self.root.path(),
                    language: Language::En,
                    turn,
                },
                &metadata(target),
                &self,
                &refresher,
                UpdateSelection {
                    channel: UpdateChannel::Stable,
                    confirmed: true,
                },
                &mut Cursor::new(Vec::new()),
                &mut Vec::new(),
                &mut output::CoreUpdate::default(),
            )?;
            assert_eq!(*refresher.completions.borrow(), 1);
            assert_eq!(*refresher.reads.borrow(), 0);
            Ok(outcome)
        }

        fn turn(&self) -> turn::Turn {
            turn::Turn::new(
                launcher::turn_folder(&self.program()).as_deref(),
                Language::En,
            )
        }

        fn installs(&self) -> usize {
            self.installs.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    impl Installer for &SharedInstall {
        fn install(&self, owner: &InstallOwner, target: &PackageVersion) -> Result<(), String> {
            use std::sync::atomic::Ordering;
            assert_eq!(owner.label(), if self.npm { "npm" } else { "direct" });
            if self.busy.swap(true, Ordering::SeqCst) {
                return Err("npm install owner rejected the exact update".into());
            }
            if self.program().exists() {
                self.remove();
            }
            thread::sleep(Duration::from_millis(5));
            self.write(&target.exact, &target.product.to_string());
            self.installs.fetch_add(1, Ordering::SeqCst);
            self.busy.store(false, Ordering::SeqCst);
            Ok(())
        }
    }

    /// npm as it ends while another command has `hive.cmd` open.
    struct HeldLauncher {
        failures: RefCell<Vec<&'static str>>,
        installs: RefCell<usize>,
    }

    impl CommandRunner for HeldLauncher {
        fn qualify(&self, program: &str) -> Result<QualifiedExecutable, SensorError> {
            Ok(QualifiedExecutable::synthetic(program))
        }

        fn run(
            &self,
            _: &QualifiedExecutable,
            arguments: &[&str],
            _: Duration,
            _: usize,
        ) -> Result<CommandOutput, SensorError> {
            let failure = if arguments[0] == "install" {
                *self.installs.borrow_mut() += 1;
                self.failures.borrow_mut().pop()
            } else {
                // The download ahead of the install may fail for any reason.
                Some("npm error code ENOTCACHED")
            };
            Ok(CommandOutput {
                success: failure.is_none(),
                exit_code: Some(i32::from(failure.is_some())),
                stdout: Vec::new(),
                stderr: failure.unwrap_or_default().into(),
            })
        }
    }

    #[test]
    fn npm_runs_again_only_while_a_command_holds_its_files() {
        let held = "npm error code EBUSY\nnpm error syscall rename";
        let refused = "npm error code EPERM\nnpm error syscall mkdir";
        for (failures, installs, succeeds) in [
            (vec![], 1, true),
            (vec![held, held], 3, true),
            (vec![held; 9], 5, false),
            (vec![refused], 1, false),
            (vec!["npm error code E404"], 1, false),
        ] {
            let npm = HeldLauncher {
                failures: RefCell::new(failures),
                installs: RefCell::new(0),
            };
            let target = parse_package_version(&stable_package()).expect("target");
            assert_eq!(install_with_npm(&target, &npm).is_ok(), succeeds);
            assert_eq!(*npm.installs.borrow(), installs);
        }
    }

    #[test]
    fn overlapping_updates_install_once_and_all_succeed() {
        for npm in [true, false] {
            for updates in [2, 5] {
                for _ in 0..5 {
                    let install = SharedInstall::new(npm);
                    let start = std::sync::Barrier::new(updates);
                    let outcomes: Vec<_> = thread::scope(|scope| {
                        let running: Vec<_> = (0..updates)
                            .map(|_| {
                                scope.spawn(|| {
                                    let turn = install.turn();
                                    start.wait();
                                    install.update(&turn, &stable_package())
                                })
                            })
                            .collect();
                        running
                            .into_iter()
                            .map(|update| update.join().expect("update"))
                            .collect()
                    });
                    assert_eq!(install.installs(), 1, "{outcomes:?}");
                    let count = |wanted: FlowOutcome| {
                        outcomes
                            .iter()
                            .filter(|outcome| outcome.as_ref() == Ok(&wanted))
                            .count()
                    };
                    assert_eq!(count(FlowOutcome::Installed), 1, "{outcomes:?}");
                    assert_eq!(count(FlowOutcome::Reconciled), updates - 1, "{outcomes:?}");
                }
            }
        }
    }

    /// OV170-391: an update that gets its turn only after the other one ended never waited, so
    /// nothing tells it that another update ran. It must leave the saved state to the new
    /// program all the same; reading it here is outside the setup lock.
    #[test]
    fn an_update_that_never_saw_the_other_one_also_succeeds() {
        for npm in [true, false] {
            let install = SharedInstall::new(npm);
            let late = install.turn();
            assert_eq!(
                install.update(&install.turn(), &stable_package()),
                Ok(FlowOutcome::Installed)
            );
            assert_eq!(
                install.update(&late, &stable_package()),
                Ok(FlowOutcome::Reconciled)
            );
            assert!(!late.waited());
            assert_eq!(install.installs(), 1);
        }
    }

    #[test]
    fn a_repair_never_installs_an_older_version() {
        let install = SharedInstall::new(true);
        let folder = launcher::turn_folder(&install.program()).expect("folder");
        fs::write(folder.join(".aigent-hive-update.json"), b"{}").expect("note");
        assert_eq!(
            install.update(&install.turn(), "0.1.0"),
            Ok(FlowOutcome::Installed)
        );
        assert_eq!(
            fs::read_to_string(install.program()).expect("program"),
            package(1)
        );
    }

    /// The program that waits is the old one: it accepts the newer product another update put in
    /// its place instead of refusing a package that is not its own.
    #[test]
    fn an_older_program_accepts_the_newer_product_installed_meanwhile() {
        let own: SemVersion = env!("CARGO_PKG_VERSION").parse().expect("product");
        let newer = format!("{}.{}.0", own.major, own.minor + 1);
        for npm in [true, false] {
            let install = SharedInstall::new(npm);
            install.write(&newer, &newer);
            assert_eq!(
                install.update(&install.turn(), &newer),
                Ok(FlowOutcome::Reconciled)
            );
            assert_eq!(install.installs(), 0);
        }
    }

    #[test]
    fn the_update_after_a_killed_one_installs_the_program_again() {
        for npm in [true, false] {
            for removed in [true, false] {
                let install = SharedInstall::new(npm);
                let place = install.turn();
                let folder = launcher::turn_folder(&install.program()).expect("folder");
                // No process has this number, so the note names an update that is gone.
                fs::write(
                    folder.join(".aigent-hive-update.json"),
                    br#"{"process_id":4294967295}"#,
                )
                .expect("note");
                if removed {
                    install.remove();
                }
                assert_eq!(
                    install.update(&place, &stable_package()),
                    Ok(FlowOutcome::Installed)
                );
                drop(place);
                assert_eq!(install.installs(), 1);
                assert!(!folder.join(".aigent-hive-update.json").exists());
                let next = install.turn();
                assert_eq!(next.take(), Ok(false));
                assert!(!next.interrupted());
            }
        }
    }

    /// The program an `npx` rescue runs: a platform package of `target` in an `npx` cache.
    fn npx_cache_program(target: &str) -> (tempfile::TempDir, PathBuf) {
        let root = tempdir().expect("npx cache root");
        let (scope, platform) = platform_package_name()
            .expect("supported test platform")
            .split_once('/')
            .expect("scoped platform package");
        let package_root = root
            .path()
            .join("_npx/1a2b/node_modules")
            .join(scope)
            .join(platform);
        let binary = package_root
            .join("bin")
            .join(if cfg!(windows) { "hive.exe" } else { "hive" });
        fs::create_dir_all(binary.parent().expect("bin")).expect("bin");
        fs::write(&binary, b"npx cache hive").expect("binary");
        fs::write(
            package_root.join("package.json"),
            format!(
                r#"{{"name":"{}","version":"{target}","aigentHive":{{"productVersion":"{}"}}}}"#,
                platform_package_name().expect("supported test platform"),
                env!("CARGO_PKG_VERSION")
            ),
        )
        .expect("manifest");
        (root, binary)
    }

    /// OV170-362: a rescue names the install it replaces, not the `npx` cache it runs from.
    #[test]
    fn an_npx_rescue_of_a_direct_install_names_the_direct_owner() {
        let target = stable_package();
        let (_cache, binary) = npx_cache_program(&target);
        let prefix = tempdir().expect("direct prefix");
        let bin = prefix.path().join("bin");
        let share = prefix.path().join("share/aigent-hive");
        fs::create_dir_all(&bin).expect("bin");
        fs::create_dir_all(&share).expect("share");
        let name = if cfg!(windows) { "hive.exe" } else { "hive" };
        fs::write(bin.join(name), b"old direct hive").expect("direct program");
        fs::write(share.join("install-receipt.json"), b"{}").expect("receipt");
        rescue::TEST_PATH.with(|path| path.replace(Some(vec![bin])));
        for language in [Language::En, Language::Ko] {
            let user_root = tempdir().expect("user root");
            let mut shown = Vec::new();
            let outcome = update_flow_with_projection_channel(
                &UpdateFlowContext {
                    executable: &binary,
                    user_root: user_root.path(),
                    language,
                    turn: &turn::Turn::none(),
                },
                &metadata(&target),
                &FakeInstaller::default(),
                &FakeProjectionRefresher::ready(&["codex"]),
                UpdateSelection {
                    channel: UpdateChannel::Stable,
                    confirmed: false,
                },
                &mut Cursor::new(b"n\n".to_vec()),
                &mut shown,
                &mut output::CoreUpdate::default(),
            );
            assert_eq!(outcome, Ok(FlowOutcome::Declined));
            let shown = String::from_utf8(shown).expect("prompt is UTF-8");
            assert!(shown.contains(": direct\n"), "{shown}");
            assert!(!shown.contains("npm install"), "{shown}");
        }
        rescue::TEST_PATH.with(|path| path.replace(None));
    }

    /// OV170-405: a run that is already confirmed asks nothing, so it shows no question.
    #[test]
    fn only_an_unconfirmed_update_shows_the_question() {
        let target = stable_package();
        let (_root, binary) = npx_cache_program(&target);
        for (language, question) in [(Language::En, "Proceed?"), (Language::Ko, "진행할까요?")]
        {
            for confirmed in [false, true] {
                let user_root = tempdir().expect("user root");
                let mut shown = Vec::new();
                let _ = update_flow_with_projection_channel(
                    &UpdateFlowContext {
                        executable: &binary,
                        user_root: user_root.path(),
                        language,
                        turn: &turn::Turn::none(),
                    },
                    &metadata(&target),
                    &FakeInstaller::default(),
                    &FakeProjectionRefresher::ready(&["codex"]),
                    UpdateSelection {
                        channel: UpdateChannel::Stable,
                        confirmed,
                    },
                    &mut Cursor::new(b"n\n".to_vec()),
                    &mut shown,
                    &mut output::CoreUpdate::default(),
                );
                let shown = String::from_utf8(shown).expect("prompt is UTF-8");
                assert!(shown.contains("npm install -g aigent-hive@"), "{shown}");
                assert_eq!(shown.contains(question), !confirmed, "{shown}");
                assert_eq!(shown.contains("[y/N]"), !confirmed, "{shown}");
            }
        }
    }

    // #407 결함 13 재현
    /// The `npx` rescue installs into the global owner but then verifies the `_npx` cache
    /// program it is running, so an install that never touched the global program still
    /// reports `verified`.
    #[test]
    fn issue_407_defect_13_npx_rescue_verifies_the_global_install_not_the_cache() {
        struct UntouchedGlobalInstaller(RefCell<Vec<&'static str>>);
        impl Installer for UntouchedGlobalInstaller {
            fn install(
                &self,
                owner: &InstallOwner,
                _target: &PackageVersion,
            ) -> Result<(), String> {
                // The global install is left at its old version (or lands elsewhere).
                self.0.borrow_mut().push(owner.label());
                Ok(())
            }
        }
        let target = stable_package();
        let (_root, binary) = npx_cache_program(&target);
        assert!(rescue::in_npx_cache(&binary));
        let installer = UntouchedGlobalInstaller(RefCell::new(Vec::new()));
        let refresher = FakeProjectionRefresher::ready(&["codex"]);
        let user_root = tempdir().expect("user root");
        let mut core = output::CoreUpdate::default();
        let outcome = update_flow_with_projection_channel(
            &UpdateFlowContext {
                executable: &binary,
                user_root: user_root.path(),
                language: Language::En,
                turn: &turn::Turn::none(),
            },
            &metadata(&target),
            &installer,
            &refresher,
            UpdateSelection {
                channel: UpdateChannel::Stable,
                confirmed: true,
            },
            &mut Cursor::new(Vec::new()),
            &mut Vec::new(),
            &mut core,
        );
        assert_eq!(
            installer.0.borrow().len(),
            1,
            "the rescue owner was installed"
        );
        assert!(
            outcome.is_err() && core.status != "verified",
            "the untouched global install must not be reported as verified: {outcome:?}, status {}",
            core.status
        );
    }

    // #407 결함 13 재현
    /// The Windows locked-image decision of an `npx` rescue follows the rescue owner, not the
    /// cache program it runs from: a direct install defers a locked image, npm and an owner
    /// that could not be determined do not, and a program outside the cache keeps its own
    /// decision.
    #[test]
    fn issue_407_defect_13_npx_rescue_defers_the_locked_image_by_the_rescue_owner() {
        let expected: SemVersion = env!("CARGO_PKG_VERSION").parse().expect("product");
        let target = parse_package_version(&stable_package()).expect("target");
        let direct = InstallOwner::Direct {
            package_version: target.clone(),
            prefix: PathBuf::from("direct"),
        };
        let npm = InstallOwner::Npm {
            package_version: target.clone(),
        };
        assert!(rescue_defers_loaded_image(
            Some(&direct),
            &target,
            &expected
        ));
        assert!(!rescue_defers_loaded_image(Some(&npm), &target, &expected));
        assert!(!rescue_defers_loaded_image(None, &target, &expected));
        let other_major =
            parse_package_version(&format!("{}.0.0", expected.major + 1)).expect("other major");
        assert!(!rescue_defers_loaded_image(
            Some(&direct),
            &other_major,
            &expected
        ));
        // Not a rescue: the running program's own install decides, as before. A program
        // outside any supported layout is not a direct install.
        let root = tempdir().expect("not a rescue");
        let binary = root.path().join("hive");
        fs::write(&binary, b"loose hive").expect("binary");
        assert!(!rescue::in_npx_cache(&binary));
        assert!(!direct_replacement_required(
            &binary,
            UpdateChannel::Stable,
            &metadata(&stable_package())
        )
        .unwrap());
    }

    #[test]
    fn release_markers_are_found_in_any_quoting_but_optional_signers_may_stay() {
        assert!(unresolved_release_marker("sha='__AIGENT_HIVE_SHA256_X__'"));
        assert!(unresolved_release_marker(
            "$Version = \"__AIGENT_HIVE_PRODUCT_VERSION__\""
        ));
        assert!(unresolved_release_marker(
            "set \"V=__AIGENT_HIVE_PACKAGE_VERSION__\""
        ));
        assert!(!unresolved_release_marker(
            "team='__AIGENT_HIVE_APPLE_TEAM_ID__'"
        ));
        assert!(!unresolved_release_marker(
            "$T = \"__AIGENT_HIVE_WINDOWS_CERTIFICATE_THUMBPRINT__\""
        ));
        assert!(!unresolved_release_marker(
            "  __AIGENT_HIVE_*) authorized_team_id= ;;"
        ));
        assert!(!unresolved_release_marker(
            "if ($T -like \"__AIGENT_HIVE_*\") {"
        ));
        assert!(!unresolved_release_marker("sha='0123abcd'"));
    }

    // #407 결함 23
    #[cfg(not(windows))]
    #[test]
    fn issue_407_defect_23_unresolved_shell_sha_placeholder_is_rejected() {
        let product = env!("CARGO_PKG_VERSION");
        let target = parse_package_version(product).expect("test package");
        let installer = format!(
            "#!/bin/sh\nembedded_product_version='{product}'\nembedded_package_version='{product}'\nsha_x86_64_linux_musl='__AIGENT_HIVE_SHA256_X86_64_UNKNOWN_LINUX_MUSL__'\n"
        );
        assert!(
            validate_direct_installer(installer.as_bytes(), &target).is_err(),
            "an unresolved shell SHA-256 marker must fail before `sh` runs the installer"
        );
    }

    /// U8 (OV170-090): a finish that failed after the program was replaced never answers with
    /// the update that just failed, and a step the new program named stays as it is.
    #[test]
    fn a_failed_finish_never_recommends_the_update_that_failed() {
        let root = tempfile::tempdir().expect("root");
        let failed = crate::update_bridge::resume_command(root.path());
        let report = |next: Option<&str>, diagnostic: Option<&str>| -> completion::Report {
            serde_json::from_value(serde_json::json!({
                "action":"UpdateHiveUser","status":"conflict","exit_code":3,
                "code":"hive.user-setup-conflict","message":"Setup differs.","next_action":next,
                "data":{"diagnostic":{"original_message":diagnostic}}
            }))
            .expect("report")
        };
        let silent = report(None, None);
        let explained = report(None, Some("the disk is full"));
        let advised = report(Some("close codex"), Some("locked"));
        for status in ["verified", "unchanged"] {
            for language in [Language::Ko, Language::En] {
                for (completion, expected) in [
                    (None, "--show --output json"),
                    (Some(&silent), "--show --output json"),
                    (Some(&explained), "the disk is full"),
                    (Some(&advised), "close codex"),
                ] {
                    let core = output::CoreUpdate {
                        status,
                        ..output::CoreUpdate::default()
                    };
                    let outcome = Err("the new version could not finish".to_owned());
                    let mut result = output::finished(outcome, completion, language, &core);
                    supply_resume(&mut result, root.path(), &core);
                    let next = result.next_action.clone().expect("a next step");
                    assert!(next.contains(expected), "{next}");
                    assert_ne!(next, failed);
                    let data = result.data.as_ref().expect("data");
                    assert_eq!(data["resume_command"], next);
                    if completion.is_none() {
                        assert_eq!(next.contains("실행"), language == Language::Ko, "{next}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_waiting_cleanup_names_what_holds_it_not_the_same_command() {
        let root = tempfile::tempdir().expect("root");
        let core = output::CoreUpdate {
            status: "verified",
            ..output::CoreUpdate::default()
        };
        for (language, close) in [
            (Language::Ko, "닫은 뒤"),
            (Language::En, "close every other"),
        ] {
            let mut result = output::finished(Ok(FlowOutcome::Installed), None, language, &core);
            output::cleanup(
                &mut result,
                language,
                serde_json::json!({"state":"unverified"}),
                Some("spawn failed".into()),
            );
            supply_resume(&mut result, root.path(), &core);
            assert!(result.next_action.expect("a next step").contains(close));
            assert!(
                !result.message.contains("같은 명령") && !result.message.contains("same command")
            );
        }
    }
}
