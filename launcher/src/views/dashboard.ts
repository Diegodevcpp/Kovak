import { icons } from '../components/icons'
import { t } from '../i18n'
import { esc } from '../components/controls'

const tx = (value: string) => esc(t(value))

export interface DashboardContent {
  ready: boolean
  onboarding: string
  facts: string
  graphics: string
}

export function renderDashboard({ ready, onboarding, facts, graphics }: DashboardContent): string {
  if (!ready) {
    return `
      <div class="play-stack is-setup">
        ${onboarding}
        <details class="play-details">
          <summary>${tx('Show details')}</summary>
          <div class="facts-bar" id="play-facts">${facts}</div>
        </details>
      </div>`
  }

  return `
    <div class="play-stack">
      <section class="live-panel" id="hero-telemetry" aria-label="${tx('Live game stats')}" hidden>
        <div class="live-stat">
          <span class="live-stat-label">${tx('Frame rate')}</span>
          <span class="live-stat-val" id="telemetry-fps">—</span>
        </div>
        <div class="live-stat">
          <span class="live-stat-label">${tx('Frame time')}</span>
          <span class="live-stat-val" id="telemetry-ms">—</span>
        </div>
        <div class="live-stat">
          <span class="live-stat-label">${tx('Session')}</span>
          <span class="live-stat-val" id="telemetry-elapsed">00:00</span>
        </div>
      </section>
        <div class="callout" id="shader-result" hidden>
          <p class="callout-text" id="shader-result-text" role="status"></p>
          <button type="button" class="btn sm ghost" data-action="dismiss-shader-result">${tx('Dismiss')}</button>
        </div>
        <div class="shader-drawer" id="shader-drawer" aria-label="${tx('Shader preparation')}" hidden>
          <div class="shader-drawer-top">
            <div class="shader-drawer-title">
              <span class="dot live"></span>
              <span>${tx('Preparing Shaders')}</span>
              <span class="shader-drawer-msg" id="shader-msg">${tx('Starting…')}</span>
            </div>
            <div class="shader-drawer-right">
              <span class="shader-pct" id="shader-pct">…</span>
              <button type="button" class="btn sm" id="shader-cancel" data-action="stop-process">${tx('Cancel')}</button>
            </div>
          </div>
          <div class="progress-track indeterminate" id="shader-track" role="progressbar" aria-label="${tx('Shader preparation progress')}">
            <div class="progress-fill" id="shader-fill"></div>
          </div>
          <dl class="shader-counters">
            <div class="shader-counter"><dt id="shader-counter-label">${tx('Processed')}</dt><dd id="shader-c-translated">—</dd></div>
            <div class="shader-counter"><dt>${tx('Cached')}</dt><dd id="shader-c-cached">—</dd></div>
            <div class="shader-counter"><dt>${tx('Pipelines')}</dt><dd id="shader-c-pipelines">—</dd></div>
            <div class="shader-counter"><dt>${tx('Elapsed')}</dt><dd id="shader-c-elapsed">00:00</dd></div>
          </dl>
        </div>

      <section class="quick-card" aria-label="${tx('Quick graphics settings')}">
        <div class="section-head">
          <h2 class="section-title">${tx('Quick settings')}</h2>
          <button type="button" class="link-btn" data-jump-settings="graphics">
            <span>${tx('All settings')}</span>${icons.arrowRight}
          </button>
        </div>
        <div id="quick-graphics-body">${graphics}</div>
      </section>

      <details class="play-details">
        <summary>${tx('Show details')}</summary>
        <div class="facts-bar" id="play-facts">${facts}</div>
      </details>
    </div>`
}

