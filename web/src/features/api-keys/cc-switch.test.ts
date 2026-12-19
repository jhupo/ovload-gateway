import { describe, expect, it } from 'vitest'
import { ccSwitchImportLink } from './cc-switch'

describe('ccSwitchImportLink', () => {
  it('creates an encoded Codex provider import link using the gateway Responses endpoint', () => {
    const link = ccSwitchImportLink(
      'Ovload · Work key',
      'https://gateway.ovload.com/v1/?ignored=1#section',
      'sk-test+/=&secret'
    )
    const parsed = new URL(link)

    expect(parsed.protocol).toBe('ccswitch:')
    expect(parsed.hostname).toBe('v1')
    expect(parsed.pathname).toBe('/import')
    expect(parsed.searchParams.get('resource')).toBe('provider')
    expect(parsed.searchParams.get('app')).toBe('codex')
    expect(parsed.searchParams.get('name')).toBe('Ovload · Work key')
    expect(parsed.searchParams.get('endpoint')).toBe('https://gateway.ovload.com/v1')
    expect(parsed.searchParams.get('apiKey')).toBe('sk-test+/=&secret')
    expect(parsed.searchParams.get('apiFormat')).toBe('openai_responses')
  })

  it('rejects endpoints with unsupported schemes and embedded credentials', () => {
    expect(() => ccSwitchImportLink('key', 'javascript:alert(1)', 'secret')).toThrow()
    expect(() => ccSwitchImportLink('key', 'https://user:password@example.com', 'secret')).toThrow()
  })

  it('exports the full recovered key directly from the gateway origin', () => {
    const recovered = 'sk_fixture_recovered+secret'
    const parsed = new URL(ccSwitchImportLink('Recovered key', 'https://gateway.example', recovered))

    expect(parsed.href.startsWith('ccswitch://v1/import?')).toBe(true)
    expect(parsed.searchParams.get('endpoint')).toBe('https://gateway.example/v1')
    expect(parsed.searchParams.get('apiKey')).toBe(recovered)
  })
})
