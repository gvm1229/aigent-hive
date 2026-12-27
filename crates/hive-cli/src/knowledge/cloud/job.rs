//! What one cloud command works with, and the ways it can end early (OV170-274).

use super::cost::{
    read_command, CloudCommand, CloudProvider, CommandRefusal, PlanVerdict, PROJECT_NAME,
};
use super::credential::{CredentialError, CredentialName, Secret};
use super::mongodb_access::{self, AccessStep, AddressConsent, AddressTime, Listed as OnList};
use super::official_cli::{self, CliFailure, CliSource, Listed};
use super::record::{AddressAnswer, Connection, Records};
use super::store::CloudError;
use super::world::World;
use crate::user_setup::{operational_wiki_preferences, CloudWikiPreferences, InterfaceLanguage};
use hive_wiki::WikiError;
use std::fmt::Write as _;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// One answer the user can pick. Without a command it means "do nothing".
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Choice {
    pub(super) label: String,
    pub(super) command: Option<String>,
}

/// The guides on GitHub, in the state of the published version.
const GUIDES: &str = "https://github.com/gvm1229/aigent-hive/blob/main/docs/guides/";

/// How long the look after a lost project may take.
const LOOK: Duration = Duration::from_secs(15);

/// What the official program says about a project whose database does not answer.
enum Seen {
    Gone,
    Paused,
    /// It is there, or nobody can tell, for example without internet or signed out.
    NothingNew,
}

/// The reading command for the projects of one organization. Supabase lists those of all.
pub(super) fn project_list(provider: CloudProvider, organization: &str) -> Vec<&str> {
    match provider {
        CloudProvider::Neon => vec![
            "projects",
            "list",
            "--org-id",
            organization,
            "--output",
            "json",
        ],
        CloudProvider::Mongodb => vec![
            "projects",
            "list",
            "--orgId",
            organization,
            "--output",
            "json",
        ],
        CloudProvider::Supabase => vec!["projects", "list", "--output-format", "json"],
    }
}

/// Why a command ended before its work was done.
#[derive(Debug)]
pub(super) enum Stop {
    /// Exactly one thing to do next. `next` tells the agent, `text` the user.
    Next {
        code: &'static str,
        text: String,
        next: String,
        choices: Vec<Choice>,
    },
    Failed {
        code: &'static str,
        text: String,
    },
    Local(WikiError),
}

impl From<WikiError> for Stop {
    fn from(error: WikiError) -> Self {
        Self::Local(error)
    }
}

/// The command that goes on once the user answered about an internet address.
#[derive(Clone, Copy, Debug)]
pub(super) enum AddressFor {
    Connecting,
    Sync,
}

pub(super) struct Job<'a> {
    pub(super) user_root: &'a Path,
    /// `--user-root` as given, repeated in every command Hive suggests.
    pub(super) root_option: Option<&'a str>,
    pub(super) language: InterfaceLanguage,
    pub(super) today: String,
    pub(super) records: Records,
    /// The command is `hive setup --join`, so every suggested command goes on with it.
    pub(super) join: bool,
    pub(super) world: &'a mut dyn World,
}

