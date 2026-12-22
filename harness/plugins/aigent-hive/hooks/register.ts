// The one hooks module of the Hive Claude plugin (`hooks.json` names one path): it seats each part.
import type { Register } from 'claude-code'

import { register as notices } from './notices'
import { register as usage } from './usage'

export const register: Register = (on, options) => {
  notices(on, options)
  usage(on, options)
}
