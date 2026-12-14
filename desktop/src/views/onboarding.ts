import { icons } from '../components/icons'
import { t } from '../i18n'
import { backendText } from '../backend-text'
import { esc } from '../components/controls'
import type { Paths, PathCheckState } from '../types'

const tx = (value: string) => esc(t(value))

export function renderOnboarding(paths: Paths, pathStates: Record<keyof Paths, PathCheckState>): string {
  const step1Done = pathStates.gameDir.state === 'ok'
  const step2Done = pathStates.kovakExe.state === 'ok'
  const extraIssue =
    pathStates.dataDir.detail === 'Checking…' ? ''
    : pathStates.dataDir.state !== 'ok'
      ? t('Data directory: {0}', backendText(pathStates.dataDir.detail))
      : pathStates.cacheDir.state !== 'ok'
        ? t('Cache directory: {0}', backendText(pathStates.cacheDir.detail))
        : ''

  return `
    <section class="onboarding-card" aria-label="${tx('First-time setup')}">
      <ol class="setup-steps">
        <li class="setup-step ${step1Done ? 'done' : 'now'}">
          <span class="step-num">${step1Done ? icons.check : '1'}</span>
          <div class="step-copy">
            <strong>${tx('Choose your game folder')}</strong>
            <small class="${pathStates.gameDir.state === 'error' ? 'bad' : ''}">${esc(
              step1Done ? paths.gameDir : pathStates.gameDir.state === 'error' ? backendText(pathStates.gameDir.detail) : t('Folder containing game_scarlett_master.exe'),
            )}</small>
          </div>
          <button type="button" id="choose-game" class="btn ${step1Done ? 'sm' : 'primary sm'}" data-pick="gameDir">
            ${icons.folder}<span>${step1Done ? t('Change') : t('Choose Folder')}</span>
          </button>
        </li>
        <li class="setup-step ${step2Done ? 'done' : step1Done ? 'now' : ''}">
          <span class="step-num">${step2Done ? icons.check : '2'}</span>
          <div class="step-copy">
            <strong>${tx('Locate kovak.exe')}</strong>
            <small class="${pathStates.kovakExe.state === 'error' ? 'bad' : ''}">${esc(
              step2Done ? paths.kovakExe : pathStates.kovakExe.state === 'error' ? backendText(pathStates.kovakExe.detail) : t('Found automatically when placed beside the launcher'),
            )}</small>
          </div>
          <button type="button" id="choose-core" class="btn ${step2Done ? 'sm' : step1Done ? 'primary sm' : 'sm'}" data-pick="kovakExe">
            ${icons.folder}<span>${step2Done ? t('Change') : t('Browse')}</span>
          </button>
        </li>
      </ol>
      ${
        extraIssue
          ? `<div class="setup-extra-issue">
              <span class="dot warn"></span>
              <span>${esc(extraIssue)}</span>
              <button type="button" class="link-btn" data-jump-settings="game"
                data-focus-path="${pathStates.dataDir.state !== 'ok' ? 'dataDir' : 'cacheDir'}">${tx('Fix in Game & Paths')}</button>
            </div>`
          : ''
      }
      <button type="button" class="link-btn review-pc" id="review-pc" data-tab="Setup">
        ${icons.setup}<span>${tx('Review PC recommendations')}</span>
      </button>
    </section>`
}

