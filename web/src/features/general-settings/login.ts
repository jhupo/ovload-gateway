export type LoginSettings = {
  openRegistration: boolean
  emailVerification: boolean
  passwordRecoveryEnabled: boolean
  emailWhitelist: string
}

export function emailWhitelistTags(value: string): string[] {
  const tags = value.split(/[\n,\uFF0C]/).map((tag) => tag.trim()).filter(Boolean)
  return [...new Set(tags)]
}

export function appendEmailWhitelist(value: string, text: string): string {
  const domains = text
    .split(/[,\uFF0C\s]+/)
    .map((domain) => domain.replace(/^@/, '').toLowerCase())
    .filter(Boolean)
  return domains.length
    ? [...new Set([...emailWhitelistTags(value), ...domains])].join('\n')
    : value
}

export function parseEmailWhitelist(value: string): string[] | null {
  const entries = value
    .split(/[\n,，]/)
    .map((entry) => entry.trim())
    .filter(Boolean)
    .map((entry) => entry.replace(/^@/, '').toLowerCase())
  const domains = [...new Set(entries)]
  if (
    domains.length > 100 ||
    domains.some((domain) => {
      const labels = domain.split('.')
      return (
        domain.length > 253 ||
        labels.length < 2 ||
        !/^[a-z][a-z0-9-]*$/.test(labels[labels.length - 1]) ||
        labels.some(
          (label) => !/^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(label)
        )
      )
    })
  )
    return null
  return domains
}
