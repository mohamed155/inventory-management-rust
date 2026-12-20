import { afterAll, vi } from 'vitest';

// Radix focus handling queues a zero-delay timer when a dialog unmounts. Let it run before the file's
// jsdom is torn down; otherwise it throws later as an unhandled error and fails the whole run.
afterAll(async () => {
  vi.useRealTimers();
  await new Promise((resolve) => setTimeout(resolve, 0));
});
