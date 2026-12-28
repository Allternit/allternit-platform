
import { ExecCommand, RunCommand } from "@/cli/commands/run"
import { GenerateCommand } from "@/cli/commands/generate"
import { ApiKeysCommand } from "@/cli/commands/api-keys"
import { ConnectCommand } from "@/cli/commands/connect"
import { SkillsCommand } from "@/cli/commands/skills"
import { UpgradeCommand } from "@/cli/commands/upgrade"
import { UninstallCommand } from "@/cli/commands/uninstall"
import { ModelsCommand } from "@/cli/commands/models"
import { StudioCommand } from "@/cli/commands/studio"
import { HardwareCommand } from "@/cli/commands/hardware"
import { ServeCommand } from "@/cli/commands/serve"
import { PairCommand, LoginCommand } from "@/cli/commands/pair"
import { ComputersCommand, LiveCommand } from "@/cli/commands/computers"
import { CompanyCommand } from "@/cli/commands/company"
import { ControlCommand } from "@/cli/commands/control"
import { KernelCommand } from "@/cli/commands/kernel"
import { StartCommand } from "@/cli/commands/start"
import { SpawnCommand } from "@/cli/commands/factory/spawn"
import { SpacesCommand } from "@/cli/commands/spaces"
import { TrashCommand } from "@/cli/commands/trash"
import { DeliveryCommand } from "@/cli/commands/delivery"
import { FilesCommand } from "@/cli/commands/files"
import { SpeechCommand } from "@/cli/commands/speech"
import { InterpretCommand } from "@/cli/commands/interpret"
import { MeetingsCommand } from "@/cli/commands/meetings"
import { SleepCommand } from "@/cli/commands/sleep"
import { PhoneCommand } from "@/cli/commands/phone"
import { DeviceCommand } from "@/cli/commands/device"
import { TeleportCommand } from "@/cli/commands/teleport"
import { DebugCommand } from "@/cli/commands/debug"
import { StatsCommand } from "@/cli/commands/stats"
import { McpCommand } from "@/cli/commands/mcp"
import { GithubCommand } from "@/cli/commands/github"
import { ExportCommand } from "@/cli/commands/export"
import { ImportCommand } from "@/cli/commands/import"
import { AttachCommand } from "@/cli/ui/ink-app/attach"
import { TuiThreadCommand } from "@/cli/ui/ink-app/thread"
import { AcpCommand } from "@/cli/commands/acp"
import { WebCommand } from "@/cli/commands/web"
import { PrCommand } from "@/cli/commands/pr"
import { SessionCommand } from "@/cli/commands/session"
import { EvalCommand } from "@/cli/commands/eval"
import { DbCommand } from "@/cli/commands/db"
import { PluginCommand } from "@/cli/commands/plugin"
import { InitCommand } from "@/cli/commands/init"
import { DoctorCommand } from "@/cli/commands/doctor"
import { VerificationCommand } from "@/cli/commands/verification"
import { FabricWorkerCommand } from "@/cli/commands/fabric-worker"
import { WorkerCommand } from "@/cli/commands/worker"
import { RuntimeCommand } from "@/cli/commands/runtime"
import { ProviderCommand } from "@/cli/commands/provider"
import { AllternitCommand } from "@/cli/commands/allternit"
import { BrainCommand } from "@/cli/commands/brain"
import { MemoryCommand } from "@/cli/commands/memory"
import { KnowledgeCommand } from "@/cli/commands/knowledge"
import { ProductsCommand } from "@/cli/commands/products"
import { HtmlArtifactCommand } from "@/cli/commands/html-artifact"
import { ArtifactCommand } from "@/cli/commands/artifact"
import { PdfCommand } from "@/cli/commands/pdf"
import { ProgramsCommand } from "@/cli/commands/programs"
import { OrgCommand } from "@/cli/commands/org"
import { UsageCommand } from "@/cli/commands/usage"
import { LabsCommand } from "@/cli/commands/labs"
import { HookCommand } from "@/cli/commands/hook"
import { TeamMcpCommand } from "@/cli/commands/team-mcp"
import { DriverCommand } from "@/cli/commands/driver"
import { UdemyCommand } from "@/cli/commands/udemy"
import { VaultCommand } from "@/cli/commands/vault"
import { CodemapCommand } from "@/cli/commands/codemap"
import { StatusCommand } from "@/cli/commands/status"
import { AuthCommand } from "@/cli/commands/auth"
import { AccountsCommand } from "@/cli/commands/accounts"
import { ConfigCommand } from "@/cli/commands/config"
import { ProfileCommand } from "@/cli/commands/profile"
import { PermissionProfileCommand } from "@/cli/commands/permission-profile"
import { RemoteCommand } from "@/cli/commands/remote"
import { CronLegacyStartCommand } from "@/cli/commands/cron"
import { BotPauseAliasCommand } from "@/cli/commands/bot"
import { AgentsCommand } from "@/cli/commands/factory/agents"
import { TeamCommand } from "@/cli/commands/team"
import { RoomCommand } from "@/cli/commands/room"
import { OrchestrationCommand } from "@/cli/commands/factory/orchestration"
import { WorkflowsCommand } from "@/cli/commands/factory/workflows"
import { WorkspaceCommand } from "@/cli/commands/factory/workspace"
import { BoardCommand, SwarmCommand } from "@/cli/commands/factory/swarm"
import { MissionCommand } from "@/cli/commands/mission"
import { InboxCommand } from "@/cli/commands/inbox"
import { MailCommand } from "@/cli/commands/mail-access"
import { AutomationsCommand } from "@/cli/commands/automations"
import { ChannelCardCommand } from "@/cli/commands/channel-card"
import { AppCommand } from "@/cli/commands/app"
import { SaveCommand } from "@/cli/commands/save"
import { ShareCommand } from "@/cli/commands/share"
import { DoCommand } from "@/cli/commands/do"

