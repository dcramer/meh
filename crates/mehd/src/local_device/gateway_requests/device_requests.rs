use crate::{
    doctor, gateway_transfer,
    local_device::LocalDevice,
    runner::{Cloud, Replay},
};
use meh_daemon_common::formatting::error_string;
use meh_link::{
    api::{TerminalAction, TerminalChunk, WorkerCommand},
    build::unpack,
    pairing::Bytes,
    rpc::{RpcResult, answer, answer_now, fine},
};
use tracing::Instrument;

impl LocalDevice {
    pub(super) async fn handle_device_command(&self, command: WorkerCommand) -> RpcResult {
        let updates = &self.0.updates;
        match command {
            WorkerCommand::KnownRepositories(known) => {
                let local_device = self.clone();
                let looking = meh_telemetry::blocking(move || local_device.known_repositories());
                answer(known, async |_| looking.await.map_err(error_string)?).await
            }
            WorkerCommand::KnownCloneFolders(known) => {
                answer(known, |_| self.clone_folders()).await
            }
            WorkerCommand::CloneTo(clone) => {
                answer(clone, |its| self.clone_to(its.folder, its.move_repos)).await
            }
            WorkerCommand::LookForNew(look) => {
                answer(look, async |its| self.look_for_new(&its.path).await).await
            }
            WorkerCommand::Checkout(checkout) => {
                answer(checkout, |its| self.use_checkout(its.project, its.path)).await
            }
            WorkerCommand::UseFolder(its) => {
                answer(its, |its| {
                    self.use_folder(its.project, its.path, its.move_repo)
                })
                .await
            }
            WorkerCommand::FindAccounts(find) => {
                answer(find, async |_| fine(self.look_for_accounts().await.into())).await
            }
            WorkerCommand::FindServers(find) => {
                answer(find, async |_| {
                    let found = self.found_servers().await?.into_iter();
                    fine(found.map(|found| found.is).collect())
                })
                .await
            }
            WorkerCommand::UseAgent(agent) => answer_now(agent, |its| {
                match (its.on, its.again) {
                    (false, _) => self.lets_go_of(its.harness),
                    (true, true) => self.tries_agent_again(its.harness),
                    (true, false) => {
                        let local_device = self.clone();
                        tokio::spawn(async move { local_device.need_agent(its.harness).await });
                    }
                }
                fine(())
            }),
            WorkerCommand::CreateSpaceFolder(create) => {
                answer(create, |its| {
                    self.create_space_folder(its.space, its.inputs)
                })
                .await
            }
            WorkerCommand::DeleteSpaceFolder(delete) => {
                answer(delete, |its| self.delete_space_folder(its.space)).await
            }
            WorkerCommand::ReadSpaceMemory(read) => {
                answer(read, |its| self.read_space_memory(its.space)).await
            }
            WorkerCommand::WriteSpaceMemory(write) => {
                answer(write, |its| {
                    self.write_space_memory(its.space, its.text, its.expected_hash)
                })
                .await
            }
            WorkerCommand::ReadSpaceFiles(read) => {
                answer(read, |its| self.read_space_files(its.space, its.path)).await
            }
            WorkerCommand::WriteSpaceFile(write) => {
                answer(write, |its| {
                    self.write_space_file(its.space, its.path, its.bytes)
                })
                .await
            }
            WorkerCommand::RemoveSpaceFile(remove) => {
                answer(remove, |its| self.remove_space_file(its.space, its.path)).await
            }
            WorkerCommand::UpdateAgent(update) => {
                answer_now(update, |its| self.0.catalog.update(its.harness))
            }
            WorkerCommand::Models(models) => answer(models, |its| self.models(its.profile)).await,
            WorkerCommand::Skills(skills) => answer(skills, |its| self.list_skills(its)).await,
            WorkerCommand::ReadGuide(read) => {
                answer(read, |its| self.read_guide(its.project)).await
            }
            WorkerCommand::ReadGuidePart(read) => {
                answer(read, |its| self.read_guide_part(its)).await
            }
            WorkerCommand::ReadGuideFile(read) => {
                answer(read, |its| self.read_guide_file(its)).await
            }
            WorkerCommand::FindProjectIcon(find) => {
                answer(find, |its| self.find_project_icon(its.project)).await
            }
            WorkerCommand::SetKey(set) => {
                answer(set, async |its| {
                    self.try_key(its.harness, its.key.0.trim()).await
                })
                .await
            }
            WorkerCommand::UseAgentPlatform(platform) => {
                answer(platform, |its| {
                    self.try_agent_platform(Cloud {
                        project: its.project,
                        location: its.location,
                    })
                })
                .await
            }
            WorkerCommand::BeginAgentSignIn(begin) => {
                answer(begin, |its| self.begin_agent_sign_in(its)).await
            }
            WorkerCommand::WhoSignedIn(who) => {
                answer(who, async |its| self.who_signed_in(its.id).await).await
            }
            WorkerCommand::CouldHost(could) => answer_now(could, |_| {
                gateway_transfer::reserve_address(self.home(), self.0.own)
            }),
            WorkerCommand::CanReach(can) => {
                answer(can, async |its| {
                    fine(meh_link::client::can_reach(&its.addresses).await)
                })
                .await
            }
            WorkerCommand::LookForUpdate(look) => {
                answer(look, async |_| {
                    let version = updates.look_now().await?;
                    fine(version.map(|version| version.to_string()))
                })
                .await
            }
            WorkerCommand::Update(update) => answer_now(update, |_| updates.now()),
            WorkerCommand::TakeBuild(take) => {
                answer_now(take, |its| updates.take_build(self.home(), its.build))
            }
            WorkerCommand::TakePart(take) => {
                answer(take, async |its| {
                    let part = match its.packed {
                        true => unpack(&its.bytes.0).map_err(error_string)?,
                        false => its.bytes.0,
                    };
                    updates.take_part(its.at, &part).await
                })
                .await
            }
            WorkerCommand::DebugReport(report) => {
                answer(report, async |_| {
                    fine(doctor::diagnose(self.home()).await.report)
                })
                .await
            }
            WorkerCommand::Diagnose(diagnose) => {
                answer(diagnose, async |_| {
                    fine(doctor::diagnose(self.home()).await)
                })
                .await
            }
            WorkerCommand::CheckExtension(check) => {
                answer(check, async |its| {
                    let local_device = self.clone();
                    let checks = async move {
                        local_device.check_extension(&its.extension, true).await;
                        local_device.extension_there(&its.extension)
                    };
                    fine(
                        tokio::spawn(checks.in_current_span())
                            .await
                            .map_err(error_string)?,
                    )
                })
                .await
            }
            WorkerCommand::Terminal(terminal) => {
                answer(terminal, |its| self.terminal(its.terminal, its.action)).await
            }
        }
    }

    pub(in crate::local_device) async fn terminal(
        &self,
        id: String,
        action: TerminalAction,
    ) -> Result<Option<TerminalChunk>, String> {
        match action {
            TerminalAction::Read => {
                let Replay { bytes, end, .. } = self
                    .0
                    .runtime
                    .replay_terminal(&id)
                    .await?
                    .ok_or("that terminal has closed")?;
                let at = end - bytes.len() as u64;
                let bytes = Bytes(bytes);
                return Ok(Some(TerminalChunk { at, bytes }));
            }
            TerminalAction::Type { bytes } => self.0.runtime.write_terminal(&id, bytes.0).await?,
            TerminalAction::Resize { rows, columns } => {
                self.0.runtime.resize_terminal(&id, rows, columns);
            }
            TerminalAction::Close => {
                self.0.runtime.close_terminal(&id);
                self.gives_up_a_sign_in(&id);
            }
        }
        Ok(None)
    }
}
