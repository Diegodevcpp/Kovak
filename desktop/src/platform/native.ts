import { invoke as transport } from '@tauri-apps/api/core'
import { listen as subscribe } from '@tauri-apps/api/event'
import type { CommandName, CommandResult, CommandArguments, NativeEvents } from './contracts'

type Transport = <T>(command: string, args?: Record<string, unknown>) => Promise<T>

export function createNativeClient(send: Transport) {
  return <K extends CommandName>(command: K, ...args: CommandArguments<K>): Promise<CommandResult<K>> =>
    send<CommandResult<K>>(command, args[0] as Record<string, unknown> | undefined)
}

export const invoke = createNativeClient(transport)

export function listen<K extends keyof NativeEvents>(
  name: K, receive: (event: { payload: NativeEvents[K] }) => void,
) {
  return subscribe<NativeEvents[K]>(name, receive)
}
