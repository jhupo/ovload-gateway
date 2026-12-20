import { expect, test } from 'vitest'
import { deriveS3Defaults } from './fields'

test.each([
  ['s3.eu-west-1.amazonaws.com', false, 'eu-west-1'],
  ['s3-us-gov-west-1.amazonaws.com', false, 'us-gov-west-1'],
  ['s3.amazonaws.com', false, 'auto'],
  ['oss-cn-hangzhou.aliyuncs.com', false, 'cn-hangzhou'],
  ['cos.ap-guangzhou.myqcloud.com', false, 'ap-guangzhou'],
  ['obs.cn-north-4.myhuaweicloud.com', false, 'auto'],
  ['account.r2.cloudflarestorage.com', true, 'auto'],
  ['s3.example.invalid', true, 'auto'],
  ['s3.eu-west-1.amazonaws.com.example.invalid', true, 'auto'],
  ['192.0.2.1:9000', true, 'auto'],
] as const)('derives storage defaults for %s', (host, forcePathStyle, region) => {
  expect(deriveS3Defaults(`https://${host}`)).toEqual({
    forcePathStyle,
    region,
  })
})

test('defaults to auto when no endpoint is configured', () => {
  expect(deriveS3Defaults('')).toEqual({
    forcePathStyle: true,
    region: 'auto',
  })
})

test('preserves storage identity when the endpoint only differs by whitespace', () => {
  const saved = {
    endpoint: ' https://s3.example.invalid ',
    region: 'us-east-1',
    forcePathStyle: false,
  }
  expect(deriveS3Defaults('https://s3.example.invalid', saved)).toEqual({
    forcePathStyle: false,
    region: 'us-east-1',
  })
})

test.each([
  ['https://s3.eu-west-1.amazonaws.com', '', 'eu-west-1'],
  ['https://s3.eu-west-1.amazonaws.com', '   ', 'eu-west-1'],
  ['https://s3.example.invalid', '', 'auto'],
] as const)(
  'derives a missing saved region for %s (%j)',
  (endpoint, region, expected) => {
    expect(
      deriveS3Defaults(endpoint, { endpoint, region, forcePathStyle: true })
    ).toEqual({ forcePathStyle: true, region: expected })
  }
)

test('derives fresh storage identity when the endpoint changes', () => {
  const saved = {
    endpoint: 'https://s3.example.invalid',
    region: 'us-east-1',
    forcePathStyle: false,
  }
  expect(deriveS3Defaults('https://other.example.invalid', saved)).toEqual({
    forcePathStyle: true,
    region: 'auto',
  })
})
