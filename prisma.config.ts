import { defineConfig } from 'prisma/config';

// Dev-only: used by `bun run db:types` to generate TypeScript types for domains
// that are not yet ported (research R14). Nothing here touches a database.
export default defineConfig({
  schema: 'prisma/schema.prisma',
});
