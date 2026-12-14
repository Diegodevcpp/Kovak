import { icons } from '../components/icons'
import { t } from '../i18n'
import type { Tab } from '../types'
import { esc } from '../components/controls'

const tabs: { id: Tab; label: string }[] = [
  { id: 'Play', label: 'Play' },
  { id: 'Setup', label: 'PC Setup' },
  { id: 'Settings', label: 'Settings' },
  { id: 'Mods', label: 'Mods' },
  { id: 'Runtimes', label: 'Runtimes' },
  { id: 'Console', label: 'Console' },
]

const tx = (value: string) => esc(t(value))

/** Stable IDs and data attributes here are the contract with main.ts event handling. */
export function renderAppShell(activeTab: Tab, version: string): string {
  return `
    <div class="app-frame" id="app-frame">
      <div class="titlebar" data-tauri-drag-region>
        <span class="window-identity" data-tauri-drag-region>
          <img class="brand-wordmark" src="/kovak-wordmark.png" alt="Project Kovak" width="2172" height="724" draggable="false">
        </span>
        <div class="win-controls" role="group" aria-label="${tx('Window controls')}">
          <button type="button" class="win-btn" data-action="win-min" title="${tx('Minimize')}" aria-label="${tx('Minimize window')}">${icons.winMin}</button>
          <button type="button" class="win-btn" id="win-max-btn" data-action="win-max" title="${tx('Maximize')}" aria-label="${tx('Maximize window')}">${icons.winMax}</button>
          <button type="button" class="win-btn close" data-action="win-close" title="${tx('Close')}" aria-label="${tx('Close window')}">${icons.winClose}</button>
        </div>
      </div>

      <header class="rail" aria-label="${tx('Launcher navigation')}">
        <nav class="rail-nav" role="tablist" aria-orientation="horizontal" aria-label="${tx('Primary views')}">
          ${tabs.map(item => `
            <button type="button" class="nav-item" id="tab-${item.id}" role="tab"
              data-tab="${item.id}" title="${tx(item.label)}" aria-controls="pane" aria-selected="${item.id === activeTab}">
              <span class="nav-label">${tx(item.label)}</span>
              <span class="nav-meta">
                ${item.id === 'Runtimes' ? '<span class="nav-pill" id="nav-badge-runtimes" hidden>0</span>' : ''}
                ${item.id === 'Setup' ? '<span class="nav-pill" id="nav-badge-setup" hidden>0</span>' : ''}
                ${item.id === 'Console' ? '<span class="dot live" id="nav-dot-console" hidden></span>' : ''}
              </span>
            </button>`).join('')}
        </nav>
        <div class="masthead-actions">
          <button type="button" class="btn text" data-process="shaders" disabled>
            ${icons.shaders}<span>${tx('Prepare Shaders')}</span>
          </button>
          <button type="button" class="btn primary btn-launch" id="topbar-launch" data-action="topbar-launch">
            ${icons.play}<span>${tx('Play')}</span>
          </button>
        </div>
      </header>

      <div class="workspace">
        <main class="canvas" id="canvas">
          <div class="canvas-inner">
            <header class="page-head">
              <div class="page-heading">
                <h1 class="page-title" id="topbar-title">${tx('Play')}</h1>
                <p class="page-meta" id="topbar-meta"></p>
              </div>
            </header>
            <div class="update-banner" id="update-banner" role="region" aria-label="${tx('Project Kovak update')}" hidden></div>
            <div class="notice" id="notice" role="status" hidden></div>
            <div id="pane" role="tabpanel"></div>
          </div>
        </main>
      </div>

      <footer class="actionbar">
        <button type="button" class="foot-status" data-action="rail-status" title="${tx('Show details')}">
          <span class="dot" id="rail-status-dot"></span>
          <span class="rail-status-text" id="rail-status-text" aria-live="polite">${tx('Initializing…')}</span>
          <span class="live-chip" id="topbar-live-chip" hidden>
            <span class="dot live"></span>
            <span class="live-chip-label" id="topbar-live-label"></span>
          </span>
        </button>
        <span class="rail-version">v${esc(version)}</span>
      </footer>
    </div>

    <div class="drawer-backdrop" id="drawer-backdrop"></div>
    <aside class="palette-drawer" id="palette-drawer" role="dialog" aria-modal="true" aria-label="${tx('Palette Studio')}" aria-hidden="true">
      <div class="drawer-head">
        <span class="drawer-head-title">${icons.palette}<span>${tx('Palette Studio')}</span></span>
        <button type="button" class="btn sm icon-only ghost" data-action="close-palette" aria-label="${tx('Close Palette Studio')}">${icons.close}</button>
      </div>
      <div class="drawer-body" id="palette-drawer-body"></div>
      <div class="drawer-foot">
        <button type="button" class="btn sm" id="palette-reset-btn" data-action="palette-reset">${tx('Reset')}</button>
        <button type="button" class="btn sm primary" data-action="palette-copy">${icons.copy}<span>${tx('Copy CSS Tokens')}</span></button>
      </div>
    </aside>`
}
