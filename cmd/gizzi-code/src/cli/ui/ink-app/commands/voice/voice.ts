import type { LocalCommandCall } from '../../types/command.js'
import { isLocalVoiceAvailable } from '../../services/localVoiceSTT.js'
import { settingsChangeDetector } from '../../utils/settings/changeDetector.js'
import {
  getInitialSettings,
  updateSettingsForSource,
} from '../../utils/settings/settings.js'

import { localSpeechUrl, setSpokenReplies } from '../../services/localReplies.js'

export const call: LocalCommandCall = async args => {
  const mode = args.trim().toLowerCase()
  if (mode === 'tts' || mode === 'text') {
    if (mode === 'tts' && !localSpeechUrl()) return { type: 'text', value: 'Spoken replies require a loopback Speech service.' }
    setSpokenReplies(mode === 'tts')
    return { type: 'text', value: mode === 'tts'
      ? 'Short replies will play aloud in this session using local Speech and ffplay. Use /voice text to stop.'
      : 'Spoken replies off.' }
  }
  if (mode && mode !== 'on' && mode !== 'off') return { type: 'text', value: 'Use /voice on, off, tts or text.' }
  if (mode === 'off') setSpokenReplies(false)
  const current = getInitialSettings().voiceEnabled === true
  const next = mode ? mode === 'on' : !current
  const result = updateSettingsForSource('userSettings', {
    voiceEnabled: next,
  })
  if (result.error) {
    return {
      type: 'text',
      value: `Could not update voice setting: ${result.error.message}`,
    }
  }
  settingsChangeDetector.notifyChange('userSettings')

  if (!next) {
    return { type: 'text', value: 'Voice dictation off.' }
  }

  const available = await isLocalVoiceAvailable()
  if (!available) {
    return {
      type: 'text',
      value:
        'Voice dictation on, but the local voice engine is not running. Start Allternit Desktop (or run services/voice); voice models download on first use. Hold Ctrl+Space or F8 to talk once it is available.',
    }
  }
  return {
    type: 'text',
    value:
      'Voice dictation on. Hold Ctrl+Space (or F8) to talk. Speech uses the configured Speech service.',
  }
}
