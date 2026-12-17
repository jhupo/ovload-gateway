export function ccSwitchImportLink(name: string, endpoint: string, apiKey: string) {
  const apiUrl = new URL(endpoint)
  if (apiUrl.protocol !== 'https:' && apiUrl.protocol !== 'http:') {
    throw new Error('CC Switch requires an HTTP API endpoint')
  }
  if (apiUrl.username || apiUrl.password) {
    throw new Error('CC Switch API endpoints cannot include credentials')
  }
  apiUrl.search = ''
  apiUrl.hash = ''
  apiUrl.pathname = `${apiUrl.pathname.replace(/\/+$/, '').replace(/\/v1$/, '')}/v1`
  const params = new URLSearchParams({
    resource: 'provider',
    app: 'codex',
    name,
    endpoint: apiUrl.toString().replace(/\/$/, ''),
    apiKey,
    apiFormat: 'openai_responses',
  })
  return `ccswitch://v1/import?${params.toString()}`
}
