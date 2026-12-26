// What a normal write changes elsewhere. Imports nothing, so that the services can use it.

const listeners = new Set<() => void>();

export const onLocalWrite = (listener: () => void) => {
  listeners.add(listener);
};

/** Chained after a write. */
export const afterWrite = <T>(result: T): T => {
  for (const listener of listeners) listener();
  return result;
};
