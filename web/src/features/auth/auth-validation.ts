import { z } from 'zod'

export const emailAddress = z.string().trim().pipe(z.email('auth.email_invalid'))
export const verificationToken = z.string().trim().regex(/^[A-Za-z0-9_-]{43}$/, 'identity.invalidToken')
export const newPassword = z.string().min(12, 'identity.passwordLength').max(256, 'identity.passwordLength')