impl Job<'_> {
    pub(super) fn say<'b>(&self, ko: &'b str, en: &'b str) -> &'b str {
        match self.language {
            InterfaceLanguage::Ko => ko,
            InterfaceLanguage::En => en,
        }
    }

    /// A complete command to run next.
    pub(super) fn command(&self, action: &str, options: &[(&str, &str)]) -> String {
        self.with_options(format!("hive knowledge cloud {action}"), options)
    }

    /// `answer` is a service or one of the other answers of the first setup question.
    pub(super) fn join_command(&self, answer: &str, options: &[(&str, &str)]) -> String {
        let text = format!("hive setup --join {answer}");
        self.with_options(text.trim_end().to_owned(), options)
    }

    fn with_options(&self, mut text: String, options: &[(&str, &str)]) -> String {
        for (name, value) in options {
            let _ = write!(text, " {name} {value}");
        }
        if let Some(root) = self.root_option {
            let _ = write!(text, " --user-root \"{root}\"");
        }
        text
    }

    pub(super) fn connect_command(
        &self,
        provider: CloudProvider,
        options: &[(&str, &str)],
    ) -> String {
        if self.join {
            return self.join_command(provider.as_str(), options);
        }
        let mut all = vec![("--provider", provider.as_str())];
        all.extend_from_slice(options);
        self.command("connect", &all)
    }

    /// The database the settings name. Refuses while Hive keeps no Markdown knowledge here.
    pub(super) fn saved(&self) -> Result<Option<CloudWikiPreferences>, Stop> {
        let wiki = operational_wiki_preferences(self.user_root).map_err(WikiError::InvalidInput)?;
        if !wiki.enabled || wiki.backend != crate::user_setup::WikiBackend::Markdown {
            return Err(Stop::Failed {
                code: "hive.cloud-wiki-off",
                text: self
                    .say(
                        "이 컴퓨터에서 Hive 지식 저장이 꺼져 있어 클라우드에 올릴 것이 없습니다. `hive setup --scope user --section wiki`에서 켠 뒤 다시 실행하세요.",
                        "Hive keeps no knowledge on this computer, so there is nothing to sync. Turn it on with `hive setup --scope user --section wiki`, then try again.",
                    )
                    .to_owned(),
            });
        }
        Ok(wiki.cloud)
    }

    pub(super) fn key_name(&self, provider: CloudProvider, target: &str) -> CredentialName {
        CredentialName::new(self.user_root, provider.as_str(), target)
    }

    pub(super) fn run(
        &mut self,
        provider: CloudProvider,
        command: Result<CloudCommand, CommandRefusal>,
    ) -> Result<Result<Secret, CliFailure>, Stop> {
        let command = command.map_err(|refusal| self.refused(refusal))?;
        Ok(self.world.run(provider, &command, None))
    }

    /// Run a reading command. A program that cannot read is signed out, offline or was never
    /// started.
    pub(super) fn read(
        &mut self,
        provider: CloudProvider,
        arguments: &[&str],
    ) -> Result<Secret, Stop> {
        self.run(provider, read_command(provider, arguments))?
            .map_err(|failure| self.unread(provider, &failure))
    }

    /// Why the official program could not read. Only what is left over can be a missing sign-in.
    fn unread(&self, provider: CloudProvider, failure: &CliFailure) -> Stop {
        match failure {
            CliFailure::Unreachable => self.cloud_problem(provider, CloudError::Offline),
            CliFailure::NpmFolderMissing | CliFailure::Npm(_) => self.npm_problem(failure),
            _ => self.sign_in(provider),
        }
    }

    /// npm did not start the official program, so signing in would not help.
    pub(super) fn npm_problem(&self, failure: &CliFailure) -> Stop {
        let ko = self.language == InterfaceLanguage::Ko;
        let text = match failure {
            CliFailure::NpmFolderMissing if cfg!(windows) => self
                .say(
                    "공식 프로그램을 실행하는 npm이 자기 폴더를 찾지 못해 시작하지 못했습니다. 로그인 문제가 아닙니다. 새 Windows 사용자에게는 이 폴더가 아직 없을 수 있습니다. 파일 탐색기의 주소 창에 `%APPDATA%`를 넣어 열고 그 안에 `npm` 폴더를 만든 뒤 같은 명령을 다시 실행하세요. npm의 폴더를 따로 정해 두었다면 `npm config get prefix`가 알려 주는 폴더를 만드세요.",
                    "npm, which runs the official program, could not start because its own folder is missing. This is not a sign-in problem. A new Windows user may not have that folder yet. Open `%APPDATA%` in the address bar of File Explorer, create a folder named `npm` in it, then run the same command again. If you chose another folder for npm, create the one that `npm config get prefix` names.",
                )
                .to_owned(),
            CliFailure::NpmFolderMissing => self
                .say(
                    "공식 프로그램을 실행하는 npm이 자기 폴더를 찾지 못해 시작하지 못했습니다. 로그인 문제가 아닙니다. `npm config get prefix`가 알려 주는 폴더와 그 안의 `lib` 폴더를 만든 뒤 같은 명령을 다시 실행하세요.",
                    "npm, which runs the official program, could not start because its own folder is missing. This is not a sign-in problem. Create the folder that `npm config get prefix` names, with a folder `lib` in it, then run the same command again.",
                )
                .to_owned(),
            CliFailure::Npm(code) if ko => format!("npm이 공식 프로그램을 시작하지 못했습니다(npm 오류 {code}). 로그인 문제가 아닙니다. `npm -v`가 되는지 확인하고, 안 되면 Node.js를 다시 설치한 뒤 같은 명령을 다시 실행하세요."),
            _ => {
                let code = match failure {
                    CliFailure::Npm(code) => code.as_str(),
                    _ => "?",
                };
                format!("npm could not start the official program (npm error {code}). This is not a sign-in problem. Check that `npm -v` works, install Node.js again if it does not, then run the same command again.")
            }
        };
        let local = self.say(
            "이 컴퓨터의 지식은 그대로 쓸 수 있습니다.",
            "The knowledge on this computer keeps working.",
        );
        Stop::Failed {
            code: "hive.cloud-npm-problem",
            text: format!("{text} {local}"),
        }
    }

    fn look(&mut self, provider: CloudProvider, organization: &str, target: &str) -> Seen {
        let command = read_command(provider, &project_list(provider, organization));
        let command = command.map(|command| command.within(LOOK));
        let Ok(Ok(output)) = self.run(provider, command) else {
            return Seen::NothingNew;
        };
        let Some(list) = official_cli::listed_whole(&output) else {
            return Seen::NothingNew;
        };
        match list.iter().find(|project| project.id == target) {
            None => Seen::Gone,
            Some(project) if project.is_paused() => Seen::Paused,
            Some(_) => Seen::NothingNew,
        }
    }

    /// A deleted or paused project answers like a broken service, a missing internet connection
    /// or, in Neon, a wrong password. So after such an error the official program is asked what
    /// became of the project.
    pub(super) fn named(
        &mut self,
        connection: &Connection,
        target: &str,
        error: CloudError,
    ) -> CloudError {
        let unclear = matches!(
            error,
            CloudError::Service(_)
                | CloudError::Unauthorized
                | CloudError::Database
                | CloudError::InvalidResponse
                | CloudError::Paused
                | CloudError::TimedOut
                | CloudError::Offline
        );
        let organization = connection.organization.as_deref().unwrap_or_default();
        if !unclear {
            return error;
        }
        match self.look(connection.provider, organization, target) {
            Seen::Gone => CloudError::ProjectGone,
            Seen::Paused => CloudError::Paused,
            Seen::NothingNew => error,
        }
    }

    pub(super) fn read_list(
        &mut self,
        provider: CloudProvider,
        arguments: &[&str],
    ) -> Result<(Secret, Vec<Listed>), Stop> {
        let output = self.read(provider, arguments)?;
        let list = official_cli::listed(&output).ok_or_else(|| Stop::Failed {
            code: "hive.cloud-cli-unreadable",
            text: format!(
                "{} ({})",
                self.say(
                    "공식 프로그램의 목록을 읽지 못해 멈췄습니다. 클라우드에는 아무것도 만들지 않았습니다. Hive와 공식 프로그램을 최신 버전으로 갱신한 뒤 다시 실행하세요.",
                    "Hive could not read the list of the official program and stopped. It created nothing in the cloud. Update Hive and the official program, then try again.",
                ),
                provider.program()
            ),
        })?;
        Ok((output, list))
    }

    pub(super) fn refused(&self, refusal: CommandRefusal) -> Stop {
        let (code, text) = match refusal {
            CommandRefusal::NotFree(PlanVerdict::Free | PlanVerdict::Paid | PlanVerdict::Unknown) => (
                "hive.cloud-not-free",
                self.say(
                    "무료로 확인되지 않아 클라우드에 아무것도 만들지 않았습니다.",
                    "Hive created nothing in the cloud because the plan is not confirmed as free.",
                ),
            ),
            CommandRefusal::NotConfirmed => (
                "hive.cloud-not-confirmed",
                self.say(
                    "사용자의 확인이 없어 클라우드를 바꾸지 않았습니다.",
                    "Hive changed nothing in the cloud because you have not confirmed it.",
                ),
            ),
            CommandRefusal::NotListed | CommandRefusal::InvalidValue => (
                "hive.cloud-invalid-value",
                self.say(
                    "조직, 프로젝트 또는 지역의 값이 올바른 형식이 아니라 멈췄습니다. 클라우드는 바뀌지 않았습니다.",
                    "The organization, project or region has an unexpected form, so Hive stopped. Nothing changed in the cloud.",
                ),
            ),
        };
        Stop::Failed {
            code,
            text: text.to_owned(),
        }
    }

    /// The user signs in; Hive never sees the password.
    pub(super) fn sign_in(&self, provider: CloudProvider) -> Stop {
        let name = provider.name();
        let command = official_cli::sign_in_command(provider, self.world.cli(provider));
        let ko = self.language == InterfaceLanguage::Ko;
        let (text, next) = if provider == CloudProvider::Neon {
            (
                if ko {
                    format!("{name}에 로그인해야 합니다. `{command}` 명령이 보여 주는 링크를 10분 안에 열어 로그인하고 허용을 누르세요. 그다음 Hive가 이어서 진행합니다. 이미 로그인했다면 인터넷 연결을 확인하세요.")
                } else {
                    format!("Please sign in to {name}. Open the link that `{command}` shows within ten minutes, sign in and allow access. Hive goes on after that. If you are signed in already, check your internet connection.")
                },
                format!("Run `{command}`, show the user the link it prints, wait until it ends, then run the same hive command again. Never ask for a password or key."),
            )
        } else {
            (
                if ko {
                    format!("{name}에 로그인해야 합니다. 직접 연 터미널에서 `{command}` 명령을 실행하고 로그인하세요. 확인 코드는 그 터미널에만 넣고 대화에는 붙여 넣지 마세요. 끝나면 알려 주세요. 이미 로그인했다면 인터넷 연결을 확인하세요.")
                } else {
                    format!("Please sign in to {name}. Run `{command}` in a terminal you opened yourself and sign in. Enter the code only there, never in the chat. Tell the agent when you are done. If you are signed in already, check your internet connection.")
                },
                format!("Ask the user to run `{command}` in their own terminal and wait for their word, then run the same hive command again. Never ask for a password, code or key."),
            )
        };
        Stop::Next {
            code: "hive.cloud-sign-in-needed",
            text,
            next,
            choices: Vec::new(),
        }
    }

    /// Where the guide for several computers is. The screens also name the steps themselves, so
    /// nobody needs the internet to go on (OV170-282).
    pub(super) fn guide_line(&self) -> String {
        format!(
            "{}: {GUIDES}{}",
            self.say("자세한 안내", "Full guide"),
            self.say("multiple-computers.md", "multiple-computers.en.md")
        )
    }

    pub(super) fn cancel(&self) -> Choice {
        Choice {
            label: self
                .say("그만두기(바뀌는 것 없음)", "Stop here (nothing changes)")
                .to_owned(),
            command: None,
        }
    }

    /// The stored key cannot be read or used. Only a new one helps, and `connect` makes it.
    pub(super) fn key_damaged(&self, provider: CloudProvider) -> Stop {
        let name = provider.name();
        let command = self.connect_command(provider, &[]);
        let text = if self.language == InterfaceLanguage::Ko {
            format!("이 컴퓨터에 보관한 {name} 접속 정보(key)가 깨져서 쓸 수 없습니다. 멈춘 것은 클라우드와 맞추는 일뿐이고, 이 컴퓨터의 지식은 그대로 쓸 수 있습니다. `{command}`로 다시 연결하면 Hive가 접속 정보를 새로 만듭니다.")
        } else {
            format!("The {name} key stored on this computer is damaged and cannot be used. Only the sync with the cloud stopped. The knowledge on this computer keeps working. Connect again with `{command}`, and Hive makes a new key.")
        };
        let choices = vec![
            Choice {
                label: self
                    .say("다시 연결하기(권장)", "Connect again (recommended)")
                    .to_owned(),
                command: Some(command),
            },
            Choice {
                label: self
                    .say(
                        "나중에 하기(이 컴퓨터의 지식만 사용)",
                        "Later (use only the knowledge on this computer)",
                    )
                    .to_owned(),
                command: None,
            },
        ];
        question(CredentialError::Invalid.code(), text, choices)
    }

    pub(super) fn key_problem(&self, provider: CloudProvider, error: CredentialError) -> Stop {
        let text = match error {
            CredentialError::Unavailable => self.say(
                "이 컴퓨터의 비밀번호 보관소를 쓸 수 없어 멈췄습니다. 화면에 로그인한 세션에서 다시 실행하세요.",
                "Hive cannot use the credential store of this computer. Try again from a session that is signed in on the screen.",
            ),
            CredentialError::Refused => self.say(
                "이 컴퓨터의 비밀번호 보관소가 잠겨 있거나 요청을 거부했습니다. 잠금을 풀고 다시 실행하세요.",
                "The credential store of this computer is locked or refused. Unlock it, then try again.",
            ),
            CredentialError::Invalid => return self.key_damaged(provider),
        };
        Stop::Failed {
            code: error.code(),
            text: text.to_owned(),
        }
    }

    /// A failed cloud call in words the user can act on.
    pub(super) fn cloud_problem(&self, provider: CloudProvider, error: CloudError) -> Stop {
        let ko = self.language == InterfaceLanguage::Ko;
        let name = provider.name();
        let why = match (error, ko) {
            (CloudError::Unauthorized, true) => format!("{name}이(가) 이 컴퓨터의 접속 정보를 받지 않습니다. 다른 컴퓨터에서 이 컴퓨터를 뺐거나 key를 바꿨을 수 있고, 프로젝트가 삭제되었을 수도 있습니다. 계속 쓰려면 `{}`로 다시 연결하세요.", self.connect_command(provider, &[])),
            (CloudError::Unauthorized, false) => format!("{name} does not accept the key of this computer. Another computer may have removed this one or replaced the key, or the project was deleted. To go on using it, connect again with `{}`.", self.connect_command(provider, &[])),
            (CloudError::RateLimited(Some(seconds)), true) => format!("{name}에 요청이 몰렸습니다. {seconds}초 뒤에 다시 실행하세요."),
            (CloudError::RateLimited(Some(seconds)), false) => format!("{name} got too many requests. Try again in {seconds} seconds."),
            (CloudError::RateLimited(None), true) => format!("{name}에 요청이 몰렸습니다. 잠시 뒤에 다시 실행하세요."),
            (CloudError::RateLimited(None), false) => format!("{name} got too many requests. Try again a little later."),
            (CloudError::Paused, true) if provider == CloudProvider::Neon => format!("{name} 프로젝트의 데이터베이스가 꺼져 있습니다. {name} 웹 화면에서 `{PROJECT_NAME}`의 데이터베이스(compute)를 다시 켠 뒤 실행하세요."),
            (CloudError::Paused, false) if provider == CloudProvider::Neon => format!("The database of the {name} project is turned off. Turn the compute of `{PROJECT_NAME}` on again on the {name} website, then try again."),
            (CloudError::Paused, true) => format!("{name} 프로젝트가 오래 쓰이지 않아 멈춰 있거나 삭제되었습니다. {name} 웹 화면에서 `{PROJECT_NAME}`을 다시 켠 뒤 실행하세요."),
            (CloudError::Paused, false) => format!("The {name} project is paused because it was not used for a while, or it was deleted. Resume `{PROJECT_NAME}` on the {name} website, then try again."),
            (CloudError::ProjectGone, true) => format!("이 컴퓨터가 쓰던 {name} 프로젝트가 지금 로그인한 계정에 없습니다. 프로젝트가 삭제되었거나 다른 계정으로 로그인한 상태입니다. 다른 계정이라면 원래 계정으로 로그인한 뒤 다시 실행하세요. 삭제했다면 `{}`로 새 프로젝트에 연결하세요. 이 컴퓨터의 지식을 다시 올립니다.", self.connect_command(provider, &[])),
            (CloudError::ProjectGone, false) => format!("The {name} project of this computer is not in the account you are signed in to. It was deleted, or you are signed in to another account. If it is another account, sign in to the first one and try again. If it was deleted, connect to a new project with `{}`. Hive then sends the knowledge of this computer again.", self.connect_command(provider, &[])),
            (CloudError::Restricted, true) => format!("{name} 무료 한도를 다 써서 접속이 제한되었습니다. 돈은 청구되지 않습니다. 한도가 새로 시작될 때까지 기다리거나 지식을 정리하세요."),
            (CloudError::Restricted, false) => format!("The free limit of {name} is used up, so access is restricted. Nothing is billed. Wait until the limit starts again, or tidy up your knowledge."),
            (CloudError::Service(status), true) => format!("{name}에서 오류({status})를 보냈습니다. 잠시 뒤에 다시 실행하세요. 계속되면 {name} 웹 화면에서 `{PROJECT_NAME}` 프로젝트가 남아 있는지 확인하세요."),
            (CloudError::Service(status), false) => format!("{name} answered with error {status}. Try again a little later. If it goes on, check on the {name} website that the project `{PROJECT_NAME}` still exists."),
            (CloudError::Database | CloudError::InvalidResponse, true) => format!("{name}의 답을 처리하지 못했습니다. 잠시 뒤에 다시 실행하고, 계속되면 Hive를 갱신하세요."),
            (CloudError::Database | CloudError::InvalidResponse, false) => format!("Hive could not use the answer of {name}. Try again later, and update Hive if it goes on."),
            (CloudError::TimedOut | CloudError::Offline, true) => format!("{name}에 연결하지 못했습니다. 인터넷 연결을 확인하고 다시 실행하세요. 인터넷이 되는데도 계속되면 {name} 웹 화면에서 `{PROJECT_NAME}` 프로젝트가 남아 있는지 확인하세요."),
            (CloudError::TimedOut | CloudError::Offline, false) => format!("Hive could not reach {name}. Check your internet connection, then try again. If the internet works and this goes on, check on the {name} website that the project `{PROJECT_NAME}` still exists."),
            (CloudError::Untrusted | CloudError::Redirected, true) => format!("연결한 서버가 진짜 {name}인지 확인되지 않아 멈췄습니다. 회사나 공용 인터넷이라면 다른 인터넷에서 다시 실행하세요."),
            (CloudError::Untrusted | CloudError::Redirected, false) => format!("Hive could not confirm that the server is really {name} and stopped. On a company or public network, try another network."),
            (CloudError::TooLarge, true) => format!("파일 하나가 {name}에 올릴 수 있는 크기보다 큽니다."),
            (CloudError::TooLarge, false) => format!("One file is larger than {name} accepts."),
            (CloudError::NotInstalled, true) => format!("{name} 프로젝트에 Hive 표가 없습니다. `hive knowledge cloud disconnect` 뒤 다시 연결하세요."),
            (CloudError::NotInstalled, false) => format!("The {name} project holds no Hive tables. Run `hive knowledge cloud disconnect`, then connect again."),
            (CloudError::UpdateRequired, true) => "다른 컴퓨터의 새 Hive가 만든 형식이라 이 Hive로는 맞출 수 없습니다. `hive update`로 갱신하세요.".to_owned(),
            (CloudError::UpdateRequired, false) => "A newer Hive on another computer changed the format. Update this one with `hive update`.".to_owned(),
            (CloudError::InvalidTarget, true) => format!("{name} 프로젝트의 주소가 올바르지 않습니다. 다시 연결하세요."),
            (CloudError::InvalidTarget, false) => format!("The address of the {name} project is not valid. Connect again."),
            (CloudError::AddressNotAllowed, true) => format!("{name}이(가) 지금 장소의 접속을 받지 않습니다. 방금 허용했다면 1분 뒤에 다시 실행하세요."),
            (CloudError::AddressNotAllowed, false) => format!("{name} does not accept connections from this place. If you just allowed it, try again in a minute."),
            (CloudError::ProgramMissing | CloudError::ProgramChanged | CloudError::ProgramFailed, true) => "MongoDB에 필요한 별도 프로그램을 준비하지 못했습니다. 인터넷 연결을 확인하고 다시 실행하세요.".to_owned(),
            (CloudError::ProgramMissing | CloudError::ProgramChanged | CloudError::ProgramFailed, false) => "Hive could not prepare the separate program MongoDB needs. Check your internet connection, then try again.".to_owned(),
            (CloudError::ProgramUnavailable, true) => "이 Hive에는 MongoDB용 별도 프로그램이 없습니다. 정식으로 내려받은 Hive를 쓰거나 Neon을 고르세요.".to_owned(),
            (CloudError::ProgramUnavailable, false) => "This Hive comes without the separate MongoDB program. Use a released Hive, or choose Neon.".to_owned(),
        };
        let local = self.say(
            "이 컴퓨터의 지식은 그대로 쓸 수 있습니다.",
            "The knowledge on this computer keeps working.",
        );
        Stop::Failed {
            code: error.code(),
            text: format!("{why} {local}"),
        }
    }

    /// Put the present internet address on Atlas' list when the user agreed. `true` when it was
    /// added now, `false` when it was there already. The user has seen the notice about the
    /// address service: on the confirmation screen, or in the question of an earlier run.
    pub(super) fn allow_address(
        &mut self,
        project: &str,
        answer: Option<AddressAnswer>,
        action: AddressFor,
    ) -> Result<bool, Stop> {
        let provider = CloudProvider::Mongodb;
        let address = self
            .world
            .public_address()
            .map_err(|error| self.cloud_problem(provider, error))?;
        let list = self.run(
            provider,
            read_command(
                provider,
                &[
                    "accessLists",
                    "list",
                    "--projectId",
                    project,
                    "--output",
                    "json",
                ],
            ),
        )?;
        let on_list = list.map_or(OnList::Unknown, |output| {
            mongodb_access::listed(output.expose(), address)
        });
        let (consent, time) = match answer {
            Some(AddressAnswer::Always) => (AddressConsent::WheneverItChanges, AddressTime::Stays),
            Some(AddressAnswer::ThisPlace) => (AddressConsent::ThisAddress, AddressTime::Stays),
            Some(AddressAnswer::SevenDays) => {
                let now_unix = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .ok()
                    .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
                    .unwrap_or_default();
                (
                    AddressConsent::ThisAddress,
                    AddressTime::SevenDays { now_unix },
                )
            }
            None => (AddressConsent::None, AddressTime::Stays),
        };
        let step = mongodb_access::next_step(project, address, on_list, consent, time)
            .map_err(|refusal| self.refused(refusal))?;
        let notice = mongodb_access::access_notice(&step, address, self.language);
        match step {
            AccessStep::AlreadyListed => Ok(false),
            AccessStep::Register(command) => self
                .world
                .run(provider, &command, None)
                .map(|_| true)
                .map_err(|_| self.sign_in(provider)),
            AccessStep::SignIn => {
                let Stop::Next {
                    code,
                    text,
                    next,
                    choices,
                } = self.sign_in(provider)
                else {
                    unreachable!("signing in is always a next step")
                };
                Err(Stop::Next {
                    code,
                    text: format!("{notice}\n{text}"),
                    next,
                    choices,
                })
            }
            AccessStep::Ask => {
                let choice = |label: &str, value: &str| Choice {
                    label: label.to_owned(),
                    command: Some(match action {
                        AddressFor::Connecting => {
                            self.connect_command(provider, &[("--address", value)])
                        }
                        AddressFor::Sync => self.command("sync", &[("--address", value)]),
                    }),
                };
                let choices = vec![
                    choice(
                        self.say(
                            "계속 쓸 장소라서 등록(권장)",
                            "Add it, I stay at this place (recommended)",
                        ),
                        "this-place",
                    ),
                    choice(
                        self.say("7일 뒤 지워지게 등록", "Add it for 7 days"),
                        "seven-days",
                    ),
                    choice(
                        self.say(
                            "앞으로 주소가 바뀌면 Hive가 알아서 등록",
                            "Let Hive add the address whenever it changes",
                        ),
                        "always",
                    ),
                    self.cancel(),
                ];
                Err(question("hive.cloud-address-question", notice, choices))
            }
        }
    }

    /// How to get the official program.
    pub(super) fn install_cli(&self, provider: CloudProvider) -> Stop {
        const ATLAS_PAGE: &str =
            "https://www.mongodb.com/docs/atlas/cli/current/install-atlas-cli/";
        const NODE_PAGE: &str = "https://nodejs.org/en/download";
        debug_assert_eq!(self.world.cli(provider), CliSource::Missing);
        let name = provider.name();
        let (command, page) = match (provider, std::env::consts::OS) {
            (CloudProvider::Mongodb, "windows") => (
                Some("winget install --id MongoDB.MongoDBAtlasCLI --exact"),
                ATLAS_PAGE,
            ),
            (CloudProvider::Mongodb, "macos") => (Some("brew install mongodb-atlas"), ATLAS_PAGE),
            (CloudProvider::Mongodb, _) => (None, ATLAS_PAGE),
            (_, "windows") => (
                Some("winget install --id OpenJS.NodeJS.LTS --exact"),
                NODE_PAGE,
            ),
            (_, "macos") => (Some("brew install node"), NODE_PAGE),
            _ => (None, NODE_PAGE),
        };
        let ko = self.language == InterfaceLanguage::Ko;
        let what = match (provider, ko) {
            (CloudProvider::Mongodb, true) => {
                "MongoDB의 공식 프로그램 `atlas`가 없습니다.".to_owned()
            }
            (CloudProvider::Mongodb, false) => {
                "MongoDB's official program `atlas` is missing.".to_owned()
            }
            (_, true) => format!("{name}의 공식 프로그램을 실행하려면 Node.js가 필요합니다."),
            (_, false) => format!("Node.js is needed to run the official program of {name}."),
        };
        let ask = if ko {
            format!("{what} 무료 프로그램이며, 설치한 뒤 터미널을 새로 열어 다시 연결합니다. 공식 안내: {page}")
        } else {
            format!("{what} It is free. After installing it, open a new terminal and connect again. Official guide: {page}")
        };
        let mut choices = Vec::new();
        if let Some(command) = command {
            choices.push(Choice {
                label: format!(
                    "{}: {command}",
                    self.say(
                        "이 명령으로 설치(권장)",
                        "Install it with this command (recommended)"
                    )
                ),
                command: Some(command.to_owned()),
            });
        }
        choices.push(Choice {
            label: self
                .say(
                    "공식 안내를 보고 직접 설치",
                    "I install it myself from the official guide",
                )
                .to_owned(),
            command: None,
        });
        choices.push(self.cancel());
        question("hive.cloud-cli-missing", ask, choices)
    }
}

/// One choice question for the user.
pub(super) fn question(code: &'static str, text: String, choices: Vec<Choice>) -> Stop {
    Stop::Next {
        code,
        text,
        next: "Ask the user this question with `data.choices` as the options, then run the command of the chosen one. A choice without a command changes nothing.".to_owned(),
        choices,
    }
}
