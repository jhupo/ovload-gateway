import z from 'zod'
import { createFileRoute } from '@tanstack/react-router'
import { Users } from '@/features/users'
import { roleValues, statusValues } from '@/features/users/data/schema'

const usersSearchSchema = z.object({
  page: z
    .number()
    .int()
    .positive()
    .optional()
    .catch(undefined)
    .transform((value) => (value && value > 1 ? value : undefined)),
  pageSize: z
    .union([z.literal(10), z.literal(20), z.literal(30), z.literal(40), z.literal(50)])
    .optional()
    .catch(undefined)
    .transform((value) => (value && value !== 10 ? value : undefined)),
  role: z
    .array(z.enum(roleValues))
    .optional()
    .catch(undefined)
    .transform((value) => (value?.length ? value : undefined)),
  status: z
    .array(z.enum(statusValues))
    .optional()
    .catch(undefined)
    .transform((value) => (value?.length ? value : undefined)),
  query: z
    .string()
    .optional()
    .catch(undefined)
    .transform((value) => (value ? value : undefined)),
})

export const Route = createFileRoute('/_authenticated/users/')({
  validateSearch: usersSearchSchema,
  component: Users,
})
