import type {
  Bindings, BindingsPayload, Bootstrap, Config, Hardware, LogLine, Package,
  Paths, ProcessKind, ProcessStatus, RuntimeProgress, SaveSource, SetupCheck,
  UpdateInfo, UpdateProgress, Values,
} from '../types'
import type { ModList } from '../domain/mods'

type Request<Args, Result> = { args: Args; result: Result }
type BindingPaths = { gameDir: string; bindingsPath: string }
type RuntimeTarget = { kovakExe: string }

/** The application's native boundary. Views cannot select arbitrary commands or
 * supply a result type that disagrees with the command they are invoking. */
export interface NativeCommands {
  bootstrap: Request<undefined, Bootstrap>
  hardware_info: Request<undefined, Hardware>
  check_path: Request<{ key: keyof Paths | 'mfgUnlocker'; path: string }, void>
  save_config: Request<{ config: Config }, void>
  load_settings: Request<{ dataDir: string }, Values>
  save_settings: Request<{ dataDir: string; changes: Values }, Values>
  load_bindings: Request<BindingPaths, BindingsPayload>
  save_bindings: Request<BindingPaths & { bindings: Bindings }, BindingsPayload>
  reset_bindings: Request<BindingPaths, BindingsPayload>
  start_process: Request<{ config: Config; kind: ProcessKind; changes: Values }, void>
  stop_process: Request<undefined, void>
  runtime_status: Request<RuntimeTarget, Package[]>
  install_runtimes: Request<RuntimeTarget & { id: string }, Package[]>
  import_runtime: Request<RuntimeTarget & { id: string; files: string[] }, Package[]>
  find_saves: Request<{ dataDir: string; extra: string | null }, (SaveSource & { chosen: boolean })[]>
  import_saves: Request<{ source: string; dataDir: string }, string>
  pc_checks: Request<{ config: Config; console: string; texture: string }, SetupCheck[]>
  pc_fix: Request<{ config: Config; id: string }, string>
  open_link: Request<{ name: string }, void>
  open_logs: Request<undefined, void>
  open_cache: Request<{ path: string }, void>
  list_mods: Request<{ config: Config }, ModList>
  check_mods_dir: Request<{ config: Config; path: string }, string>
  toggle_mod: Request<{ config: Config; path: string; enabled: boolean }, string>
  toggle_vise: Request<{ config: Config; enabled: boolean }, void>
  toggle_vise_item: Request<{ config: Config; kind: string; name: string; enabled: boolean }, void>
  open_mods_folder: Request<{ config: Config; kind: string }, void>
  check_update: Request<undefined, UpdateInfo>
  previous_releases: Request<undefined, UpdateInfo[]>
  install_update: Request<RuntimeTarget & { version: string | null }, UpdateInfo>
}

export interface NativeEvents {
  'process-status': ProcessStatus
  'process-log': LogLine[]
  'runtime-progress': RuntimeProgress
  'update-progress': UpdateProgress
}

export type CommandName = keyof NativeCommands
export type CommandResult<K extends CommandName> = NativeCommands[K]['result']
export type CommandArguments<K extends CommandName> = NativeCommands[K]['args'] extends undefined
  ? [args?: undefined] : [args: NativeCommands[K]['args']]
