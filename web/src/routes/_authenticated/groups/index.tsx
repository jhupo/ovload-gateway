import z from 'zod'
import { createFileRoute } from '@tanstack/react-router'
import { Groups } from '@/features/groups'
import {
  statusValues,
  platformValues,
  visibilityValues,
} from '@/features/groups/data/schema'

export const Route = createFileRoute('/_authenticated/groups/')({
  validateSearch: z.object({
    page: z
      .number()
      .int()
      .positive()
      .optional()
      .catch(undefined)
      .transform((value) => (value && value > 1 ? value : undefined)),
    pageSize: z
      .union([
        z.literal(10),
        z.literal(20),
        z.literal(30),
        z.literal(40),
        z.literal(50),
      ])
      .optional()
      .catch(undefined)
      .transform((value) => (value && value !== 10 ? value : undefined)),
    platform: z
      .array(z.enum(platformValues))
      .optional()
      .catch(undefined)
      .transform((value) => (value?.length ? value : undefined)),
    visibility: z
      .array(z.enum(visibilityValues))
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
  }),
  component: Groups,
})
