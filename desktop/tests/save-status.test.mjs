import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import { runInNewContext } from 'node:vm'
import ts from 'typescript'
const main = ts.createSourceFile('main.ts', readFileSync(new URL('../src/main.ts', import.meta.url), 'utf8'), ts.ScriptTarget.Latest)
const names = ['updateSyncPill', 'reportSaveFailure', 'saveConfig', 'flushSettingWrites']
const handlers = main.statements.filter(node => ts.isFunctionDeclaration(node) && names.includes(node.name?.text))
assert.equal(handlers.length, names.length)
const source = ts.transpileModule(handlers.map(node => node.getText(main)).join('\n'), {compilerOptions: {target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.None}}).outputText

test('save failures remain visible until the corresponding write succeeds', async () => {
  const pill = { innerHTML: '', classList: {add() {}, remove() {}, toggle() {}} }
  const state = {
    config: {paths: {dataDir: 'game', cacheDir: 'cache'}}, configQueue: Promise.resolve(), settingsQueue: Promise.resolve(),
    savingCount: 0, saveFlashText: '', saveFailures: new Set(), lastSaveFailure: undefined,
    settingsRequest: 0, pendingSettingWrites: {}, settingFlushTimer: undefined, values: {},
    window: {clearTimeout() {}}, el: () => pill, tx: String, esc: String, t: String, structuredClone,
    setNotice() {}, flashSaved() {}, refreshSettings() {},
    invoke: async command => { if (state.reject === command) throw new Error('disk error'); return {} },
  }
  runInNewContext(source, state)
  state.reject = 'save_config'
  await assert.rejects(state.saveConfig(), /disk error/)
  await state.configQueue
  assert.match(pill.innerHTML, /Save failed/)
  state.reject = 'save_settings'
  state.pendingSettingWrites = { texture: 'high' }
  await state.flushSettingWrites()
  assert.equal(state.saveFailures.size, 2)
  state.reject = undefined
  await state.saveConfig()
  await state.configQueue
  assert.match(pill.innerHTML, /Save failed/)
  state.pendingSettingWrites = { shadows: 'low' }
  await state.flushSettingWrites()
  assert.match(pill.innerHTML, /Save failed/)
  state.pendingSettingWrites = { texture: 'high' }
  await state.flushSettingWrites()
  assert.match(pill.innerHTML, /Auto-saved/)
})

function bindingsFixture() {
  const pill = { innerHTML: '', classList: { add() {}, remove() {}, toggle() {} } }
  const bindings = main.statements.find(node => ts.isFunctionDeclaration(node) && node.name?.text === 'persistBindings')
  assert.ok(bindings)
  const state = {
    config: { paths: { dataDir: 'game', cacheDir: 'cache', gameDir: 'game', bindings: 'bindings.ini' } },
    configQueue: Promise.resolve(), settingsQueue: Promise.resolve(), bindingsQueue: Promise.resolve(),
    savingCount: 0, saveFlashText: '', saveFailures: new Set(), lastSaveFailure: undefined,
    bindingsState: { keys: {} }, bindingsRevision: 0, bindingsSaveTimer: undefined,
    bindingsLoading: false, bindingsError: '', settingsRequest: 0, pendingSettingWrites: {}, settingFlushTimer: undefined,
    window: { clearTimeout() {} }, el: () => pill, tx: String, esc: String, t: String, structuredClone,
    setNotice() {}, flashSaved() {}, refreshSettings() {}, applyBindings() {}, drawSettingsTabContent() {},
    invoke: async command => {
      if (state.reject === command) throw new Error('disk error')
      return command === 'save_bindings' ? { path: 'bindings.ini' } : {}
    },
  }
  const script = ts.transpileModule(handlers.map(node => node.getText(main)).concat(bindings.getText(main)).join('\n'), {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.None },
  }).outputText
  runInNewContext(script, state)
  return { state, pill }
}

test('a successful binding file write keeps a separate config persistence failure visible', async () => {
  const { state, pill } = bindingsFixture()
  state.config.paths.bindings = ''
  state.reject = 'save_config'
  await state.persistBindings()
  await state.configQueue
  assert.equal(state.config.paths.bindings, 'bindings.ini')
  assert.equal(state.saveFailures.has('config'), true)
  assert.equal(state.saveFailures.has('bindings'), false)
  assert.match(pill.innerHTML, /Save failed/)
  state.reject = undefined
  await state.saveConfig()
  await state.configQueue
  assert.equal(state.saveFailures.size, 0)
  assert.match(pill.innerHTML, /Auto-saved/)
})

test('a failed binding save survives unrelated config success until bindings are saved', async () => {
  const { state, pill } = bindingsFixture()
  state.reject = 'save_bindings'
  await state.persistBindings()
  assert.equal(state.saveFailures.has('bindings'), true)
  assert.match(pill.innerHTML, /Save failed/)
  state.reject = undefined
  await state.saveConfig()
  await state.configQueue
  assert.match(pill.innerHTML, /Save failed/)
  await state.persistBindings()
  assert.equal(state.saveFailures.size, 0)
  assert.match(pill.innerHTML, /Auto-saved/)
})

test('settings that failed before configuring a data directory recover after their write succeeds', async () => {
  const { state, pill } = bindingsFixture()
  state.config.paths.dataDir = ''
  state.pendingSettingWrites = { texture: 'high' }
  await state.flushSettingWrites()
  assert.equal(state.saveFailures.has('settings::texture'), true)
  assert.match(pill.innerHTML, /Save failed/)
  state.config.paths.dataDir = 'game'
  state.pendingSettingWrites = { texture: 'high' }
  await state.flushSettingWrites()
  assert.equal(state.saveFailures.size, 0)
  assert.match(pill.innerHTML, /Auto-saved/)
})
