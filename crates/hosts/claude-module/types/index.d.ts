export type Told = { at: string; notices: { title: string; text: string }[] }

declare module 'claude-code' {
  interface PluginState {
    'hive-screen': { told: Told | null }
  }
}
