import { atom } from 'recoil'
import { SpeechHistoryType } from '../../type/SpeechHistory.type'

export const speechFilterState = atom<SpeechHistoryType['speech_type'] | null>({
  key: 'speechFilterState',
  default: null
})