/**
 * Structural shape shared by every module in the registry. Deliberately
 * narrower than yargs CommandModule (whose generic handler typing rejects
 * modules with strongly-typed handlers under strict contravariance) — main.ts
 * is the only consumer that hands these to yargs, and it validates at runtime.
 */
export interface RegisteredCommand {
  command?: string | readonly string[]
  describe?: string | false
}

/**
 * The single source of truth for the gizzi command tree. `main.ts` spreads
 * this into the root yargs instance and the completions generator derives
 * its output from it, so `gizzi --help` and `gizzi completions <shell>` can
 * never drift apart.
 *
 * The `completions` command itself is registered separately by main.ts so
 * this module stays dependency-cycle-free.
 */
export const COMMANDS: RegisteredCommand[] = [
  // The four Allternit Factory parts (SPEC §7). Gizzi's older agent-control
  // commands (agent, agent-hub, runtime, bot, thread, mail, ac, cron,
  // cowork, cowork-team) are folded in under these. `gizzi mail` is now only
  // the account access command below.
  AgentsCommand,
  TeamCommand,
  RoomCommand,
  OrchestrationCommand,
  WorkflowsCommand,
  WorkspaceCommand,
  // Swarms over the Factory: start, watch, wait, land.
  SwarmCommand,
  BoardCommand,
  // Missions: a long goal planned into milestones, each run as a swarm, validated and landed.
  MissionCommand,
  // Inbox: what needs you; a person approves or denies here, never the model.
  InboxCommand,
  // Mail and calendar accounts: what agents may do with each; a terminal only lowers it.
  MailCommand,
  // Automation Tasks. Not `workspace tasks` (the Factory queue), not `workflows` (Factory plans).
  AutomationsCommand,
  ChannelCardCommand,
  // Apps from artifacts and share links (Apps + MCP 2026).
  AppCommand,
  SaveCommand,
  ShareCommand,
  // Island bar: run one tool from an app with review and owner approval.
  DoCommand,
  AcpCommand,
  McpCommand,
  TuiThreadCommand,
  AttachCommand,
  RunCommand,
  ExecCommand,
  GenerateCommand,
  ApiKeysCommand,
  DebugCommand,
  ConnectCommand,
  SkillsCommand,
  UpgradeCommand,
  UninstallCommand,
  ServeCommand,
  PairCommand,
  ComputersCommand,
  // The company set up in Office on the web or phone.
  CompanyCommand,
  // Allternit Live (live_run.v1): status, stop, approve, here.
  LiveCommand,
  ControlCommand,
  KernelCommand,
  StartCommand,
  SpawnCommand,
  // Files drive: your computers' files (ls, put, share, mount …), contracts/files-drive.
  FilesCommand,
  DeliveryCommand,
  TrashCommand,
  SpacesCommand,
  MeetingsCommand,
  SpeechCommand,
  InterpretCommand,
  SleepCommand,
  PhoneCommand,
  DeviceCommand,
  TeleportCommand,
  LoginCommand,
  WebCommand,
  ModelsCommand,
  StudioCommand,
  HardwareCommand,
  StatsCommand,
  StatusCommand,
  ExportCommand,
  ImportCommand,
  GithubCommand,
  PrCommand,
  SessionCommand,
  EvalCommand,
  DbCommand,
  PluginCommand,
  InitCommand,
  DoctorCommand,
  VerificationCommand,
  FabricWorkerCommand,
  // Self-hosted Agents Server: sandbox worker, and server profiles (`runtime register --self-hosted`, `runtime status`).
  WorkerCommand,
  RuntimeCommand,
  ProviderCommand,
  AllternitCommand,
  BrainCommand,
  MemoryCommand,
  KnowledgeCommand,
  HtmlArtifactCommand,
  ArtifactCommand,
  PdfCommand,
  ProgramsCommand,
  OrgCommand,
  UsageCommand,
  ProductsCommand,
  LabsCommand,
  UdemyCommand,
  VaultCommand,
  CodemapCommand,
  AuthCommand,
  AccountsCommand,
  ConfigCommand,
  ProfileCommand,
  PermissionProfileCommand,
  RemoteCommand,
  HookCommand,
  TeamMcpCommand,
  DriverCommand,
  // Hidden: installed cron supervisors still exec `gizzi cron start`.
  CronLegacyStartCommand,
  // Hidden short form: `gizzi bot pause|resume`.
  BotPauseAliasCommand,
]
