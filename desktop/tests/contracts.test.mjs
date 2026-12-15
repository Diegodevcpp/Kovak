import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import ts from 'typescript'

test('every desktop command has exactly one registered native endpoint', () => {
  const contract = ts.createSourceFile('contracts.ts', readFileSync(new URL('../src/platform/contracts.ts', import.meta.url), 'utf8'), ts.ScriptTarget.Latest, true)
  const commands = contract.statements.find(node => ts.isInterfaceDeclaration(node) && node.name.text === 'NativeCommands')
  assert.ok(commands)
  const expected = commands.members.map(member => member.name.getText(contract)).sort()
  const entry = readFileSync(new URL('../src-tauri/src/main.rs', import.meta.url), 'utf8')
  const handler = entry.slice(entry.indexOf('tauri::generate_handler![')).split('])')[0]
  const registered = [...handler.matchAll(/application::commands::\w+::(\w+)/g)].map(match => match[1]).sort()
  assert.equal(new Set(registered).size, registered.length, 'duplicate native routes')
  assert.deepEqual(registered, expected, 'frontend and native command contracts drifted')
})
